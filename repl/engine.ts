// The REPL engine: a persistent *session* on top of the Telos runtime, the Rust
// runtime compiled to WebAssembly (crates/telos-wasm, through src/wasm/). There is
// no TypeScript interpreter here and no fallback to one: parsing, checking and
// evaluation all happen in the module, and its errors are the REPL's errors.
//
// Telos programs are made of declarations (effect, error, impl, machine, fn, type);
// there are no top-level statements and no top-level state. The engine therefore
// keeps a list of definition sources and rebuilds the program from them on every
// input:
//
//   - a definition input (starts with effect/error/impl/machine/fn/type/import) is
//     split into declarations (the module's `outline`) and imports; each replaces an
//     earlier one of the same name and the whole session is loaded to validate it (an
//     invalid input is rejected and the session is unchanged);
//   - imports name the standard library (`import std/list.{first}`): a session with
//     imports loads as a module graph whose only module of its own is the session,
//     and the Wasm module answers `std/...` from the library compiled into it. Any
//     other path is refused: the REPL has no files to import.
//   - anything else is an expression (or a few statements): it is wrapped as the
//     body of a hidden function and run against the session's definitions.
//
// Consequence: values do not outlive an input. `let` bindings and machine or
// handler state exist only inside the input that created them.
//
// This module has no DOM or worker dependencies so it can be unit-tested in Node
// against the same module the browser loads.

import {
  Execution,
  RangeValue,
  RecordValue,
  TelosError,
  TelosWasm,
  TelosWasmError,
  TelosWasmTrap,
  Tuple,
  UNIT,
  Variant,
  err,
  errorValue,
  formatValue,
  moduleFailed,
  none,
  ok,
  some,
  withWithdrawn,
  type Outstanding,
  type Program,
  type Step,
  type Value,
} from "../src/wasm/index.ts";

export const ENTRY = "__it";

/** The session's name in diagnostics, as a single-source load names it. */
const ORIGIN = "<input>";

/**
 * Bounds for one input's run. The runtime's defaults (2^21 frames) take seconds to
 * reach; a REPL should report runaway recursion well inside its timeout, and these
 * leave the examples and ordinary recursion far from the limit.
 */
export const REPL_LIMITS = {
  maxFrames: 100_000,
  maxScopes: 200_000,
  // `List.filled` above this ends the input with list-limit instead of asking the
  // browser for hundreds of megabytes (the runtime's default is 2^24 items).
  maxListItems: 1_000_000,
} as const;
const PREFIX = `fn ${ENTRY}() { `;

export interface Definition {
  readonly name: string;
  readonly kind: "effect" | "error" | "errorset" | "impl" | "machine" | "fn" | "type" | "import";
  readonly source: string;
  /**
   * Other names it declares: the errors of a grouped error set (`error G { A B }`,
   * spec §8.5). A later definition of one of them does not replace the group.
   */
  readonly declares?: ReadonlyArray<string>;
}

export interface ReplError {
  /** "check" is a static rejection by the checker; "internal" a runtime fault. */
  readonly kind: "syntax" | "check" | "runtime" | "host" | "internal";
  readonly message: string;
  /** Position inside the submitted input (1-based), when known. */
  readonly line?: number;
  readonly col?: number;
  /** Set when the position is inside an earlier definition rather than the input. */
  readonly inDefinition?: string;
  readonly hint?: string;
}

/**
 * A host request as the REPL shows it. `task`: the path of the task that made it
 * (`"0"` is the input's own task, `"0.1"` the second task it forked; §9.3).
 */
export interface RequestView {
  readonly task: string;
  readonly effect: string;
  readonly op: string;
  readonly args: ReadonlyArray<string>;
}

