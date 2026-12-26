// The REPL engine: a persistent *session* on top of the Telos compiler, a
// WebAssembly module (blood/wasm/javascript.blood, through src/wasm/). The module parses
// and checks, and writes what is to run as JavaScript (docs/compiled-js.md), which runs
// through src/compiled.ts. There is no interpreter here, and the errors of both are the
// REPL's errors.
//
// Telos programs are made of declarations (effect, error, impl, machine, actor, fn, type);
// there are no top-level statements and no top-level state. The engine therefore
// keeps a list of definition sources and rebuilds the program from them on every
// input:
//
//   - a definition input (starts with effect/error/impl/machine/actor/fn/type/import or pub) is
//     split into declarations (the module's `outline`) and imports; each replaces an
//     earlier one of the same name and the whole session is loaded to validate it (an
//     invalid input is rejected and the session is unchanged);
//   - imports name the standard library (`import std/iterate {first}`): a session with
//     imports loads as a module graph whose only module of its own is the session,
//     and the Wasm module answers `std/...` from the library compiled into it. Any
//     other path is refused: the REPL has no files to import.
//   - anything else is an expression (or a few statements): it is wrapped as the
//     body of a hidden function, compiled with the definitions it uses, and run.
//
// Consequence: values do not outlive an input. `let` bindings and machine or
// handler state exist only inside the input that created them.
//
// This module has no DOM or worker dependencies so it can be unit-tested in Node
// against the same module the browser loads. How a JavaScript module is made from its text
// differs between the two, so whoever makes an engine gives that (`Evaluate`).

import { Option, Schema } from "effect";
import { compiled, type CompiledModule } from "../src/compiled.ts";
import { ContractEffect, ContractTypeDecl, type ContractType } from "../src/wasm/contract.ts";
import {
  Execution,
  TelosError,
  TelosWasm,
  TelosWasmError,
  TelosWasmTrap,
  formatValue,
  moduleFailed,
  withWithdrawn,
  type Outstanding,
  type Program,
  type Step,
  type Value,
} from "../src/wasm/index.ts";
import { constructorsOf, hintFor, parseAnswer, type Expectation } from "./answer.ts";
import {
  INPUT,
  drawing,
  positionOf,
  type Composed,
  type Drawing,
  type Segment,
} from "./drawing.ts";
import type { AnswerHint } from "./hint.ts";

export const ENTRY = "__it";

/** Makes a module of the JavaScript that the compiler wrote. */
export type Evaluate = (javascript: string) => Promise<CompiledModule>;

/**
 * Bounds for one input's run. The runtime's defaults (2^21 frames) take seconds to
 * reach; a REPL should report runaway recursion well inside its timeout, and these
 * leave the examples and ordinary recursion far from the limit.
 */
export const REPL_LIMITS = {
  maxFrames: 100_000,
  // `List.filled` or a spread above this ends the input with list-limit instead of asking the
  // browser for hundreds of megabytes (the runtime's default is 2^24 items).
  maxListItems: 1_000_000,
} as const;
/**
 * How much of one value the page gets. A few doublings make a String of tens of megabytes, which
 * takes the worker no time and the page's layout all of its memory.
 */
export const LONGEST_TEXT = 100_000;
const PREFIX = `fn ${ENTRY}() { `;
/** The name of a definition, or of an import, that takes `ENTRY`. */
const TAKEN = new RegExp(`\\b${ENTRY}\\b`);

export interface Definition {
  readonly name: string;
  readonly kind:
    | "effect"
    | "error"
    | "errorset"
    | "impl"
    | "machine"
    | "actor"
    | "fn"
    | "type"
    | "import";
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
  /** The error with its source, when it has a place in it. */
  readonly drawing?: Drawing;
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
      /** The answer the operation expects, when its type is known. */
      readonly expects?: AnswerHint;
    }
  | { readonly type: "cancelled"; readonly withdrawn?: ReadonlyArray<RequestView> }
  | { readonly type: "error"; readonly error: ReplError };

