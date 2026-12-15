// The REPL engine: a persistent *session* on top of the Telos interpreter.
//
// Telos programs are made of declarations (effect, error, impl, machine, fn);
// the interpreter has no top-level statements and no top-level state. The
// engine therefore keeps a list of definition sources and rebuilds the
// program from them on every input:
//
//   - a definition input (starts with effect/error/impl/machine/fn) is split
//     into declarations; each replaces an earlier one of the same name and the
//     whole session is re-loaded to validate it (an invalid input is rejected
//     and the session is unchanged);
//   - anything else is an expression (or a few statements): it is wrapped as
//     the body of a hidden function and run against the session's definitions.
//
// Consequence: values do not outlive an input. `let` bindings and machine or
// handler state exist only inside the input that created them.
//
// This module has no DOM or worker dependencies so it can be unit-tested.

import { parse } from "../src/parser.ts";
import type * as Ast from "../src/ast.ts";
import {
  TelosError,
  Tuple,
  UNIT,
  err,
  formatValue,
  load,
  ok,
  type State,
  type Suspended,
  type Value,
} from "../src/index.ts";

export const ENTRY = "__it";
const PREFIX = `fn ${ENTRY}() { `;

export interface Definition {
  readonly name: string;
  readonly kind: "effect" | "error" | "impl" | "machine" | "fn";
  readonly source: string;
}

export interface ReplError {
  readonly kind: "syntax" | "runtime" | "host" | "internal";
  readonly message: string;
  /** Position inside the submitted input (1-based), when known. */
  readonly line?: number;
  readonly col?: number;
  /** Set when the position is inside an earlier definition rather than the input. */
  readonly inDefinition?: string;
  readonly hint?: string;
}

export type Outcome =
  | { readonly type: "empty" }
  | { readonly type: "defined"; readonly names: ReadonlyArray<string> }
  | { readonly type: "value"; readonly text: string }
  | {
      readonly type: "request";
      readonly effect: string;
      readonly op: string;
      readonly args: ReadonlyArray<string>;
    }
  | { readonly type: "cancelled" }
  | { readonly type: "error"; readonly error: ReplError };

const DEFINITION_START = /^(effect\s+[A-Z]|error\s+[A-Z]|impl\s|machine\s|fn\s+[A-Za-z_])/;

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

const declName = (d: Ast.Decl): string => d.name;
const declKind = (d: Ast.Decl): Definition["kind"] => {
  switch (d.kind) {
    case "EffectDecl":
      return "effect";
    case "ErrorDecl":
      return "error";
    case "ImplDecl":
      return "impl";
    case "MachineDecl":
      return "machine";
    case "FnDecl":
      return "fn";
  }
};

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

/** Split definition source into one chunk per declaration, cut at line starts. */
function splitDeclarations(input: string): Array<Definition & { readonly line: number }> {
  const decls = parse(input).decls;
  const lines = input.split("\n");
  return decls.map((decl, i) => {
    const first = i === 0 ? 1 : decl.loc.line;
    const next = decls[i + 1];
    const last = next ? next.loc.line - 1 : lines.length;
    return {
      name: declName(decl),
      kind: declKind(decl),
      source: lines
        .slice(first - 1, last)
        .join("\n")
        .trimEnd(),
      line: first,
    };
  });
}

// --- host answers ---------------------------------------------------------------
// When an expression performs an effect nobody handles, the REPL asks the user
// for the answer. Answers are written like Telos literals.

export function parseAnswer(text: string): Value {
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
    const word = /^-?\d+|^[A-Za-z_]\w*/.exec(text.slice(i))?.[0];
    if (word === undefined) return fail(`Unexpected '${c}'`);
    i += word.length;
    if (/^-?\d/.test(word)) return BigInt(word);
    if (word === "true") return true;
    if (word === "false") return false;
    if (word === "Ok" || word === "Err") {
      ws();
      if (text[i] !== "(") return fail(`Expected '(' after ${word}`);
      const inner = value();
      return word === "Ok" ? ok(inner) : err(inner);
    }
    return fail(
      `Cannot write ${word} as an answer; use Int, String, Bool, (), tuples, Ok(..), Err(..)`,
    );
  };
  const result = value();
  ws();
  if (i < text.length) fail("Unexpected trailing text");
  return result;
}

// --- the engine -------------------------------------------------------------------

export class ReplEngine {
  #defs: Array<Definition> = [];
  #pending: { token: Suspended; segments: ReadonlyArray<Segment> } | null = null;