export type Outcome =
  | { readonly type: "empty" }
  | { readonly type: "defined"; readonly names: ReadonlyArray<string> }
  | {
      readonly type: "value";
      readonly text: string;
      /** Requests the runtime withdrew on the way (a cancelled task, a lost `Wait` alternative). */
      readonly withdrawn?: ReadonlyArray<RequestView>;
    }
  | {
      readonly type: "request";
      readonly effect: string;
      readonly op: string;
      readonly args: ReadonlyArray<string>;
      /** The requesting task, when the input forked tasks (not the input's own task "0"). */
      readonly task?: string;
      /** The other requests waiting at the same time, any of which may be answered instead. */
      readonly waiting?: ReadonlyArray<RequestView>;
      readonly withdrawn?: ReadonlyArray<RequestView>;
    }
  | { readonly type: "cancelled"; readonly withdrawn?: ReadonlyArray<RequestView> }
  | { readonly type: "error"; readonly error: ReplError };

const DEFINITION_START =
  /^(effect\s+[A-Z]|error\s+[A-Z]|impl[\s<]|let\s+[A-Za-z_]\w*\s*=\s*impl\b|machine\s|fn\s+[A-Za-z_]|type\s+[A-Z]|import\s)/;

/** Remove leading blank lines and `//` comments, to see what the input starts with. */
function firstCode(input: string): string {
  let rest = input;
  for (;;) {
    rest = rest.replace(/^\s+/, "");
    if (rest.startsWith("//")) {
      const nl = rest.indexOf("\n");
      rest = nl < 0 ? "" : rest.slice(nl + 1);
    } else return rest;
  }
}

export const isDefinition = (input: string): boolean => DEFINITION_START.test(firstCode(input));
export const isBlank = (input: string): boolean => firstCode(input) === "";

/** One piece of the composed program source, for mapping error lines back. */
interface Segment {
  /** 1-based first line in the composed source. */
  readonly start: number;
  readonly lines: number;
  /** Definition name for older definitions; null for the submitted input. */
  readonly owner: string | null;
  /** 1-based line in the input that `start` corresponds to (input segments). */
  readonly inputLine: number;
  readonly colShift: number;
  /** For the expression wrapper: where the input ends, to place "unexpected end" errors. */
  readonly inputEnd?: { readonly line: number; readonly col: number };
}

const lineCount = (s: string): number => s.split("\n").length;

/**
 * The imports of `input`, each a definition named by what it imports
 * (`std/list.{first}`), and the input with their lines blanked (so positions stay).
 * An import starts a line and runs to the line where its braces close.
 */
function splitImports(input: string): {
  readonly imports: Array<Definition & { readonly line: number }>;
  readonly rest: string;
} {
  const lines = input.split("\n");
  const imports: Array<Definition & { readonly line: number }> = [];
  for (let i = 0; i < lines.length; i++) {
    if (!/^import\s/.test(lines[i] ?? "")) continue;
    let end = i;
    let text = lines[i] ?? "";
    const open = (t: string) => (t.match(/\{/g) ?? []).length - (t.match(/\}/g) ?? []).length;
    while (open(text) > 0 && end + 1 < lines.length) text += `\n${lines[++end] ?? ""}`;
    const source = text.replace(/\s*\/\/[^\n]*$/, "").trimEnd();
    const name = source
      .replace(/^import\s+/, "")
      .replace(/\s+/g, " ")
      .replace(/\{ /g, "{")
      .replace(/ \}/g, "}");
    imports.push({ name, kind: "import", source, line: i + 1 });
    for (let j = i; j <= end; j++) lines[j] = "";
    i = end;
  }
  return { imports, rest: lines.join("\n") };
}

/** Split definition source into one chunk per declaration or import, cut at line starts. */
function splitDeclarations(
  telos: TelosWasm,
  input: string,
): Array<Definition & { readonly line: number }> {
  const { imports, rest } = splitImports(input);
  if (rest.trim() === "") return imports;
  const decls = telos.outline(rest);
  const lines = rest.split("\n");
  const declared = decls.map((decl, i) => {
    const first = i === 0 ? 1 : decl.line;
    const next = decls[i + 1];
    const last = next ? next.line - 1 : lines.length;
    const declares = decl.errors?.map((e) => e.name);
    return {
      name: decl.name,
      kind: decl.kind,
      ...(declares ? { declares } : {}),
      source: lines
        .slice(first - 1, last)
        .join("\n")
        .trimEnd(),
      line: first,
    };
  });
  return [...imports, ...declared];
}