const DEFINITION_START =
  /^(effect\s+[A-Z]|error\s+[A-Z]|impl[\s<]|let\s+[A-Za-z_]\w*\s*=\s*impl\b|machine\s|actor\s+[A-Z]|fn\s+[A-Za-z_]|type\s+[A-Z]|import\s|pub[ \t]+[a-z])/;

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

const lineCount = (s: string): number => s.split("\n").length;

/** The start of an import, and the text that names its module (spec §11.5). */
const IMPORT = /^(?:pub[ \t]+)?import\s+("(?:[^"\\]|\\.)*"|[^\s{]*)/;

/**
 * The imports of `input`, each a definition named by what it imports
 * (`std/iterate {first}`), and the input with their lines blanked (so positions stay).
 * An import starts a line and runs to the line where its braces close.
 */
function splitImports(input: string): {
  readonly imports: Array<Definition & { readonly line: number }>;
  readonly rest: string;
} {
  const lines = input.split("\n");
  const imports: Array<Definition & { readonly line: number }> = [];
  const uncommented = (line: string) => line.replace(/\/\/.*/, "");
  const open = (t: string) => (t.match(/\{/g) ?? []).length - (t.match(/\}/g) ?? []).length;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i] ?? "";
    const [start, path] = IMPORT.exec(line) ?? [];
    if (start === undefined || path === undefined) continue;
    // `//` inside a path, as in `https://`, starts no comment.
    let after = uncommented(line.slice(start.length));
    let end = i;
    while (open(after) > 0 && end + 1 < lines.length)
      after += `\n${uncommented(lines[++end] ?? "")}`;
    const name = `${path}${after}`
      .trimEnd()
      .replace(/\s+/g, " ")
      .replace(/\.? ?\{ ?/, " {")
      .replace(/,? ?\}/, "}");
    const source = lines
      .slice(i, end + 1)
      .join("\n")
      .trimEnd();
    imports.push({ name, kind: "import", source, line: i + 1 });
    lines.fill("", i, end + 1);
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
// for the answer (answer.ts reads it, as the operation's answer type when known).

export {
  NO_CONSTRUCTORS,
  constructorsOf,
  hintFor,
  parseAnswer,
  type Constructors,
  type Expectation,
} from "./answer.ts";

/** The parts of the host contract the answers need (docs/host-contract.md). */
const AnswerContract = Schema.Struct({
  effects: Schema.Record(Schema.String, ContractEffect),
  types: Schema.Record(Schema.String, ContractTypeDecl),
});
const decodeAnswerContract = Schema.decodeUnknownOption(AnswerContract);

/**
 * What each operation the entry reaches expects as its answer, by `Effect.Op`. An
 * operation whose answer is a type parameter (`State<T>.Get -> T`) has none: its
 * answer is read as a plain literal. Empty when the module cannot describe the
 * program.
 */
function expectationsOf(program: Program): ReadonlyMap<string, Expectation> {
  const out = new Map<string, Expectation>();
  let raw: unknown;
  try {
    raw = program.contract([ENTRY]);
  } catch {
    return out;
  }
  const contract = Option.getOrUndefined(decodeAnswerContract(raw));
  if (contract === undefined) return out;
  const generic = (t: ContractType): boolean => {
    switch (t.kind) {
      case "var":
      case "unknown":
      case "internal":
      case "function":
        return true;
      case "tuple":
        return t.items.some(generic);
      case "list":
      case "option":
        return generic(t.item);
      case "result":
        return generic(t.ok);
      case "record":
        return t.fields.some((f) => generic(f.type));
      case "named":
        return t.args.some(generic);
      default:
        return false;
    }
  };
  for (const [name, effect] of Object.entries(contract.effects)) {
    for (const op of effect.operations ?? []) {
      if (generic(op.answer)) continue;
      const key = `${name}.${op.name}`;
      out.set(key, { op: key, type: op.answer, written: op.written_answer, types: contract.types });
    }
  }
  return out;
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
  readonly composed: Composed;
  readonly cleanup: boolean;
  /** The answer each operation expects (`expectationsOf`). */
  readonly expectations: ReadonlyMap<string, Expectation>;
}