  definitions(): ReadonlyArray<Definition> {
    return this.#defs;
  }

  hasPendingRequest(): boolean {
    return this.#pending !== null;
  }

  reset(): void {
    this.#defs = [];
    this.#pending = null;
  }

  /** Replace the session with previously accepted definitions (after a worker restart). */
  restore(defs: ReadonlyArray<Definition>): void {
    this.#defs = [...defs];
    this.#pending = null;
  }

  submit(input: string): Outcome {
    this.#pending = null;
    if (isBlank(input)) return { type: "empty" };
    try {
      return isDefinition(input) ? this.#define(input) : this.#evaluate(input);
    } catch (e) {
      return { type: "error", error: toReplError(e, []) };
    }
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
      chunks = splitDeclarations(input);
    } catch (e) {
      // Parsed on its own, so positions are already relative to the input.
      throw withSegments(e, [
        { start: 1, lines: lineCount(input), owner: null, inputLine: 1, colShift: 0 },
      ]);
    }
    const replaced = new Set(chunks.map((c) => c.name));
    const kept = this.#defs.filter((d) => !replaced.has(d.name));
    const { source, segments } = this.#compose(
      kept,
      chunks.map((c) => ({ source: c.source, line: c.line })),
      null,
    );
    try {
      load(source);
    } catch (e) {
      throw withSegments(e, segments);
    }
    this.#defs = [
      ...kept,
      ...chunks.map(({ name, kind, source: s }): Definition => ({ name, kind, source: s })),
    ];
    return { type: "defined", names: chunks.map((c) => c.name) };
  }

  #evaluate(input: string): Outcome {
    const wrapper = `${PREFIX}${input}\n}`;
    const { source, segments } = this.#compose(this.#defs, [], wrapper, input);
    try {
      const program = load(source);
      const caps = program.signature(ENTRY).requirements;
      return this.#settle(program.start(ENTRY, [], { capabilities: caps }), segments);
    } catch (e) {
      throw withSegments(e, segments);
    }
  }

  #settle(state: State, segments: ReadonlyArray<Segment>): Outcome {
    if (state.status === "done") return { type: "value", text: formatValue(state.value) };
    this.#pending = { token: state, segments };
    return {
      type: "request",
      effect: state.request.effect,
      op: state.request.op,
      args: state.request.args.map(formatValue),
    };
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
      value = parseAnswer(text);
    } catch (e) {
      // Keep waiting: the user can fix the answer.
      return {
        type: "error",
        error: { kind: "host", message: e instanceof Error ? e.message : String(e) },
      };
    }
    this.#pending = null;
    try {
      return this.#settle(pending.token.resume(value), pending.segments);
    } catch (e) {
      // A wrong-typed answer is a host error and the token is spent.
      return { type: "error", error: toReplError(e, pending.segments) };
    }
  }

  cancel(): Outcome {
    const pending = this.#pending;
    this.#pending = null;
    pending?.token.cancel();
    return { type: "cancelled" };
  }
}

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

function toReplError(raw: unknown, segments: ReadonlyArray<Segment>): ReplError {
  const e = raw instanceof Located ? raw.inner : raw;
  const segs = raw instanceof Located ? raw.segments : segments;
  if (e instanceof TelosError) {
    const hint =
      e.kind === "syntax" && /Expected a declaration/.test(e.reason)
        ? "Definitions and expressions go in separate inputs."
        : undefined;
    const base = { kind: e.kind, message: e.reason, ...(hint ? { hint } : {}) } as const;
    if (!e.loc) return base;
    const { loc } = e;
    const seg = segs.find((s) => loc.line >= s.start && loc.line < s.start + s.lines);
    if (!seg) return base;
    if (seg.owner !== null) {
      return { ...base, inDefinition: seg.owner, line: loc.line - seg.start + 1, col: loc.col };
    }
    const line = seg.inputLine + (loc.line - seg.start);
    const col = loc.line === seg.start ? Math.max(1, loc.col - seg.colShift) : loc.col;
    // A problem at the wrapper's closing brace means "the input ended too soon".
    if (seg.inputEnd && line > seg.inputEnd.line) return { ...base, ...seg.inputEnd };
    return { ...base, line, col };
  }
  if (e instanceof RangeError) {
    return {
      kind: "runtime",
      message: "Stack overflow: the recursion is too deep (or never ends).",
    };
  }
  return { kind: "internal", message: e instanceof Error ? e.message : String(e) };
}