// --- host answers ---------------------------------------------------------------
// When an expression performs an effect nobody handles, the REPL asks the user
// for the answer. Answers are written like Telos literals.

/**
 * The constructors an answer may name besides the prelude's: each tagged union's
 * own constructors (by the union that declares them, their nominal identity) and
 * the `error` declarations.
 */
export interface Constructors {
  /** Constructor name -> the unions that declare a constructor of that name. */
  readonly unions: ReadonlyMap<string, ReadonlyArray<string>>;
  readonly errors: ReadonlySet<string>;
}

export const NO_CONSTRUCTORS: Constructors = { unions: new Map(), errors: new Set() };

/** The constructors `source` declares, from the module's outline. */
export function constructorsOf(telos: TelosWasm, source: string): Constructors {
  const unions = new Map<string, Array<string>>();
  const errors = new Set<string>();
  for (const decl of telos.outline(source)) {
    if (decl.kind === "error") errors.add(decl.name);
    // A grouped error set declares its errors; a named set (`error S = A | B`) is a
    // type, not a constructor (spec §8.5).
    for (const e of decl.errors ?? []) errors.add(e.name);
    for (const ctor of decl.ctors ?? []) {
      unions.set(ctor.name, [...(unions.get(ctor.name) ?? []), decl.name]);
    }
  }
  return { unions, errors };
}