export class ReplEngine {
  readonly #instantiate: () => TelosWasm;
  readonly #evaluate: Evaluate;
  #telos: TelosWasm;
  #defs: Array<Definition> = [];
  #pending: Pending | null = null;

  /**
   * `instantiate` makes a fresh instance of the module; it is called now and again
   * after a trap (a trapped instance is unusable).
   */
  constructor(instantiate: () => TelosWasm, evaluate: Evaluate) {
    this.#instantiate = instantiate;
    this.#evaluate = evaluate;
    this.#telos = instantiate();
  }

  /** An engine over a compiled module (instantiated synchronously, as a worker may). */
  static fromModule(module: WebAssembly.Module, evaluate: Evaluate): ReplEngine {
    return new ReplEngine(() => TelosWasm.instantiateSync(module), evaluate);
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

  /** Take one input. Wait for its outcome before the next call. */
  async submit(input: string): Promise<Outcome> {
    this.#drop();
    if (isBlank(input)) return { type: "empty" };
    if (isDefinition(input)) return this.#guard(NOTHING, () => this.#define(input));
    try {
      return await this.#run(input);
    } catch (e) {
      return this.#failed(e, NOTHING);
    }
  }

  /**
   * Drop a waiting run (a new input replaces it): it is cancelled and its cleanup
   * runs; a release that asks the host is not waited for: the rest of the cleanup
   * is abandoned (§10.4), as nobody is there to answer.
   */
  #drop(): void {
    const pending = this.#pending;
    this.#pending = null;
    if (pending === null) return;
    try {
      pending.execution.dispose();
    } catch {
      // Already finished or freed: nothing left to unwind.
    }
  }