export function parseAnswer(text: string, ctors: Constructors = NO_CONSTRUCTORS): Value {
  let i = 0;
  const ws = (): void => {
    while (i < text.length && /\s/.test(text[i] ?? "")) i++;
  };
  const fail = (what: string): never => {
    throw new Error(`${what} at position ${i + 1} of the answer`);
  };
  const value = (): Value => {
    ws();
    const c = text[i];
    if (c === undefined) return fail("Expected a value");
    if (c === '"') {
      let out = "";
      i++;
      while (i < text.length && text[i] !== '"') {
        if (text[i] === "\\") {
          i++;
          const e = text[i];
          out += e === "n" ? "\n" : e === "t" ? "\t" : (e ?? "");
        } else out += text[i];
        i++;
      }
      if (text[i] !== '"') fail("Unterminated string");
      i++;
      return out;
    }
    if (c === "(") {
      i++;
      const items: Array<Value> = [];
      ws();
      if (text[i] === ")") {
        i++;
        return UNIT;
      }
      for (;;) {
        items.push(value());
        ws();
        if (text[i] === ",") {
          i++;
          ws();
          if (text[i] === ")") break; // trailing comma
          continue;
        }
        break;
      }
      if (text[i] !== ")") fail("Expected ')'");
      i++;
      const [only] = items;
      return items.length === 1 && only !== undefined ? only : new Tuple(items);
    }
    if (c === "[") {
      i++;
      const items: Array<Value> = [];
      ws();
      while (text[i] !== "]") {
        items.push(value());
        ws();
        if (text[i] !== ",") break;
        i++;
        ws();
      }
      if (text[i] !== "]") fail("Expected ']'");
      i++;
      return Object.freeze(items);
    }
    if (c === "{") {
      i++;
      const fields: Array<readonly [string, Value]> = [];
      ws();
      while (text[i] !== "}") {
        const name = /^[A-Za-z_]\w*/.exec(text.slice(i))?.[0];
        if (name === undefined) return fail("Expected a field name");
        i += name.length;
        ws();
        if (text[i] !== ":") return fail(`Expected ':' after field ${name}`);
        i++;
        fields.push([name, value()]);
        ws();
        if (text[i] !== ",") break;
        i++;
        ws();
      }
      if (text[i] !== "}") fail("Expected '}'");
      i++;
      try {
        return new RecordValue(fields);
      } catch (e) {
        return fail(e instanceof Error ? e.message : String(e));
      }
    }
    // A number with a fraction or an exponent is a Float (as Telos prints it:
    // `1.5`, `-0.0`, `1e16`); one without is an Int.
    const word = /^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|^[A-Za-z_]\w*/.exec(text.slice(i))?.[0];
    if (word === undefined) return fail(`Unexpected '${c}'`);
    i += word.length;
    if (/^-?\d+$/.test(word)) {
      // `-5..3`: a Range, its bounds integer literals as in a range pattern.
      if (!text.startsWith("..", i)) return BigInt(word);
      i += 2;
      const last = /^-?\d+/.exec(text.slice(i))?.[0];
      if (last === undefined || /^[.\deE]/.test(text.slice(i + last.length))) {
        return fail("Expected an Int literal after '..'");
      }
      i += last.length;
      return new RangeValue(BigInt(word), BigInt(last));
    }
    if (/^-?\d/.test(word)) return Number(word);
    if (word === "true") return true;
    if (word === "false") return false;
    if (word === "Ok" || word === "Err" || word === "Some") {
      ws();
      if (text[i] !== "(") return fail(`Expected '(' after ${word}`);
      const inner = value();
      return word === "Ok" ? ok(inner) : word === "Err" ? err(inner) : some(inner);
    }
    if (word === "None") return none;
    // `Union.Ctor`, as Telos writes a constructor whose short name is ambiguous.
    const qualified = /^\.([A-Za-z_]\w*)/.exec(text.slice(i))?.[1];
    if (qualified !== undefined) {
      if (!(ctors.unions.get(qualified) ?? []).includes(word)) {
        return fail(`No constructor ${qualified} in a union named ${word}`);
      }
      i += qualified.length + 1;
      return new Variant(word, qualified, payload());
    }
    const unions = ctors.unions.get(word) ?? [];
    const [union] = unions;
    if (ctors.errors.has(word) && unions.length === 0) return errorValue(word, ...payload());
    if (union !== undefined && unions.length === 1 && !ctors.errors.has(word)) {
      return new Variant(union, word, payload());
    }
    if (unions.length > 0) {
      return fail(`${word} is ambiguous; write ${unions.map((u) => `${u}.${word}`).join(" or ")}`);
    }
    return fail(
      `Cannot write ${word} as an answer; use Int, Float, String, Bool, (), tuples, lists, records, Ok(..), Err(..), Some(..), None or a declared constructor`,
    );
  };
  /** A constructor's fields: `(a, b)`, or none when no `(` follows. */
  const payload = (): Array<Value> => {
    ws();
    if (text[i] !== "(") return [];
    i++;
    const fields: Array<Value> = [];
    ws();
    while (text[i] !== ")") {
      fields.push(value());
      ws();
      if (text[i] !== ",") break;
      i++;
      ws();
    }
    if (text[i] !== ")") fail("Expected ')'");
    i++;
    return fields;
  };
  const result = value();
  ws();
  if (i < text.length) fail("Unexpected trailing text");
  return result;
}

// --- the engine -------------------------------------------------------------------

/**
 * A run waiting for the host: its execution, the one-shot token of the request the
 * user is asked to answer (one of the outstanding requests once the input forked
 * tasks) and where it came from. `cleanup`: the run is being cancelled and a
 * release asked this.
 */
interface Pending {
  readonly execution: Execution;
  readonly token: string;
  readonly segments: ReadonlyArray<Segment>;
  readonly cleanup: boolean;
}

export class ReplEngine {
  readonly #instantiate: () => TelosWasm;
  #telos: TelosWasm;
  #defs: Array<Definition> = [];
  #pending: Pending | null = null;

  /**
   * `instantiate` makes a fresh instance of the module; it is called now and again
   * after a trap (a trapped instance is unusable).
   */
  constructor(instantiate: () => TelosWasm) {
    this.#instantiate = instantiate;
    this.#telos = instantiate();
  }

  /** An engine over a compiled module (instantiated synchronously, as a worker may). */
  static fromModule(module: WebAssembly.Module): ReplEngine {
    return new ReplEngine(() => TelosWasm.instantiateSync(module));
  }

  definitions(): ReadonlyArray<Definition> {
    return this.#defs;
  }

  hasPendingRequest(): boolean {
    return this.#pending !== null;
  }

  reset(): void {
    this.#drop();
    this.#defs = [];
  }

  /** Replace the session with previously accepted definitions (after a worker restart). */
  restore(defs: ReadonlyArray<Definition>): void {
    this.#drop();
    this.#defs = [...defs];
  }

  submit(input: string): Outcome {
    this.#drop();
    if (isBlank(input)) return { type: "empty" };
    return this.#guard([], () =>
      isDefinition(input) ? this.#define(input) : this.#evaluate(input),
    );
  }

  /**
   * Drop a waiting run (a new input replaces it): it is cancelled and its cleanup
   * runs; a release that asks the host is not waited for: the rest of the cleanup
   * is abandoned (§10.4), as nobody is there to answer.
   */
  #drop(): void {
    const pending = this.#pending;
    this.#pending = null;
    if (pending === null || this.#telos.trapped) return;
    try {
      pending.execution.dispose();
    } catch {
      // Already finished or freed: nothing left to unwind.
    }
  }

  /** Run `f`; a thrown error becomes an error outcome, and a trap a fresh instance. */
  #guard(segments: ReadonlyArray<Segment>, f: () => Outcome): Outcome {
    try {
      return f();
    } catch (e) {
      const inner = e instanceof Located ? e.inner : e;
      if (inner instanceof TelosWasmTrap || this.#telos.trapped) {
        this.#pending = null;
        this.#telos = this.#instantiate();
      }
      return { type: "error", error: toReplError(e, segments) };
    }
  }

  /**
   * Load the composed session: a single source, or with imports a module graph of
   * the session and the standard modules it imports.
   */
  #load(source: string, imports: boolean): Program {
    if (!imports) return this.#telos.load(source);
    return this.#telos.loadModulesSync("repl", {
      resolve: ({ importer, specifier }) =>
        importer === null
          ? specifier
          : moduleFailed("the REPL imports only the standard library (std/...): it has no files"),
      load: () => ({ origin: ORIGIN, text: source }),
    });
  }

  #compose(
    defs: ReadonlyArray<Definition>,
    extra: ReadonlyArray<{ source: string; line: number }>,
    wrapper: string | null,
    input = "",
  ): { source: string; segments: Array<Segment> } {
    const parts: Array<string> = [];
    const segments: Array<Segment> = [];
    let line = 1;
    const push = (text: string, seg: Omit<Segment, "start" | "lines">): void => {
      segments.push({ start: line, lines: lineCount(text), ...seg });
      parts.push(text);
      line += lineCount(text);
    };
    for (const d of defs) push(d.source, { owner: d.name, inputLine: 1, colShift: 0 });
    for (const x of extra) push(x.source, { owner: null, inputLine: x.line, colShift: 0 });
    if (wrapper !== null) {
      const inputLines = input.split("\n");
      push(wrapper, {
        owner: null,
        inputLine: 1,
        colShift: PREFIX.length,
        inputEnd: { line: inputLines.length, col: (inputLines.at(-1)?.length ?? 0) + 1 },
      });
    }
    return { source: parts.join("\n"), segments };
  }

  #define(input: string): Outcome {
    let chunks: ReturnType<typeof splitDeclarations>;
    try {
      chunks = splitDeclarations(this.#telos, input);
    } catch (e) {
      // Parsed on its own, so positions are already relative to the input.
      throw withSegments(e, [
        { start: 1, lines: lineCount(input), owner: null, inputLine: 1, colShift: 0 },
      ]);
    }
    // A definition replaces an earlier one of the same name, including a standalone
    // error that a new error group now declares.
    const replaced = new Set(chunks.flatMap((c) => [c.name, ...(c.declares ?? [])]));
    const kept = this.#defs.filter((d) => !replaced.has(d.name));
    const { source, segments } = this.#compose(
      kept,
      chunks.map((c) => ({ source: c.source, line: c.line })),
      null,
    );
    try {
      const imports = kept.some(isImport) || chunks.some(isImport);
      this.#load(source, imports).dispose();
    } catch (e) {
      throw withSegments(e, segments);
    }
    this.#defs = [
      ...kept,
      ...chunks.map(({ name, kind, source: s, declares }): Definition => ({
        name,
        kind,
        source: s,
        ...(declares ? { declares } : {}),
      })),
    ];
    return { type: "defined", names: chunks.map((c) => c.name) };
  }

  #evaluate(input: string): Outcome {
    const wrapper = `${PREFIX}${input}\n}`;
    const { source, segments } = this.#compose(this.#defs, [], wrapper, input);
    try {
      const program = this.#load(source, this.#defs.some(isImport));
      let execution: Execution;
      try {
        const caps = program.signature(ENTRY).requirements;
        execution = program.open(ENTRY, [], { capabilities: caps, limits: REPL_LIMITS });
      } finally {
        // A started execution keeps running without its program.
        program.dispose();
      }
      return this.#settle(execution, execution.run(), segments);
    } catch (e) {
      throw withSegments(e, segments);
    }
  }

  #settle(
    execution: Execution,
    step: Exclude<Step, { status: "paused" }>,
    segments: ReadonlyArray<Segment>,
    cleanup = false,
  ): Outcome {
    const withdrawn = viewsOf(step.withdrawn ?? []);
    const also = withdrawn.length > 0 ? { withdrawn } : {};
    if (step.status === "done") return { type: "value", text: formatValue(step.value), ...also };
    if (step.status === "cancelled") return { type: "cancelled", ...also };
    const pending = { execution, token: step.token, segments, cleanup };
    this.#pending = pending;
    return { ...this.#ask(pending), ...also };
  }

  /** The request `pending` asks the user, with the others waiting beside it. */
  #ask(pending: Pending): Extract<Outcome, { type: "request" }> {
    const outstanding = pending.execution.outstanding();
    const asked = outstanding.find((o) => o.token === pending.token);
    if (asked === undefined) throw new TelosError("host", "The request is no longer waiting");
    const waiting = viewsOf(outstanding.filter((o) => o !== asked));
    return {
      type: "request",
      effect: asked.request.effect,
      op: asked.request.op,
      args: asked.request.args.map(formatValue),
      ...(asked.task === "0" && waiting.length === 0 ? {} : { task: asked.task }),
      ...(waiting.length > 0 ? { waiting } : {}),
    };
  }

  /**
   * Answer another of the requests waiting at the same time instead: `index` into
   * the last request outcome's `waiting`. The answer the user gives next goes to it.
   */
  choose(index: number): Outcome {
    const pending = this.#pending;
    if (!pending)
      return {
        type: "error",
        error: { kind: "host", message: "Nothing is waiting for an answer" },
      };
    return this.#guard(pending.segments, () => {
      const others = pending.execution.outstanding().filter((o) => o.token !== pending.token);
      const chosen = others[index];
      if (chosen === undefined) throw new TelosError("host", "No such waiting request");
      const next = { ...pending, token: chosen.token };
      this.#pending = next;
      return this.#ask(next);
    });
  }

  /** Answer the outstanding host request with text such as `true` or `(1, "a")`. */
  answer(text: string): Outcome {
    const pending = this.#pending;
    if (!pending)
      return {
        type: "error",
        error: { kind: "host", message: "Nothing is waiting for an answer" },
      };
    let value: Value;
    try {
      const definitions = this.#defs.map((d) => d.source).join("\n");
      value = parseAnswer(text, constructorsOf(this.#telos, definitions));
    } catch (e) {
      // Keep waiting: the user can fix the answer.
      return {
        type: "error",
        error: { kind: "host", message: e instanceof Error ? e.message : String(e) },
      };
    }
    let withdrawn: ReadonlyArray<Outstanding>;
    try {
      withdrawn = pending.execution.complete(pending.token, value);
    } catch (e) {
      // The runtime checks the answer against the operation's declared answer type;
      // a refused answer leaves the run suspended on the same token: keep waiting.
      if (e instanceof TelosWasmError && !this.#telos.trapped) {
        return { type: "error", error: toReplError(e, []) };
      }
      return this.#guard(pending.segments, () => {
        throw e;
      });
    }
    this.#pending = null;
    return this.#guard(pending.segments, () =>
      this.#settle(
        pending.execution,
        withWithdrawn(withdrawn, pending.execution.run()),
        pending.segments,
        pending.cleanup,
      ),
    );
  }

  /**
   * Cancel the waiting run: it unwinds and its cleanup runs. A release that asks
   * the host comes back as a request (answer it to go on); cancelling that one
   * abandons the rest of the cleanup (§10.4).
   */
  cancel(): Outcome {
    const pending = this.#pending;
    this.#pending = null;
    if (pending === null || this.#telos.trapped) return { type: "cancelled" };
    if (pending.cleanup) {
      pending.execution.abandon();
      return { type: "cancelled" };
    }
    return this.#guard(pending.segments, () =>
      this.#settle(
        pending.execution,
        pending.execution.cancel(pending.token),
        pending.segments,
        true,
      ),
    );
  }
}