  /** Run `f`; a thrown error becomes an error outcome. */
  #guard(composed: Composed, f: () => Outcome): Outcome {
    try {
      return f();
    } catch (e) {
      return this.#failed(e, composed);
    }
  }

  /** The outcome for a thrown error; after a trap there is a fresh instance. */
  #failed(raw: unknown, around: Composed): Outcome {
    const [e, composed] = raw instanceof Located ? [raw.inner, raw.composed] : [raw, around];
    if (e instanceof TelosWasmTrap || this.#telos.trapped) this.#telos = this.#instantiate();
    const error = toReplError(e, composed.segments);
    const drawn = this.#draw(e, error.message, composed);
    return { type: "error", error: drawn === undefined ? error : { ...error, drawing: drawn } };
  }

  /** `e` as a picture. An error of the drawing itself leaves the text. */
  #draw(e: unknown, message: string, composed: Composed): Drawing | undefined {
    if (!(e instanceof TelosWasmError)) return undefined;
    const decided = e.diagnostics.find(
      (d) => d.message === e.reason && d.line === e.loc?.line && d.col === e.loc?.col,
    );
    if (decided === undefined) return undefined;
    try {
      return drawing(this.#telos, decided, message, composed);
    } catch {
      if (this.#telos.trapped) this.#telos = this.#instantiate();
      return undefined;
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
      load: () => ({ origin: INPUT, text: source }),
    });
  }

  #compose(
    defs: ReadonlyArray<Definition>,
    extra: ReadonlyArray<{ source: string; line: number }>,
    wrapper: string | null,
    input: string,
  ): Composed {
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
    return { source: parts.join("\n"), input, segments };
  }

  #define(input: string): Outcome {
    let chunks: ReturnType<typeof splitDeclarations>;
    try {
      chunks = splitDeclarations(this.#telos, input);
    } catch (e) {
      // Parsed on its own, so positions are already relative to the input.
      const segments = [
        { start: 1, lines: lineCount(input), owner: null, inputLine: 1, colShift: 0 },
      ];
      throw new Located(e, { source: input, input, segments });
    }
    if (chunks.some((c) => TAKEN.test(c.name))) {
      const message = `The REPL runs expressions as a function named ${ENTRY}; choose another name`;
      return { type: "error", error: { kind: "check", message } };
    }
    // A definition replaces an earlier one of the same name, including a standalone
    // error that a new error group now declares.
    const replaced = new Set(chunks.flatMap((c) => [c.name, ...(c.declares ?? [])]));
    const kept = this.#defs.filter((d) => !replaced.has(d.name));
    const composed = this.#compose(
      kept,
      chunks.map((c) => ({ source: c.source, line: c.line })),
      null,
      input,
    );
    try {
      const imports = kept.some(isImport) || chunks.some(isImport);
      this.#load(composed.source, imports).dispose();
    } catch (e) {
      throw new Located(e, composed);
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

  async #run(input: string): Promise<Outcome> {
    const wrapper = `${PREFIX}${input}\n}`;
    const composed = this.#compose(this.#defs, [], wrapper, input);
    try {
      const checked = this.#load(composed.source, this.#defs.some(isImport));
      let javascript: string;
      let expectations: ReadonlyMap<string, Expectation>;
      try {
        expectations = expectationsOf(checked);
        javascript = checked.compile({ entries: [ENTRY] });
      } finally {
        checked.dispose();
      }
      const program = compiled(await this.#evaluate(javascript));
      const capabilities = program.signature(ENTRY).requirements;
      const execution = program.open(ENTRY, [], { capabilities, limits: REPL_LIMITS });
      return this.#settle(execution, execution.run(), composed, expectations);
    } catch (e) {
      throw new Located(e, composed);
    }
  }

  #settle(
    execution: Execution,
    step: Exclude<Step, { status: "paused" }>,
    composed: Composed,
    expectations: ReadonlyMap<string, Expectation>,
    cleanup = false,
  ): Outcome {
    const withdrawn = viewsOf(step.withdrawn ?? []);
    const also = withdrawn.length > 0 ? { withdrawn } : {};
    if (step.status === "done") return { type: "value", text: shown(step.value), ...also };
    if (step.status === "cancelled") return { type: "cancelled", ...also };
    const pending = { execution, token: step.token, composed, cleanup, expectations };
    this.#pending = pending;
    return { ...this.#ask(pending), ...also };
  }

  /** The request `pending` asks the user, with the others waiting beside it. */
  #ask(pending: Pending): Extract<Outcome, { type: "request" }> {
    const outstanding = pending.execution.outstanding();
    const asked = outstanding.find((o) => o.token === pending.token);
    if (asked === undefined) throw new TelosError("host", "The request is no longer waiting");
    const waiting = viewsOf(outstanding.filter((o) => o !== asked));
    const expected = pending.expectations.get(`${asked.request.effect}.${asked.request.op}`);
    return {
      type: "request",
      effect: asked.request.effect,
      op: asked.request.op,
      args: asked.request.args.map(shown),
      ...(asked.task === "0" && waiting.length === 0 ? {} : { task: asked.task }),
      ...(waiting.length > 0 ? { waiting } : {}),
      ...(expected ? { expects: hintFor(expected) } : {}),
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
    return this.#guard(pending.composed, () => {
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
      // `outline` reads one source, so an import in it is an error.
      const definitions = this.#defs
        .filter((d) => !isImport(d))
        .map((d) => d.source)
        .join("\n");
      const asked = pending.execution.outstanding().find((o) => o.token === pending.token);
      const expected =
        asked && pending.expectations.get(`${asked.request.effect}.${asked.request.op}`);
      value = parseAnswer(text, constructorsOf(this.#telos, definitions), expected);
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
      if (e instanceof TelosWasmError) {
        return { type: "error", error: toReplError(e, []) };
      }
      return this.#guard(pending.composed, () => {
        throw e;
      });
    }
    this.#pending = null;
    return this.#guard(pending.composed, () =>
      this.#settle(
        pending.execution,
        withWithdrawn(withdrawn, pending.execution.run()),
        pending.composed,
        pending.expectations,
        pending.cleanup,
      ),
    );
  }

  /**
   * Cancel the waiting run instead of answering it: it unwinds and its cleanup runs. An
   * acquire that waits on that answer ends without a resource (§9.7). An acquire or a release
   * that asks the host comes back as a request (answer it to go on); cancelling a release's
   * abandons the rest of the cleanup (§10.4).
   */
  cancel(): Outcome {
    const pending = this.#pending;
    this.#pending = null;
    if (pending === null) return { type: "cancelled" };
    return this.#guard(pending.composed, () => {
      const start = pending.execution.beginCancel(pending.token, { failed: true });
      if (pending.cleanup && start === "deferred") {
        pending.execution.abandon();
        return { type: "cancelled" };
      }
      return this.#settle(
        pending.execution,
        pending.execution.run(),
        pending.composed,
        pending.expectations,
        true,
      );
    });
  }
}

/** `text`, or its first `LONGEST_TEXT` characters and how many more there are. */
const cut = (text: string): string =>
  text.length <= LONGEST_TEXT
    ? text
    : `${text.slice(0, LONGEST_TEXT)}… (${text.length - LONGEST_TEXT} more characters)`;

const shown = (value: Value): string => cut(formatValue(value));

const isImport = (d: { readonly kind: Definition["kind"] }): boolean => d.kind === "import";

const viewsOf = (requests: ReadonlyArray<Outstanding>): ReadonlyArray<RequestView> =>
  requests.map(({ task, request }) => ({
    task,
    effect: request.effect,
    op: request.op,
    args: request.args.map(shown),
  }));

// --- errors ------------------------------------------------------------------------

class Located extends Error {
  readonly composed: Composed;
  readonly inner: unknown;
  constructor(inner: unknown, composed: Composed) {
    super("located");
    this.inner = inner;
    this.composed = composed;
  }
}
/** For an error that is in no program. */
const NOTHING: Composed = { source: "", input: "", segments: [] };

const kindOf = (e: TelosError): ReplError["kind"] =>
  e instanceof TelosWasmError && e.phase === "check" ? "check" : e.kind;

function toReplError(e: unknown, segments: ReadonlyArray<Segment>): ReplError {
  if (e instanceof TelosError) {
    const hint =
      e.kind === "syntax" && /^Expected a declaration/.test(e.reason)
        ? "Definitions and expressions go in separate inputs."
        : undefined;
    const base = { kind: kindOf(e), message: cut(e.reason), ...(hint ? { hint } : {}) } as const;
    if (!e.loc) return base;
    const { loc } = e;
    // A position inside an imported standard module is that module's, not the session's.
    if (e instanceof TelosWasmError && e.origin !== undefined && e.origin !== INPUT) {
      return { ...base, message: `${base.message} (${e.origin}:${loc.line}:${loc.col})` };
    }
    const at = positionOf(segments, loc);
    if (at === undefined) return base;
    const { owner, line, col } = at;
    if (owner !== null) return { ...base, inDefinition: owner, line, col };
    // A problem at the wrapper's closing brace means "the input ended too soon".
    // The brace is the wrapper's, not the user's: name what they can see.
    if (!at.beyond) return { ...base, line, col };
    const message = base.message.replace(/^Unexpected '\}'$/, "Unexpected end of input");
    return { ...base, message, line, col };
  }
  if (e instanceof TelosWasmTrap) {
    return {
      kind: "internal",
      message: `The Telos compiler trapped and was restarted; definitions are kept. (${String(e.cause)})`,
    };
  }
  return { kind: "internal", message: cut(e instanceof Error ? e.message : String(e)) };
}