const isImport = (d: { readonly kind: Definition["kind"] }): boolean => d.kind === "import";

const viewsOf = (requests: ReadonlyArray<Outstanding>): ReadonlyArray<RequestView> =>
  requests.map(({ task, request }) => ({
    task,
    effect: request.effect,
    op: request.op,
    args: request.args.map(formatValue),
  }));

// --- errors ------------------------------------------------------------------------

class Located extends Error {
  readonly segments: ReadonlyArray<Segment>;
  readonly inner: unknown;
  constructor(inner: unknown, segments: ReadonlyArray<Segment>) {
    super("located");
    this.inner = inner;
    this.segments = segments;
  }
}
const withSegments = (e: unknown, segments: ReadonlyArray<Segment>): Located =>
  new Located(e, segments);

const kindOf = (e: TelosError): ReplError["kind"] =>
  e instanceof TelosWasmError && e.phase === "check" ? "check" : e.kind;

function toReplError(raw: unknown, segments: ReadonlyArray<Segment>): ReplError {
  const e = raw instanceof Located ? raw.inner : raw;
  const segs = raw instanceof Located ? raw.segments : segments;
  if (e instanceof TelosError) {
    const hint =
      e.kind === "syntax" && /^Expected a declaration/.test(e.reason)
        ? "Definitions and expressions go in separate inputs."
        : undefined;
    const base = { kind: kindOf(e), message: e.reason, ...(hint ? { hint } : {}) } as const;
    if (!e.loc) return base;
    const { loc } = e;
    // A position inside an imported standard module is that module's, not the session's.
    if (e instanceof TelosWasmError && e.origin !== undefined && e.origin !== ORIGIN) {
      return { ...base, message: `${base.message} (${e.origin}:${loc.line}:${loc.col})` };
    }
    const seg = segs.find((s) => loc.line >= s.start && loc.line < s.start + s.lines);
    if (!seg) return base;
    if (seg.owner !== null) {
      return { ...base, inDefinition: seg.owner, line: loc.line - seg.start + 1, col: loc.col };
    }
    const line = seg.inputLine + (loc.line - seg.start);
    const col = loc.line === seg.start ? Math.max(1, loc.col - seg.colShift) : loc.col;
    // A problem at the wrapper's closing brace means "the input ended too soon".
    // The brace is the wrapper's, not the user's: name what they can see.
    if (seg.inputEnd && line > seg.inputEnd.line) {
      const message = base.message.replace(/^Unexpected '\}'$/, "Unexpected end of input");
      return { ...base, message, ...seg.inputEnd };
    }
    return { ...base, line, col };
  }
  if (e instanceof TelosWasmTrap) {
    return {
      kind: "internal",
      message: `The Telos runtime trapped and was restarted; definitions are kept. (${String(e.cause)})`,
    };
  }
  return { kind: "internal", message: e instanceof Error ? e.message : String(e) };
}
