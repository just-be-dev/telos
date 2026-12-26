// The Telos runtime (blood/wasm) as a WebAssembly module, behind the
// embedding shape the JS API has always had:
//
//   const telos = await TelosWasm.instantiate(bytes);   // target/wasm/telos.wasm
//   const program = telos.load(source);                 // every load gate runs in the module
//   program.call("main");
//   let s = program.start("flow", [], { capabilities: ["Approval"] });
//   while (s.status === "suspended") s = s.resume(answerFor(s.request));
//   await program.run("flow", [], { Approval: { Wait: async (text) => true } });
//   program.dispose();
//
// Portable: no Node APIs, so it runs in browsers and workers too. The module imports
// nothing; this file owns its memory views and speaks the JSON protocol documented
// in docs/wasm-protocol.md. Values are those of src/values.ts: Int is a BigInt
// (exact both ways), String, Bool, UNIT, Tuple and Variant; plus the forms
// added here: Float is a JS number and List a frozen JS array (provisional,
// P6/P9), a record is a `RecordValue` (its fields by name) and a `Range` a
// `RangeValue` (its two BigInt bounds, spec §2.3.7). A union
// value is a `Variant` whose `family` is the union that declares its constructor
// (its nominal identity, spec §2.3.3); `Some`/`None` have the family "Option".
// Functions and other values that cannot leave the runtime arrive as `Opaque`.
//
// A failure here is the runtime's answer; there is no other implementation
// to fall back to.

import { TelosError, type Loc, type TelosErrorKind } from "../errors.ts";
import type { HostContract } from "./contract.ts";
import {
  ERROR_FAMILY,
  RESULT_FAMILY,
  Tuple,
  UNIT,
  Variant,
  sourceName,
  type Value,
} from "../values.ts";
import {
  ModuleGraph,
  driveAsync,
  driveSync,
  type LoadModulesOptions,
  type ModuleGraphOptions,
  type ModuleLoader,
  type ModuleRequest,
  type SyncModuleLoader,
} from "./modules.ts";
import { RunTrace, type JsonTraceEvent, type TracedEnd, type Tracer } from "./trace.ts";
import { watcher, type WatchedRun } from "./watch.ts";

// --- values ----------------------------------------------------------------------

/** A value the runtime cannot hand to the host (a function, a handler...). */
export class Opaque {
  readonly text: string;
  constructor(text: string) {
    this.text = text;
    Object.freeze(this);
  }
  toString(): string {
    return this.text;
  }
}

const isIterable = <A>(x: object): x is Iterable<A> => Symbol.iterator in x;

/**
 * A record (spec §2.3.2): its fields by name, frozen. Fields are kept in name order,
 * the order the runtime prints them in (`{ age: 36, name: "Ada" }`).
 */
export class RecordValue {
  readonly fields: Readonly<Record<string, Value>>;
  constructor(fields: Readonly<Record<string, Value>> | Iterable<readonly [string, Value]>) {
    const entries: Array<readonly [string, Value]> = isIterable(fields)
      ? Array.from(fields)
      : Object.entries(fields);
    const names = new Set<string>();
    for (const [name] of entries) {
      if (names.has(name)) throw new TelosError("host", `A record cannot repeat field ${name}`);
      names.add(name);
    }
    entries.sort(([a], [b]) => compareNames(a, b));
    // No prototype: a field may be called `toString` or `__proto__`.
    const out: Record<string, Value> = Object.create(null);
    for (const [name, value] of entries) {
      Object.defineProperty(out, name, { value, enumerable: true });
    }
    this.fields = Object.freeze(out);
    Object.freeze(this);
  }
  toString(): string {
    return formatValue(this);
  }
}

/** Code-point order, as the runtime orders field names (UTF-8 byte order). */
function compareNames(a: string, b: string): number {
  const x = Array.from(a, (c) => c.codePointAt(0) ?? 0);
  const y = Array.from(b, (c) => c.codePointAt(0) ?? 0);
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d !== 0) return d;
  }
  return x.length - y.length;
}

/**
 * A `Range` (spec §2.3.7): the `Int`s from `first` to `last`, both included, held
 * as its two bounds and never materialized. Empty when `first > last`; two ranges
 * are the same value when their bounds are (`1..0` and `2..0` differ). It crosses
 * the boundary as `{"t":"range","first":"-5","last":"3"}`.
 */
export class RangeValue {
  readonly first: bigint;
  readonly last: bigint;
  constructor(first: bigint, last: bigint) {
    if (typeof first !== "bigint" || typeof last !== "bigint") {
      throw new TelosError(
        "host",
        `A Range has Int (BigInt) bounds, got ${describeJs(first)} and ${describeJs(last)}`,
      );
    }
    this.first = first;
    this.last = last;
    Object.freeze(this);
  }
  /** Whether no integer lies in the range (`first > last`). */
  get isEmpty(): boolean {
    return this.first > this.last;
  }
  /** Whether `n` lies in the range, as a range pattern matches it. */
  includes(n: bigint): boolean {
    return this.first <= n && n <= this.last;
  }
  /** Whether `other` is a range with the same bounds (Telos `==`). */
  equals(other: unknown): boolean {
    return other instanceof RangeValue && other.first === this.first && other.last === this.last;
  }
  /** As Telos writes it: `-5..3`. */
  toString(): string {
    return `${this.first}..${this.last}`;
  }
}

/** The protocol's decimal text for an `Int`, as the runtime reads it (`-?[0-9]+`). */
const DECIMAL = /^-?[0-9]+$/;

export const OPTION_FAMILY = "Option";
/** `Some(value)`. */
export const some = (value: Value): Variant => new Variant(OPTION_FAMILY, "Some", [value]);
/** `None`. */
export const none: Variant = new Variant(OPTION_FAMILY, "None", []);

type Json = null | boolean | number | string | ReadonlyArray<Json> | { readonly [k: string]: Json };

/** The value families the protocol names; any other `Variant.family` is a declared type. */
const FAMILIES = new Set(["Result", "Option", "error"]);

/** Encode a host value; throws a host `TelosError` for a JS value Telos has no type for. */
export function encodeValue(value: unknown): Json {
  // An explicit stack: a deep host value does not overflow the JS stack.
  const root: { v?: Json } = {};
  const work: Array<[unknown, (j: Json) => void]> = [[value, (j) => (root.v = j)]];
  for (let next = work.pop(); next !== undefined; next = work.pop()) {
    const [v, put] = next;
    if (typeof v === "bigint") put({ t: "int", v: v.toString() });
    else if (typeof v === "number") put({ t: "float", v: floatText(v) });
    else if (typeof v === "boolean") put({ t: "bool", v });
    else if (typeof v === "string") put({ t: "string", v });
    else if (v === UNIT) put({ t: "unit" });
    else if (v instanceof RangeValue) {
      put({ t: "range", first: v.first.toString(), last: v.last.toString() });
    } else if (v instanceof RecordValue) {
      const out: Record<string, Json> = {};
      for (const [name, item] of Object.entries(v.fields)) {
        // defineProperty: `__proto__` is a field name like any other.
        Object.defineProperty(out, name, { value: null, enumerable: true, writable: true });
        work.push([item, (j) => (out[name] = j)]);
      }
      put({ t: "record", fields: out });
    } else if (Array.isArray(v) || v instanceof Tuple || v instanceof Variant) {
      const items: ReadonlyArray<unknown> = Array.isArray(v)
        ? v
        : v instanceof Tuple
          ? v.items
          : v.fields;
      const out: Array<Json> = Array.from({ length: items.length }, () => null);
      // Not forEach, which skips the holes of an array.
      for (const [i, item] of items.entries()) work.push([item, (j) => (out[i] = j)]);
      if (Array.isArray(v)) put({ t: "list", items: out });
      else if (v instanceof Tuple) put({ t: "tuple", items: out });
      else {
        const family = FAMILIES.has(v.family) ? { family: v.family } : { named: v.family };
        put({ t: "variant", ...family, tag: v.tag, fields: out });
      }
    } else if (v instanceof Opaque) put({ t: "opaque", text: v.text });
    else throw new TelosError("host", `Telos has no type for ${describeJs(v)}`);
  }
  return root.v ?? null;
}

function describeJs(v: unknown): string {
  if (v === undefined) return "undefined";
  if (v === null) return "null";
  if (typeof v === "function") return "a JS function";
  return `a JS ${typeof v}`;
}

/**
 * A JS number as the protocol writes a Float: its shortest round-trip decimal
 * (`-0` keeps its sign; `NaN` and `Infinity` reach the runtime, which refuses them).
 */
function floatText(x: number): string {
  return Object.is(x, -0) ? "-0" : String(x);
}

/** A value as the protocol encodes it (docs/wasm-protocol.md). */
export type JsonValue =
  | { readonly t: "unit" }
  | { readonly t: "bool"; readonly v: boolean }
  | { readonly t: "int"; readonly v: string }
  | { readonly t: "float"; readonly v: string }
  | { readonly t: "string"; readonly v: string }
  | { readonly t: "range"; readonly first: string; readonly last: string }
  | { readonly t: "list"; readonly items: ReadonlyArray<JsonValue> }
  | { readonly t: "tuple"; readonly items: ReadonlyArray<JsonValue> }
  | {
      readonly t: "variant";
      readonly family?: string;
      readonly named?: string;
      readonly tag: string;
      readonly fields: ReadonlyArray<JsonValue>;
    }
  | { readonly t: "record"; readonly fields: Readonly<Record<string, JsonValue>> }
  | { readonly t: "opaque"; readonly text: string };

/** Decode a value the runtime sent (its encoding is trusted; nesting is bounded by it). */
export function decodeValue(j: JsonValue): Value {
  switch (j.t) {
    case "unit":
      return UNIT;
    case "bool":
      return j.v;
    case "int":
      return BigInt(j.v);
    case "float":
      return Number(j.v);
    case "string":
      return j.v;
    case "range":
      return new RangeValue(decimal(j, "first"), decimal(j, "last"));
    case "list":
      return Object.freeze(j.items.map(decodeValue));
    case "tuple":
      return new Tuple(j.items.map(decodeValue));
    case "variant":
      return new Variant(j.family ?? j.named ?? "", j.tag, j.fields.map(decodeValue));
    case "record":
      return new RecordValue(
        Object.entries(j.fields).map(([name, item]) => [name, decodeValue(item)] as const),
      );
    case "opaque":
      return new Opaque(j.text);
    default:
      throw new Error(`telos-wasm sent an unknown value ${JSON.stringify(j)}`);
  }
}

/** One bound of a `range` value, checked to be the decimal text of an `Int`. */
function decimal(j: JsonValue & { readonly t: "range" }, name: "first" | "last"): bigint {
  const text: unknown = j[name];
  if (typeof text !== "string" || !DECIMAL.test(text)) {
    throw new Error(
      `telos-wasm sent a range whose ${name} is not decimal digits: ${JSON.stringify(j)}`,
    );
  }
  return BigInt(text);
}

/**
 * How Telos writes a Float (as the runtime does: the shortest
 * round-trip form): always with a fraction or an exponent, `3.0`, `-0.0`, `0.1`,
 * `1e16`, `1.25e-7`; plain decimals for magnitudes in [1e-4, 1e16).
 */
export function formatFloat(x: number): string {
  if (Number.isNaN(x)) return "NaN";
  if (!Number.isFinite(x)) return x > 0 ? "inf" : "-inf";
  if (x === 0) return Object.is(x, -0) ? "-0.0" : "0.0";
  const abs = Math.abs(x);
  if (abs >= 1e-4 && abs < 1e16) {
    // JS writes plain decimals for magnitudes in [1e-6, 1e21), with the same digits.
    const text = String(x);
    const point = text.indexOf(".");
    return point < 0 ? `${text}.0` : larger(x, text, x.toFixed(text.length - point - 1));
  }
  const text = x.toExponential();
  const digits = text.replace(/e.*|[-.]/g, "").length;
  return larger(x, text, x.toExponential(digits - 1)).replace("e+", "e");
}

/**
 * Where `x` is exactly halfway between two numbers as short, JavaScript's `shortest` has the even
 * one and Telos takes the larger, as JavaScript does when it is told how many digits to write.
 */
const larger = (x: number, shortest: string, rounded: string): string =>
  Number(rounded) === x ? rounded : shortest;

/**
 * A value as Telos writes it (the runtime's `format_value`): a Float is a JS number, a List a
 * JS array. What Telos has no form for is `String(v)`.
 */
export function formatValue(v: Value): string {
  let out = "";
  // Text that is due, and values, whose text is.
  const work: Array<string | { readonly value: Value }> = [{ value: v }];
  const put = (open: string, items: ReadonlyArray<Value>, close: string, names?: string[]) => {
    out += open;
    work.push(close);
    for (let i = items.length - 1; i >= 0; i--) {
      work.push({ value: items[i] });
      work.push((i > 0 ? ", " : "") + (names === undefined ? "" : `${names[i]}: `));
    }
  };
  for (let x = work.pop(); x !== undefined; x = work.pop()) {
    if (typeof x === "string") {
      out += x;
      continue;
    }
    const { value } = x;
    if (typeof value === "string") out += JSON.stringify(value);
    else if (typeof value === "number") out += formatFloat(value);
    else if (Array.isArray(value)) put("[", value, "]");
    else if (value instanceof Tuple) put("(", value.items, ")");
    else if (value instanceof Variant) {
      out += sourceName(value.tag);
      if (value.fields.length > 0) put("(", value.fields, ")");
    } else if (value instanceof RecordValue) {
      const names = Object.keys(value.fields);
      if (names.length > 0) put("{ ", Object.values(value.fields), " }", names);
      else out += "{}";
    } else out += String(value);
  }
  return out;
}

/** The standard library a Telos module bundles (`TelosWasm#standardLibrary`). */
export interface StandardLibrary {
  readonly version: string;
  readonly modules: ReadonlyArray<{
    /** The logical path, e.g. `std/list`: what `import` names. */
    readonly path: string;
    /** The name diagnostics give it, e.g. `std/list.telos`. */
    readonly origin: string;
    readonly source: string;
  }>;
}

// --- diagnostics and errors -------------------------------------------------------

/** One diagnostic as the runtime reports it. */
export interface Diagnostic {
  /** "syntax", "check", "runtime" or "host". */
  readonly phase: string;
  /** "error", "warning" or "note". */
  readonly severity: string;
  /** A stable code such as "type-mismatch". */
  readonly code: string;
  readonly message: string;
  /** Byte offsets into the UTF-8 source. */
  readonly span?: { readonly start: number; readonly end: number };
  /** 1-based line and UTF-16 column, as `TelosError#loc`. */
  readonly line?: number;
  readonly col?: number;
  /** UTF-16 offsets, as an editor (or a JS string) indexes the source. */
  readonly range?: { readonly from: number; readonly to: number };
  /** The diagnostic rendered with its source line. */
  readonly rendered?: string;
  /**
   * In a module graph: the origin (path or URL) of the module the span is in, as
   * the loader gave it. `span`, `line`, `col` and `range` are within that module.
   */
  readonly origin?: string;
  /** What led to it, in order: the calls down to a request, say. Only the module built from `blood/` has it. */
  readonly related?: ReadonlyArray<RelatedPlace>;
  /** What to write instead. Only the module built from `blood/` has it. */
  readonly help?: DiagnosticHelp;
}

/** How `TelosWasm#draw` draws. */
export interface DrawOptions {
  /** Columns of a monospace font; 80 without it. A line that has more shows the part around its places. */
  readonly width?: number;
  /** ANSI color codes, as on a terminal. */
  readonly color?: boolean;
  /** `false` draws in ASCII. */
  readonly unicode?: boolean;
}

/** Where something is, as in `Diagnostic`. */
export type DiagnosticPlace = Pick<Diagnostic, "span" | "line" | "col" | "range" | "origin">;

/** A place that explains a diagnostic. */
export interface RelatedPlace extends DiagnosticPlace {
  /** Goes on from `text`: "needs Clock". */
  readonly message: string;
  /** The source there, cut to one short line. */
  readonly text?: string;
}

export interface DiagnosticHelp {
  readonly message: string;
  /** The change it describes, when one edit makes it: `text` replaces the source at the place. */
  readonly edit?: DiagnosticPlace & { readonly text: string };
}

type Response<A> =
  | { readonly ok: A; readonly error?: undefined }
  | { readonly ok?: undefined; readonly error: JsonFailure };

/** @internal A refusal or a defect as the protocol writes it. */
export interface JsonFailure {
  readonly kind: string;
  readonly reason: string;
  readonly limitation: boolean;
  readonly code?: string;
  readonly message?: string;
  readonly loc?: Loc;
  readonly origin?: string;
  readonly diagnostics: ReadonlyArray<Diagnostic>;
  /** Of a step that ended the run: the requests it withdrew. */
  readonly withdrawn?: ReadonlyArray<JsonOutstanding>;
  /** Of a step that ended a traced run: what it told. */
  readonly events?: ReadonlyArray<JsonTraceEvent>;
}

/**
 * A failure the runtime reported. A `TelosError`, so callers and the
 * Effect API can catch it as one; `kind` folds the checker into
 * "syntax" (a load-time rejection), and `phase` keeps it apart.
 */
export class TelosWasmError extends TelosError {
  /** The deciding diagnostic's phase: "syntax", "check", "runtime" or "host". */
  readonly phase: string;
  /** The deciding diagnostic's code, e.g. "type-mismatch" or "malformed-request". */
  readonly code: string;
  /**
   * Why the façade refused: "syntax", "rejected", "incomplete", "failed", "host",
   * "module" when a module graph did not load or link, or "artifact" when
   * `loadArtifact` refused the bytes.
   */
  readonly failure: string;
  /** In a module graph: the origin of the module `loc` is in. */
  readonly origin?: string;
  /** True when the program is valid Telos the runtime does not run yet. */
  readonly limitation: boolean;
  readonly diagnostics: ReadonlyArray<Diagnostic>;
  /** When a step ended the run with a defect: the requests it withdrew, as `Step.withdrawn`. */
  readonly withdrawn: ReadonlyArray<Outstanding>;
  /** @internal When a step ended a traced run with a defect: what it told. */
  readonly events: ReadonlyArray<JsonTraceEvent> | undefined;

  constructor(f: JsonFailure, decode: Decode = decodeValue) {
    const kind: TelosErrorKind =
      f.kind === "runtime" ? "runtime" : f.kind === "host" ? "host" : "syntax";
    super(kind, f.message ?? f.reason, f.loc);
    this.name = "TelosWasmError";
    this.phase = f.kind;
    this.code = f.code ?? "";
    this.failure = f.reason;
    this.limitation = f.limitation;
    this.diagnostics = Object.freeze([...f.diagnostics]);
    this.withdrawn = decodeWithdrawn(decode, f.withdrawn);
    this.events = f.events;
    if (f.origin !== undefined) this.origin = f.origin;
  }
}

/** The instance trapped (a runtime bug or out of memory) and cannot be used again. */
export class TelosWasmTrap extends Error {
  constructor(cause: unknown) {
    super(`The Telos Wasm instance trapped and was discarded: ${String(cause)}`, { cause });
    this.name = "TelosWasmTrap";
  }
}

// --- the module ---------------------------------------------------------------------

/** The protocol version this adapter speaks (`telos_abi_version` of the module). */
export const ABI_VERSION = 5;

const OPERATIONS = [
  "load",
  "load_artifact",
  "check",
  "outline",
  "std",
  "signature",
  "contract",
  "call",
  "start",
  "step",
  "pending",
  "outstanding",
  "complete",
  "complete_together",
  "cancel",
  "abandon",
  "drop_program",
  "drop_execution",
  "graph_begin",
  "graph_answer",
  "graph_link",
  "graph_drop",
  "compile",
  "entrypoints",
  "draw",
  "stats",
] as const;
export type Operation = (typeof OPERATIONS)[number];

/**
 * Operations added within ABI 5: a module built before them still loads, and only
 * these operations fail (`TelosWasm#supports` tells).
 */
const ADDED_OPERATIONS: ReadonlySet<Operation> = new Set([
  "contract",
  "load_artifact",
  "compile",
  "entrypoints",
  "draw",
]);

/**
 * The compile side: the runtime-only module (`scripts/build-wasm.sh runtime`,
 * target/wasm/telos-runtime.wasm) exports none of these. It loads trusted artifacts
 * with `loadArtifact` and runs them with the same operations as the full module.
 */
const COMPILER_OPERATIONS: ReadonlySet<Operation> = new Set([
  "load",
  "check",
  "outline",
  "std",
  "contract",
  "graph_begin",
  "graph_answer",
  "graph_link",
  "graph_drop",
]);

/**
 * The run side: the module that compiles to JavaScript (`scripts/build-wasm.sh compiler`,
 * target/wasm/telos-compiler.wasm) exports none of these. It loads sources, and
 * `Program#compile` writes a program for `compiled` (src/compiled.ts) to run.
 */
const RUN_OPERATIONS: ReadonlySet<Operation> = new Set([
  "load_artifact",
  "call",
  "start",
  "step",
  "pending",
  "outstanding",
  "complete",
  "complete_together",
  "cancel",
  "abandon",
  "drop_execution",
]);

interface Exports {
  readonly memory: WebAssembly.Memory;
  /** `telos_input(len)`: the address of a `len`-byte input buffer. */
  readonly input: (len: number) => number;
  /** `telos_output()`: the address of the last response. */
  readonly output: () => number;
  /**
   * `telos_<op>(len)`: handle the request in the input buffer; the response length.
   * An operation that the module does not export is absent: one added within the
   * protocol, or of the side that it was built without.
   */
  readonly ops: Readonly<Partial<Record<Operation, (len: number) => number>>>;
}

const isOperation = (op: string): op is Operation => OPERATIONS.some((o) => o === op);

/** Check an instance's exports and wrap them: every function returns one i32. */
function exportsOf(instance: WebAssembly.Instance): Exports {
  const fn = (name: string): ((...args: Array<number>) => number) => {
    const f = instance.exports[name];
    if (typeof f !== "function") throw new Error(`Not a telos-wasm module: no export ${name}`);
    return (...args) => Number(f(...args));
  };
  const memory = instance.exports["memory"];
  if (!(memory instanceof WebAssembly.Memory)) {
    throw new Error("Not a telos-wasm module: no exported memory");
  }
  const version = fn("telos_abi_version")();
  if (version !== ABI_VERSION) {
    throw new Error(`telos-wasm speaks protocol ${version}; this adapter speaks ${ABI_VERSION}`);
  }
  const has = (op: Operation): boolean => typeof instance.exports[`telos_${op}`] === "function";
  // `load` and `start` stand for their sides: a module has the whole of at least one.
  const compiles = has("load");
  const runs = has("start") || !compiles;
  const ops: Partial<Record<Operation, (len: number) => number>> = {};
  for (const name of OPERATIONS) {
    const optional =
      ADDED_OPERATIONS.has(name) ||
      (COMPILER_OPERATIONS.has(name) && !compiles) ||
      (RUN_OPERATIONS.has(name) && !runs);
    if (!optional || has(name)) ops[name] = fn(`telos_${name}`);
  }
  return { memory, input: fn("telos_input"), output: fn("telos_output"), ops };
}

/** What `check` reports without loading: the checker's status and diagnostics. */
export interface CheckReport {
  /** "verified", "incomplete" or "rejected". */
  readonly status: string;
  readonly diagnostics: ReadonlyArray<Diagnostic>;
  /** Checked declaration types, by name. */
  readonly types: Readonly<Record<string, string>>;
}

/** One declaration as `outline` reports it. */
export interface OutlineDecl {
  readonly kind: "effect" | "error" | "errorset" | "impl" | "fn" | "machine" | "type";
  /**
   * The declared name. A canonical implementation (spec §5.6) has none: it is named
   * by its effect and arguments as written, `impl Show<List<T>>`.
   */
  readonly name: string;
  /** A generic declaration's type parameters, as written (absent when there are none). */
  readonly typeParams?: ReadonlyArray<string>;
  /** For an `impl`: its form and the effect it implements. */
  readonly form?: "named" | "canonical" | "expression";
  readonly effect?: string;
  /** For a tagged union: the constructors it declares itself (not spread-in ones). */
  readonly ctors?: ReadonlyArray<{ readonly name: string; readonly arity: number }>;
  /** For a named error set (§8.5): its members as written; `spread` marks `..Set`. */
  readonly members?: ReadonlyArray<{ readonly name: string; readonly spread: boolean }>;
  /** For a grouped error set (`error G { A B }`): the errors it declares. */
  readonly errors?: ReadonlyArray<{ readonly name: string; readonly arity: number }>;
  /** Byte offsets into the UTF-8 source. */
  readonly span: { readonly start: number; readonly end: number };
  /** 1-based first and last line, and the UTF-16 column where it starts. */
  readonly line: number;
  readonly col: number;
  readonly endLine: number;
  /** UTF-16 offsets, as a JS string indexes the source. */
  readonly range: { readonly from: number; readonly to: number };
}

export interface Signature {
  readonly name: string;
  readonly params: ReadonlyArray<string>;
  /** Compatibility flag: the entry needs at least one host capability. */
  readonly workflow: boolean;
  readonly requirements: ReadonlyArray<string>;
}

export interface HostRequest {
  readonly effect: string;
  readonly op: string;
  readonly args: ReadonlyArray<Value>;
}

/** Runtime bounds of one execution. */
export interface Limits {
  readonly maxFrames?: number;
  readonly maxScopes?: number;
  /** The most items of a list that `List.filled` or a literal with a spread builds; over it the run ends with `list-limit`. */
  readonly maxListItems?: number;
}

export interface StartOptions {
  readonly capabilities?: ReadonlyArray<string>;
  readonly limits?: Limits;
  /** Trace this run (docs/tracing.md), instead of with the program's `traceWith`. */
  readonly tracer?: Tracer;
}

/**
 * What runs programs: the Wasm module, or a program compiled to JavaScript
 * (src/compiled.ts). Requests and answers are the protocol's
 * (docs/wasm-protocol.md), with values as the engine takes them.
 */
export interface Engine {
  /** Send a request; throws `TelosWasmError` when it is refused. */
  request<A>(op: Operation, request: unknown): A;
  /** A host value as the engine takes it; throws for one Telos has no type for. */
  encode(value: unknown): unknown;
  decode(value: JsonValue): Value;
  /** Drop `id` when `owner` is garbage-collected without being disposed. */
  track(owner: object, op: Operation, key: string, id: number): void;
  untrack(owner: object): void;
  /** True once the engine can't be used any more. */
  readonly trapped: boolean;
}

/**
 * One instance of the module: its own memory, programs and executions. Not
 * shareable across threads; instantiate one per worker.
 */
export class TelosWasm implements Engine {
  readonly #exports: Exports;
  readonly #encoder = new TextEncoder();
  readonly #decoder = new TextDecoder("utf-8", { fatal: true });
  #trapped: TelosWasmTrap | null = null;
  readonly #finalizer = new FinalizationRegistry<[Operation, string, number]>(([op, key, id]) => {
    if (this.#trapped === null) this.#send(op, { [key]: id });
  });

  private constructor(instance: WebAssembly.Instance) {
    this.#exports = exportsOf(instance);
  }

  /** Compile (if bytes) and instantiate the module. */
  static async instantiate(module: BufferSource | WebAssembly.Module): Promise<TelosWasm> {
    const compiled =
      module instanceof WebAssembly.Module ? module : await WebAssembly.compile(module);
    return new TelosWasm(await WebAssembly.instantiate(compiled, {}));
  }

  /** Instantiate synchronously (small modules, or a precompiled one). */
  static instantiateSync(module: BufferSource | WebAssembly.Module): TelosWasm {
    const compiled = module instanceof WebAssembly.Module ? module : new WebAssembly.Module(module);
    return new TelosWasm(new WebAssembly.Instance(compiled, {}));
  }

  /** Send one request; the raw JSON response. Throws `TelosWasmTrap` if the module traps. */
  #send(op: Operation, request: unknown): string {
    if (this.#trapped !== null) throw this.#trapped;
    const text = JSON.stringify(request);
    return this.raw(op, text);
  }

  /**
   * The protocol itself: send `request` (JSON text) to `op` and return the response
   * text. For tests and hosts that keep their own encoding. Throws for an `op` the
   * module does not export.
   */
  raw(op: string, request: string | Uint8Array): string {
    if (!isOperation(op)) throw new Error(`telos-wasm has no operation ${op}`);
    if (this.#trapped !== null) throw this.#trapped;
    const e = this.#exports;
    const handle = e.ops[op];
    if (handle === undefined) {
      throw new TelosError(
        "host",
        op === "draw"
          ? "This telos-wasm module draws no errors; use the one that compiles to JavaScript (mise run build:wasm:compiler)"
          : op === "compile" || op === "entrypoints"
            ? "This telos-wasm module runs programs and doesn't write them as JavaScript; use the one that does (mise run build:wasm:compiler) or `telos compile --js`"
            : RUN_OPERATIONS.has(op) && this.compilerOnly
              ? `This telos-wasm module only compiles: it has no ${op} operation; run what Program#compile gives, or use the full module (mise run build:wasm)`
              : COMPILER_OPERATIONS.has(op) && this.runtimeOnly
                ? `This telos-wasm module is the runtime-only build: it has no ${op} operation (no parser or checker); load a compiled artifact with loadArtifact, or use the full module (mise run build:wasm)`
                : `This telos-wasm module has no ${op} operation: it was built before ${op} was added to protocol ${ABI_VERSION}; rebuild it (mise run wasm:artifact)`,
      );
    }
    const bytes = typeof request === "string" ? this.#encoder.encode(request) : request;
    try {
      // usize is an i32 across the boundary: `>>> 0` reads addresses above 2 GiB.
      const input = e.input(bytes.length) >>> 0;
      new Uint8Array(e.memory.buffer, input, bytes.length).set(bytes);
      const length = handle(bytes.length) >>> 0;
      // Memory may have grown during the call: take a fresh view.
      const output = e.output() >>> 0;
      return this.#decoder.decode(new Uint8Array(e.memory.buffer, output, length));
    } catch (error) {
      if (error instanceof WebAssembly.RuntimeError || error instanceof RangeError) {
        this.#trapped = new TelosWasmTrap(error);
        throw this.#trapped;
      }
      throw error;
    }
  }

  /** @internal Send a request and unwrap `{ok}`, throwing `TelosWasmError` for `{error}`. */
  request<A>(op: Operation, request: unknown): A {
    // The module is trusted to send the documented shapes (docs/wasm-protocol.md).
    const response: Response<A> = JSON.parse(this.#send(op, request));
    if (response.error !== undefined) throw new TelosWasmError(response.error);
    return response.ok;
  }

  /** @internal */
  readonly encode = encodeValue;
  /** @internal */
  readonly decode = decodeValue;

  /** @internal Drop `id` when `owner` is garbage-collected without being disposed. */
  track(owner: object, op: Operation, key: string, id: number): void {
    this.#finalizer.register(owner, [op, key, id], owner);
  }

  /** @internal */
  untrack(owner: object): void {
    this.#finalizer.unregister(owner);
  }

  /**
   * Whether the module has operation `op`. Every operation of protocol
   * `ABI_VERSION` is required except those added within it (`contract`,
   * `load_artifact`): a module built before one still loads, and only that operation
   * throws. The runtime-only module has none of the compile side's (`runtimeOnly`).
   */
  supports(op: string): boolean {
    return isOperation(op) && this.#exports.ops[op] !== undefined;
  }

  /**
   * True for the runtime-only module (target/wasm/telos-runtime.wasm): it runs
   * trusted artifacts (`loadArtifact`) and has no parser or checker, so `load`,
   * `check`, `outline`, `standardLibrary`, module graphs and `contract` throw.
   */
  get runtimeOnly(): boolean {
    return this.#exports.ops.load === undefined;
  }

  /**
   * True for the module that compiles to JavaScript (target/wasm/telos-compiler.wasm): it
   * checks sources and writes them (`Program#compile`), and has no interpreter, so
   * `Program#call`, `open`, `start` and `run` throw, and `loadArtifact`.
   */
  get compilerOnly(): boolean {
    return this.#exports.ops.start === undefined;
  }

  /** True once the instance trapped; every later call throws `TelosWasmTrap`. */
  get trapped(): boolean {
    return this.#trapped !== null;
  }

  /**
   * Parse, check and build `source`. Throws `TelosWasmError` (kind "syntax" for a
   * syntax error or a checker rejection) when a load gate refuses it.
   */
  load(source: string, options: { readonly name?: string } = {}): Program {
    const loaded = this.request<{
      program: number;
      effects: ReadonlyArray<string>;
      functions: ReadonlyArray<string>;
      actors?: Readonly<Record<string, ActorInfo>>;
      diagnostics: ReadonlyArray<Diagnostic>;
    }>("load", { source, ...(options.name === undefined ? {} : { name: options.name }) });
    const program = new Program(this, loaded.program, loaded);
    watcher()?.loaded(program, {
      entry: "main",
      imports: [],
      sources: [{ id: "main", origin: options.name ?? "main.telos", text: source }],
    });
    return program;
  }

  /**
   * Load a trusted checked artifact (`telos compile`, docs/artifacts.md): the bytes
   * are decoded and run as compiled, with no parser or checker. Works in the full
   * and the runtime-only module; the program then runs exactly as one loaded from
   * its source. Throws `TelosWasmError` with code `artifact` (failure "artifact")
   * for bytes that are not an artifact, another format version, damaged or over a
   * decoding limit. An artifact is trusted: its checker verdict is not re-checked,
   * so load only artifacts from your own build.
   */
  loadArtifact(artifact: Uint8Array): Program {
    const response: Response<{
      program: number;
      effects: ReadonlyArray<string>;
      functions: ReadonlyArray<string>;
      actors?: Readonly<Record<string, ActorInfo>>;
      diagnostics: ReadonlyArray<Diagnostic>;
    }> = JSON.parse(this.raw("load_artifact", artifact));
    if (response.error !== undefined) throw new TelosWasmError(response.error);
    return new Program(this, response.ok.program, response.ok);
  }

  /** Check `source` without loading it. Throws only for a malformed request. */
  check(source: string, options: { readonly name?: string } = {}): CheckReport {
    return this.request("check", {
      source,
      ...(options.name === undefined ? {} : { name: options.name }),
    });
  }

  /**
   * Check the program whose entry module is `entry`, as `loadModulesSync` loads it, without
   * loading it. What stops the graph from linking is in the report too.
   */
  checkModulesSync(
    entry: string,
    loader: SyncModuleLoader,
    options: ModuleGraphOptions = {},
  ): CheckReport {
    return driveSync(this.beginModules(entry, options), loader, (graph) => graph.check());
  }

  /**
   * The declarations of `source` as written, parsed but neither checked nor loaded.
   * Throws `TelosWasmError` (kind "syntax") for a syntax error.
   */
  outline(source: string, options: { readonly name?: string } = {}): ReadonlyArray<OutlineDecl> {
    const { decls } = this.request<{ decls: ReadonlyArray<OutlineDecl> }>("outline", {
      source,
      ...(options.name === undefined ? {} : { name: options.name }),
    });
    return decls;
  }

  /**
   * `diagnostic` as `telos check` shows it on a terminal: the source with its places marked.
   * `sources` are the texts that the places are in, by `origin`; one without an origin is in the
   * first. The standard library's need not be given. Only the module that compiles has this
   * (`TelosWasm#supports("draw")`).
   */
  draw(
    diagnostic: Pick<
      Diagnostic,
      "severity" | "code" | "message" | "span" | "origin" | "related" | "help"
    >,
    sources: ReadonlyArray<{ readonly name: string; readonly text: string }>,
    options: DrawOptions = {},
  ): string {
    return this.request<{ text: string }>("draw", { diagnostic, sources, ...options }).text;
  }

  /**
   * The standard library compiled into the module: its version and each module's
   * path, origin and source. `import std/...` loads these in every host without
   * asking the loader; any other `std/` path is `unresolved-module`.
   */
  standardLibrary(): StandardLibrary {
    return this.request<StandardLibrary>("std", {});
  }

  /**
   * Begin loading the module graph of `entry` (spec §11.5): the low-level protocol.
   * Its first request resolves `entry` itself (importer `null`).
   */
  beginModules(entry: string, options: ModuleGraphOptions = {}): ModuleGraph {
    const begun = this.request<{ graph: number; pending: ReadonlyArray<ModuleRequest> }>(
      "graph_begin",
      { entry, ...(options.maxModules === undefined ? {} : { maxModules: options.maxModules }) },
    );
    return new ModuleGraph(this, begun.graph, begun.pending);
  }

  /**
   * Load the program whose entry module is `entry`, asking `loader` to resolve and
   * read each module, synchronously (`memoryModules` for sources in memory). Throws
   * `TelosWasmError` (failure "module") for a module that cannot be resolved,
   * denied, unreadable, or does not parse or link, else as `load`; a loader's throw
   * is rethrown as is. Nothing is fetched or read except by the loader.
   */
  loadModulesSync(
    entry: string,
    loader: SyncModuleLoader,
    options: ModuleGraphOptions = {},
  ): Program {
    return driveSync(this.beginModules(entry, options), loader, (graph) => graph.link());
  }

  /**
   * `loadModulesSync` with a loader that may answer later; its requests run
   * concurrently. `options.signal` cancels the load: the loader's calls see their
   * signal aborted, the graph is freed and the promise rejects with the reason.
   */
  async loadModules(
    entry: string,
    loader: ModuleLoader,
    options: LoadModulesOptions = {},
  ): Promise<Program> {
    options.signal?.throwIfAborted();
    return driveAsync(this.beginModules(entry, options), loader, options);
  }

  /** @internal A program the module loaded under handle `id`. */
  adopt(
    id: number,
    info: {
      effects: ReadonlyArray<string>;
      functions: ReadonlyArray<string>;
      actors?: Readonly<Record<string, ActorInfo>>;
      diagnostics: ReadonlyArray<Diagnostic>;
      modules?: ReadonlyArray<string>;
    },
  ): Program {
    return new Program(this, id, info);
  }

  /** Current linear memory capacity in bytes, including free space in the allocator. */
  get linearMemoryBytes(): number {
    return this.#exports.memory.buffer.byteLength;
  }

  /** Live programs, executions and module graphs in this instance (for leak checks). */
  stats(): {
    readonly programs: number;
    readonly executions: number;
    readonly graphs: number;
  } {
    return this.request("stats", {});
  }
}

// --- programs --------------------------------------------------------------------------

/** A host function table for `run`: `handlers[Effect][Op](...args)`, sync or async. */
export type HostFunctions = Readonly<Record<string, Readonly<Record<string, unknown>>>>;

/** @internal What answers `op` in a host's table. The `toString` that every object has does not. */
export function handlerOf<F>(
  table: Readonly<Record<string, F>> | undefined,
  op: string,
): F | undefined {
  const fn = table?.[op];
  return fn === Reflect.get(Object.prototype, op) ? undefined : fn;
}

export interface Done {
  readonly status: "done";
  readonly value: Value;
}

export interface Cancelled {
  readonly status: "cancelled";
}

/**
 * A one-shot token for a suspended execution: resume or cancel it once. Cancelling
 * runs the run's cleanup; when a release, or an acquire that began, asks the host
 * something, `cancel` answers that request's suspension instead of `Cancelled`: resume
 * it (or cancel it, which gives up on the remaining cleanup: the run is abandoned) to
 * continue.
 */
export interface Suspended {
  readonly status: "suspended";
  readonly request: HostRequest;
  resume(answer: unknown): State | Cancelled;
  cancel(): Cancelled | Suspended;
}

export type State = Done | Suspended;

export interface CompileOptions {
  /** The functions a host may call; the module has what they use. Default: all of the entry module's. */
  readonly entries?: ReadonlyArray<string>;
  /** Count steps, so that `Execution#step` can be given a budget. */
  readonly metered?: boolean;
}

/** A program in a module for each entry, as `Program#entrypoints` gives it. */
export interface Entrypoints {
  /** What more than one of them uses. Save it as `shared.js` beside the others, which import it by that name. */
  readonly shared: string;
  /** The rest of each entry, by its name. Importing it adds the entry to the program of `shared`. */
  readonly modules: Readonly<Record<string, string>>;
}

/** One kind of actor that a host runs. */
export interface ActorInfo {
  /** Whether parameters name one, which every message then starts with. */
  readonly keyed: boolean;
  /** The messages whose sender waits for an answer. */
  readonly asks: ReadonlyArray<string>;
  /** Of those, the ones whose answer tells that it was abandoned. */
  readonly says: ReadonlyArray<string>;
}

/** A loaded program. Dispose it (or let it be collected) to free its memory. */
export class Program {
  readonly #telos: Engine;
  #id: number | null;
  /** Effects the program declares (the capabilities a host may grant). */
  readonly effects: ReadonlyArray<string>;
  /** Top-level functions. */
  readonly functions: ReadonlyArray<string>;
  /** The actors that nothing in the program gives, so that a host runs them (docs/actors.md). */
  readonly actors: Readonly<Record<string, ActorInfo>>;
  /** Warnings and notes from the checker; errors would have refused the load. */
  readonly diagnostics: ReadonlyArray<Diagnostic>;
  /**
   * For a program loaded as a module graph: its modules' ids, dependencies first,
   * the entry last. Empty for a program of one source.
   */
  readonly modules: ReadonlyArray<string>;
  #tracer: Tracer | undefined;

  /** @internal */
  constructor(
    telos: Engine,
    id: number,
    info: {
      effects: ReadonlyArray<string>;
      functions: ReadonlyArray<string>;
      actors?: Readonly<Record<string, ActorInfo>>;
      diagnostics: ReadonlyArray<Diagnostic>;
      modules?: ReadonlyArray<string>;
    },
  ) {
    this.#telos = telos;
    this.#id = id;
    this.effects = Object.freeze([...info.effects]);
    this.functions = Object.freeze([...info.functions]);
    this.actors = Object.freeze({ ...info.actors });
    this.diagnostics = Object.freeze([...info.diagnostics]);
    this.modules = Object.freeze([...(info.modules ?? [])]);
    telos.track(this, "drop_program", "program", id);
  }

  get #handle(): number {
    if (this.#id === null) throw new TelosError("host", "This program was disposed");
    return this.#id;
  }

  /**
   * Trace every run of this program from now on (docs/tracing.md): each operation and
   * each forked task, whoever handles it, with nothing added to the program. Without a
   * tracer the runtime keeps no trace. Returns the program.
   */
  traceWith(tracer: Tracer | undefined): this {
    this.#tracer = tracer;
    return this;
  }

  /** Describe an entry's contract from its checked signature. */
  signature(name: string): Signature {
    const s = this.#telos.request<{ params: Array<string>; requirements: Array<string> }>(
      "signature",
      { program: this.#handle, entry: name },
    );
    return Object.freeze({
      name,
      params: Object.freeze(s.params),
      workflow: s.requirements.length > 0,
      requirements: Object.freeze(s.requirements),
    });
  }

  /**
   * The program's host contract (docs/host-contract.md): every function of the entry
   * module, or the named `entries`, with the effects, types and errors they reach.
   * The module is trusted, so the document is not validated here (the Effect API's
   * `contract` decodes it). Throws `TelosWasmError` (kind "host") for a name that is
   * not a function of the entry module, and `TelosError` (kind "host") when the module
   * predates the operation (`TelosWasm#supports("contract")` is false).
   */
  contract(entries?: ReadonlyArray<string>): HostContract {
    const request =
      entries === undefined ? { program: this.#handle } : { program: this.#handle, entries };
    return this.#telos.request<{ contract: HostContract }>("contract", request).contract;
  }

  /**
   * The program as a JavaScript module, as `telos compile --js` writes it
   * (docs/compiled-js.md); import it and give it to `compiled` (telos-js/compiled) to run it.
   * Only the module that compiles has this (`TelosWasm#supports("compile")`).
   */
  compile(options: CompileOptions = {}): string {
    return this.#telos.request<{ module: string }>("compile", {
      program: this.#handle,
      ...options,
    }).module;
  }

  /**
   * The program in a module for each of `entries` and one that they share, so that a page which starts one of them
   * doesn't load what only the others use (docs/compiled-js.md#a-module-for-each-entry).
   */
  entrypoints(
    entries: ReadonlyArray<string>,
    options: Pick<CompileOptions, "metered"> = {},
  ): Entrypoints {
    return this.#telos.request<Entrypoints>("entrypoints", {
      program: this.#handle,
      entries,
      ...options,
    });
  }

  /** Call an entry with no host requirements; its answer. */
  call(name: string, ...args: Array<unknown>): Value {
    // An entry that needs the host is refused below, in the runtime's words.
    const told = this.#tracer !== undefined || watcher() !== undefined;
    if (told && this.signature(name).requirements.length === 0) {
      const execution = this.open(name, args);
      const step = execution.run();
      if (step.status === "done") return step.value;
      execution.dispose();
      throw new TelosError("host", `${name} did not run to its end`);
    }
    const { value } = this.#telos.request<{ value: JsonValue }>("call", {
      program: this.#handle,
      entry: name,
      args: args.map(this.#telos.encode),
    });
    return this.#telos.decode(value);
  }

  /**
   * Validate the entry, arguments and capabilities, then create (but do not step)
   * an execution of `name(...args)`.
   */
  open(name: string, args: ReadonlyArray<unknown>, options: StartOptions = {}): Execution {
    const own = options.tracer ?? this.#tracer;
    const { capabilities = [], limits } = options;
    const watched = watcher()?.open(
      {
        program: this,
        entry: name,
        args,
        capabilities,
        ...(limits === undefined ? {} : { limits }),
      },
      own,
    );
    const tracer = watched?.tracer ?? own;
    const { execution } = this.#telos.request<{ execution: number }>("start", {
      program: this.#handle,
      entry: name,
      args: args.map(this.#telos.encode),
      capabilities: [...capabilities],
      ...(limits === undefined ? {} : { limits }),
      ...(tracer === undefined
        ? {}
        : { trace: { values: tracer.values ?? false, skip: tracer.skip ?? [] } }),
    });
    return new Execution(
      this.#telos,
      execution,
      tracer === undefined ? undefined : new RunTrace(tracer, name, this.#telos.decode),
      watched,
    );
  }

  /** Execute `name(...args)` until it finishes or the host must answer an operation. */
  start(
    name: string,
    args: ReadonlyArray<unknown> = [],
    options: StartOptions = {},
  ): State | Cancelled {
    const execution = this.open(name, args, options);
    return execution.toState(execution.run());
  }

  /**
   * Answer each host request with `handlers[Effect][Op](...args)` (sync or async);
   * the effects in the table are the capabilities granted. Once the run forks
   * tasks (§9), several requests may be outstanding: each is answered as soon as
   * it is issued, concurrently, and answers that arrive together are delivered in
   * one scheduler check (`completeTogether`). A request the runtime withdraws (its
   * task was cancelled, or another alternative of its `Wait` won) is not answered;
   * its handler's late result is dropped. A throw or rejection from a handler
   * cancels the run and is rethrown unchanged once its cleanup ran, the requests
   * its releases make answered by the same handlers. An acquire that began is
   * finished first, so that it can be released (§9.7). If the handler of a release
   * throws too, the rest of the cleanup is abandoned (§10.4) and the first error is
   * rethrown.
   */
  async run(
    name: string,
    args: ReadonlyArray<unknown> = [],
    handlers: HostFunctions = {},
  ): Promise<Value> {
    const execution = this.open(name, args, { capabilities: Object.keys(handlers) });
    return execution.serve(({ effect, op, args: opArgs }) => {
      const table = handlers[effect];
      const fn = handlerOf(table, op);
      if (typeof fn !== "function") {
        throw new TelosError(
          "host",
          `Host provides ${effect} but has no function for ${effect}.${op}`,
        );
      }
      return Reflect.apply(fn, table, opArgs);
    });
  }

  /** Free the program in the module. Executions already started keep running. */
  dispose(): void {
    if (this.#id === null) return;
    this.#telos.untrack(this);
    const id = this.#id;
    this.#id = null;
    if (!this.#telos.trapped) this.#telos.request("drop_program", { program: id });
  }

  [Symbol.dispose](): void {
    this.dispose();
  }
}

// --- executions ------------------------------------------------------------------------

/**
 * One request a task waits on: its one-shot token, the task's path (`"0"` is the
 * entry's task, `"0.1"` the second child it forked; deterministic, §9.3) and the
 * request.
 */
export interface Outstanding {
  readonly token: string;
  readonly task: string;
  readonly request: HostRequest;
  /** In a traced run: the id of the operation's span. */
  readonly span?: number;
}

/**
 * What one `step` reached. `cancelled`: a cancellation's cleanup completed and the
 * run is over (`suspended` during cleanup is a request an acquire or a release makes).
 * `suspended` names one outstanding request; once the run forked tasks there may
 * be more (`Execution#outstanding`). `withdrawn`: requests the runtime withdrew
 * during the step (their task was cancelled, or another alternative of their
 * `Wait` won); stop serving them, their tokens are spent.
 */
export type Step = (
  | { readonly status: "done"; readonly value: Value }
  | { readonly status: "cancelled" }
  | { readonly status: "paused" }
  | ({ readonly status: "suspended" } & Outstanding)
) & { readonly withdrawn?: ReadonlyArray<Outstanding> };

/** How `beginCancel` started: unwinding, or deferred at an acquire's or a release's request (§10). */
export type CancelStart = "unwinding" | "deferred";

interface JsonOutstanding {
  readonly token: string;
  readonly task: string;
  readonly request: {
    readonly effect: string;
    readonly op: string;
    readonly args: ReadonlyArray<JsonValue>;
  };
  readonly span?: number;
}

/** What a traced run tells in the response to any call that runs or answers it. */
interface JsonTold {
  readonly events?: ReadonlyArray<JsonTraceEvent>;
}

interface JsonSuspended extends JsonOutstanding {
  readonly status: "suspended";
}

type JsonStep = (
  | { readonly status: "done"; readonly value: JsonValue }
  | { readonly status: "cancelled" }
  | { readonly status: "paused" }
  | JsonSuspended
) & { readonly withdrawn?: ReadonlyArray<JsonOutstanding> } & JsonTold;

type Suspension = Extract<Step, { status: "suspended" }>;

/** How an engine's values become the host's. */
export type Decode = Engine["decode"];

function decodeOutstanding(
  decode: Decode,
  { token, task, request: r, span }: JsonOutstanding,
): Outstanding {
  const request = Object.freeze({
    effect: r.effect,
    op: r.op,
    args: Object.freeze(r.args.map((v) => decode(v))),
  });
  return Object.freeze({ token, task, request, ...(span === undefined ? {} : { span }) });
}

const decodeWithdrawn = (
  decode: Decode,
  w: ReadonlyArray<JsonOutstanding> | undefined,
): ReadonlyArray<Outstanding> => Object.freeze((w ?? []).map((o) => decodeOutstanding(decode, o)));

/** How the run's own span ends when it returned `value`. */
function endOf(value: Value): TracedEnd {
  if (!(value instanceof Variant) || value.family !== RESULT_FAMILY || value.tag !== "Err") {
    return { outcome: "ok" };
  }
  const [error] = value.fields;
  const named = error instanceof Variant && error.family === ERROR_FAMILY;
  return { outcome: "error", ...(named ? { error: error.tag } : {}) };
}

function decodeSuspended(decode: Decode, s: JsonOutstanding): Suspension {
  return Object.freeze({ status: "suspended", ...decodeOutstanding(decode, s) });
}

function decodeStep(decode: Decode, s: JsonStep): Step {
  const withdrawn =
    s.withdrawn === undefined ? {} : { withdrawn: decodeWithdrawn(decode, s.withdrawn) };
  switch (s.status) {
    case "done":
      return Object.freeze({ status: "done", value: decode(s.value), ...withdrawn });
    case "paused":
      return Object.freeze({ status: "paused", ...withdrawn });
    case "cancelled":
      return Object.freeze({ status: "cancelled", ...withdrawn });
    case "suspended":
      return Object.freeze({ ...decodeSuspended(decode, s), ...withdrawn });
  }
}

/** `step` with the `earlier` withdrawals listed before its own. */
export function withWithdrawn(
  earlier: ReadonlyArray<Outstanding>,
  step: Exclude<Step, { status: "paused" }>,
): Exclude<Step, { status: "paused" }> {
  if (earlier.length === 0) return step;
  const withdrawn = Object.freeze([...earlier, ...(step.withdrawn ?? [])]);
  return Object.freeze({ ...step, withdrawn });
}

/** Answers several requests: `{ token, answer }` per request. */
export interface TogetherAnswer {
  readonly token: string;
  readonly answer: unknown;
}

type Settled =
  | { readonly token: string; readonly ok: true; readonly value: unknown }
  | { readonly token: string; readonly ok: false; readonly error: unknown };

/** The requests whose answers are being made, which can outlive a cancellation of the run. */
class Answering {
  readonly asked = new Map<string, AbortController>();
  readonly settled: Array<Settled> = [];
  /** Requests that won't have an answer. */
  readonly failed: Array<string> = [];
  /** Set while the driver waits. */
  wake: (() => void) | null = null;
  /** Why the run is being cancelled. */
  stopped: { readonly error: unknown } | null = null;

  /** Forget the requests that `gone` holds for. */
  drop(gone: (token: string) => boolean): void {
    for (const [token, controller] of this.asked) {
      if (!gone(token)) continue;
      this.asked.delete(token);
      if (this.stopped !== null) controller.abort(this.stopped.error);
    }
  }
}

/**
 * One execution of an entry, stepped by the host: the protocol's `step`,
 * `complete` and `cancel` with string tokens. A token is one-shot; the runtime
 * checks an answer against the operation's declared answer type before resuming,
 * and a refused answer leaves the execution suspended on the same token.
 */
export class Execution {
  readonly #telos: Engine;
  #id: number | null;
  #finished = false;
  /** A `State` cancel is under way: a cleanup request's cancel abandons. */
  #cancelling = false;
  readonly #trace: RunTrace | undefined;
  readonly #watched: WatchedRun | undefined;

  /** @internal */
  constructor(telos: Engine, id: number, trace?: RunTrace, watched?: WatchedRun) {
    this.#telos = telos;
    this.#id = id;
    this.#trace = trace;
    this.#watched = watched;
    telos.track(this, "drop_execution", "execution", id);
  }

  get #handle(): number {
    if (this.#id === null) throw new TelosError("host", "This execution was disposed");
    return this.#id;
  }

  /** Send a request about this execution, and tell its tracer what the response says happened. */
  #request<A>(op: "step" | "complete" | "complete_together" | "cancel", request: object): A {
    const response = this.#telos.request<A & JsonTold>(op, request);
    this.#trace?.tell(response.events);
    return response;
  }

  /** For a watcher: tells it of `answers`, once they are taken. What they answer is gone by then. */
  #telling(answers: ReadonlyArray<TogetherAnswer>): (() => void) | undefined {
    const watched = this.#watched;
    if (watched === undefined) return undefined;
    const ops = new Map(
      this.outstanding().map(({ token, request: r }) => [token, `${r.effect}.${r.op}`]),
    );
    return () => watched.answered(answers.map((a) => ({ ...a, op: ops.get(a.token) ?? "" })));
  }

  /**
   * Run at most `budget` steps (default: unbounded). A finished execution frees itself.
   * A traced one is `paused` whenever a span starts or ends: step again.
   */
  step(budget?: bigint | number): Step {
    const request =
      budget === undefined
        ? { execution: this.#handle }
        : { execution: this.#handle, budget: String(budget) };
    let step: Step;
    try {
      step = decodeStep(this.#telos.decode, this.#request<JsonStep>("step", request));
    } catch (error) {
      // A run that failed is over: free it.
      if (error instanceof TelosWasmError && error.code !== "unknown-handle") {
        this.#watched?.failed(error);
        this.#trace?.tell(error.events);
        this.#finish({ outcome: "defect", error: error.code });
      }
      throw error;
    }
    if (step.status === "done") {
      this.#watched?.returned(step.value);
      this.#finish(endOf(step.value));
    }
    if (step.status === "cancelled") this.#finish({ outcome: "cancelled" });
    return step;
  }

  /**
   * Step until done, cancelled or suspended. Withdrawals of the steps it took are
   * all on the result.
   */
  run(): Exclude<Step, { status: "paused" }> {
    let withdrawn: ReadonlyArray<Outstanding> = [];
    for (;;) {
      const s = this.step();
      if (s.status !== "paused") return withWithdrawn(withdrawn, s);
      if (s.withdrawn !== undefined) withdrawn = [...withdrawn, ...s.withdrawn];
    }
  }

  /** The first request the execution waits on, if any. */
  pending(): Suspension | null {
    if (this.#id === null) return null;
    const { suspension } = this.#telos.request<{ suspension: JsonSuspended | null }>("pending", {
      execution: this.#id,
    });
    return suspension === null ? null : decodeSuspended(this.#telos.decode, suspension);
  }

  /**
   * Every request the execution waits on, in issue order. At most one until the
   * run forks tasks (§9); then each waiting task has its own, and the host may
   * answer them in any order (provisional host protocol, §9.3).
   */
  outstanding(): ReadonlyArray<Outstanding> {
    if (this.#id === null) return [];
    const { requests } = this.#telos.request<{ requests: ReadonlyArray<JsonOutstanding> }>(
      "outstanding",
      { execution: this.#id },
    );
    return Object.freeze(requests.map((r) => decodeOutstanding(this.#telos.decode, r)));
  }

  /**
   * Answer the request `token` was issued for; then `step` again. Returns the
   * requests this answer withdrew: answering one alternative of a `Wait` withdraws
   * the others (§9.5), whose tokens are then refused.
   */
  complete(token: string, answer: unknown): ReadonlyArray<Outstanding> {
    const tell = this.#telling([{ token, answer }]);
    const { withdrawn } = this.#request<{ withdrawn?: ReadonlyArray<JsonOutstanding> }>(
      "complete",
      { execution: this.#handle, token, answer: this.#telos.encode(answer) },
    );
    tell?.();
    return decodeWithdrawn(this.#telos.decode, withdrawn);
  }

  /**
   * Answer several requests in one scheduler check (§9.5.2 rule 2, provisional):
   * alternatives that became ready at the same time, such as a timer and a message
   * observed together. Among answers to alternatives of one `Wait`, the first in
   * the choice's depth-first list order wins and the others are withdrawn; answers
   * to different requests are all delivered. Every answer is checked first, so a
   * refused batch changes nothing. Returns the delivered tokens and the withdrawn
   * requests.
   */
  completeTogether(answers: ReadonlyArray<TogetherAnswer>): {
    readonly delivered: ReadonlyArray<string>;
    readonly withdrawn: ReadonlyArray<Outstanding>;
  } {
    const tell = this.#telling(answers);
    const { delivered, withdrawn } = this.#request<{
      delivered: ReadonlyArray<string>;
      withdrawn?: ReadonlyArray<JsonOutstanding>;
    }>("complete_together", {
      execution: this.#handle,
      answers: answers.map(({ token, answer }) => ({ token, answer: this.#telos.encode(answer) })),
    });
    tell?.();
    return Object.freeze({
      delivered: Object.freeze([...delivered]),
      withdrawn: decodeWithdrawn(this.#telos.decode, withdrawn),
    });
  }

  /**
   * Run to the end, answering every outstanding request with `answer` (sync or
   * async) as soon as it is issued: concurrently once the run forked tasks.
   * Answers that arrive while the driver waits are delivered together
   * (`completeTogether`); a withdrawn request's late answer is dropped. A
   * rejection from `answer` rejects the returned promise, leaving the execution
   * suspended (cancel it, or `dispose`). `from`: a step already taken (the
   * suspension a `cancel` returned, say).
   */
  drive(
    answer: (request: HostRequest) => unknown,
    from?: Exclude<Step, { status: "paused" }>,
  ): Promise<Exclude<Step, { status: "paused" | "suspended" }>> {
    return this.#answer(answer, new Answering(), from);
  }

  /**
   * @internal `drive` to the run's value, and free the execution. When `answer`
   * rejects or `signal` aborts, the run is cancelled, and that is thrown once the
   * cleanup ran. Calls of `answer` go on while the run needs them: an acquire that
   * began is finished, then released (§9.7). The signal of a call aborts when the
   * cancelled run doesn't need it.
   */
  async serve(
    answer: (request: HostRequest, signal: AbortSignal) => unknown,
    signal?: AbortSignal,
  ): Promise<Value> {
    const answering = new Answering();
    const onAbort = (): void => answering.wake?.();
    signal?.addEventListener("abort", onAbort, { once: true });
    let thrown: { readonly error: unknown } | null = null;
    try {
      for (;;) {
        try {
          const stop = thrown === null ? signal : undefined;
          const step = await this.#answer(answer, answering, undefined, stop);
          if (thrown !== null) throw thrown.error;
          if (step.status === "done") return step.value;
          throw new TelosError("host", "The run was cancelled");
        } catch (error) {
          const again = thrown !== null;
          thrown ??= { error };
          answering.stopped = thrown;
          if (!this.cancelAfter(answering.failed, again)) throw thrown.error;
        }
      }
    } finally {
      signal?.removeEventListener("abort", onAbort);
      this.dispose();
      answering.drop(() => true);
    }
  }

  /**
   * @internal Something went wrong while the run's requests were answered: cancel it.
   * `failed`: the requests that won't have an answer. `again`: it was being cancelled
   * already. False: nothing is left to do, or a release can't go on.
   */
  cancelAfter(failed: Array<string>, again: boolean): boolean {
    const pending = this.pending();
    if (pending === null) return false;
    const open = new Set(this.outstanding().map((o) => o.token));
    const ended = failed.splice(0).filter((token) => open.has(token));
    if (ended.length === 0) {
      if (again) return false;
      this.beginCancel(pending.token);
      return true;
    }
    const starts = ended.map((token) => this.beginCancel(token, { failed: true }));
    return !(again && starts.includes("deferred"));
  }

  /**
   * @internal Deliver answers that arrived together. If one doesn't fit its operation,
   * that is thrown, its request goes to `failed`, and the others are delivered.
   */
  deliver(answers: ReadonlyArray<TogetherAnswer>, failed: Array<string>): void {
    try {
      const [only] = answers;
      if (answers.length === 1 && only !== undefined) this.complete(only.token, only.answer);
      else if (answers.length > 1) this.completeTogether(answers);
    } catch (error) {
      // A refused batch changes nothing.
      for (const a of answers) {
        try {
          this.complete(a.token, a.answer);
        } catch {
          failed.push(a.token);
        }
      }
      throw error;
    }
  }

  async #answer(
    answer: (request: HostRequest, signal: AbortSignal) => unknown,
    answering: Answering,
    from?: Exclude<Step, { status: "paused" }>,
    stop?: AbortSignal,
  ): Promise<Exclude<Step, { status: "paused" | "suspended" }>> {
    const { asked, settled, failed } = answering;
    let step = from ?? this.run();
    for (;;) {
      if (step.status !== "suspended") return step;
      const requests = this.outstanding();
      const open = new Set(requests.map((r) => r.token));
      answering.drop((token) => !open.has(token));
      for (const { token, request, span } of requests) {
        if (asked.has(token)) continue;
        const controller = new AbortController();
        asked.set(token, controller);
        const done = (s: Settled): void => {
          settled.push(s);
          answering.wake?.();
        };
        Promise.resolve()
          .then(() => this.within(span, () => answer(request, controller.signal)))
          .then(
            (value) => done({ token, ok: true, value }),
            (error: unknown) => done({ token, ok: false, error }),
          );
      }
      if (settled.length === 0 && stop?.aborted !== true) {
        await new Promise<void>((resolve) => {
          answering.wake = resolve;
        });
        answering.wake = null;
      }
      if (stop?.aborted === true) throw stop.reason;
      // Everything that settled while waiting is delivered together; a request
      // withdrawn meanwhile is skipped.
      const batch = settled.splice(0).filter((s) => asked.has(s.token));
      const answers = batch.flatMap((s) => (s.ok ? [{ token: s.token, answer: s.value }] : []));
      const errors = batch.flatMap((s) => (s.ok ? [] : [s]));
      const [first] = errors;
      if (first !== undefined) {
        // The answers wait: the run may need them after its cancellation.
        settled.push(...batch.filter((s) => s.ok));
        for (const { token } of errors) {
          asked.delete(token);
          failed.push(token);
        }
        throw first.error;
      }
      for (const a of answers) asked.delete(a.token);
      this.deliver(answers, failed);
      step = this.run();
    }
  }

  /**
   * Start cancelling at the suspension `token` without stepping: then `step` (with
   * a budget, if you like) until `cancelled`, answering the requests that still
   * arrive. `deferred`: an acquire or a release needs the answer, or an actor that may
   * still serve one, so the request stays pending: an acquire that began finishes and
   * is then released (§9.7). The other tasks unwind meanwhile. `failed`: this request
   * can't be answered, so an acquire that made it ends there.
   */
  beginCancel(token: string, options: { readonly failed?: boolean } = {}): CancelStart {
    const { cancel } = this.#request<{ cancel: CancelStart }>("cancel", {
      execution: this.#handle,
      token,
      ...(options.failed === true ? { failed: true } : {}),
    });
    this.#watched?.cancelled(token, options.failed === true);
    return cancel;
  }

  /**
   * Cancel at the suspension `token` and run the cleanup (every open scope releases
   * once, innermost first): `cancelled`, or the request an acquire that began or a
   * release waits on.
   */
  cancel(token: string): Exclude<Step, { status: "paused" | "done" }> {
    this.beginCancel(token);
    const step = this.run();
    if (step.status === "done") {
      throw new TelosError("host", "A cancelled execution answered instead of unwinding");
    }
    return step;
  }

  /**
   * Abandon the run without cleanup, as when the worker running it is lost (§10.4):
   * open scopes do not release. Frees the execution; true if it had not ended.
   */
  abandon(): boolean {
    if (this.#id === null) return false;
    const { abandoned } = this.#telos.request<{ abandoned: boolean }>("abandon", {
      execution: this.#id,
    });
    this.#finish({ outcome: "abandoned" });
    return abandoned;
  }

  /** @internal The one-shot `State` over this execution. */
  toState(step: Exclude<Step, { status: "paused" }>): State | Cancelled {
    if (step.status === "done") return Object.freeze({ status: "done", value: step.value });
    if (step.status === "cancelled") return Object.freeze({ status: "cancelled" });
    const { token, request } = step;
    // The runtime enforces one-shot tokens too; this check words a reuse after the
    // execution was freed (it finished) as the runtime does.
    let consumed: "resumed" | "cancelled" | null = null;
    const take = (): void => {
      if (consumed !== null) {
        throw new TelosError(
          "host",
          `This suspension token was already ${consumed}; a token is one-shot`,
        );
      }
    };
    return Object.freeze({
      status: "suspended",
      request,
      resume: (answer: unknown): State | Cancelled => {
        take();
        this.complete(token, answer);
        consumed = "resumed";
        return this.toState(this.run());
      },
      cancel: (): Cancelled | Suspended => {
        take();
        if (this.#cancelling) {
          // Cancelling a cleanup request gives up on the rest of the cleanup.
          consumed = "cancelled";
          this.abandon();
          return Object.freeze({ status: "cancelled" });
        }
        this.#cancelling = true;
        const step = this.cancel(token);
        consumed = "cancelled";
        const state = this.toState(step);
        if (state.status === "done") throw new TelosError("host", "Unreachable: done after cancel");
        return state;
      },
    });
  }

  /** The handler of a request, run as part of the request's span. */
  within<A>(span: number | undefined, handler: () => A): A {
    return this.#trace === undefined ? handler() : this.#trace.within(span, handler);
  }

  #finish(end: TracedEnd): void {
    this.#finished = true;
    this.#trace?.finish(end);
    this.dispose();
  }

  /**
   * Free the execution. A suspended one is cancelled first and its cleanup run, so
   * each open scope releases once; if a release needs the host (there is nobody to
   * answer it here), the rest is abandoned (§10.4): use
   * `cancel` and answer the requests to finish cleanup instead. A finished execution
   * is only freed. True when cleanup was cut short.
   */
  dispose(): boolean {
    if (this.#id === null) return false;
    const id = this.#id;
    if (!this.#finished && !this.#telos.trapped) {
      const pending = this.pending();
      if (pending !== null) {
        try {
          this.beginCancel(pending.token, { failed: true });
          let step = this.step();
          while (step.status === "paused") step = this.step();
        } catch {
          // A defect in cleanup ended the run (and freed it): nothing left to unwind.
        }
      }
    }
    if (this.#id === null) return false;
    this.#telos.untrack(this);
    this.#id = null;
    // Nothing is open any more unless the cleanup was cut short.
    this.#trace?.finish({ outcome: "abandoned" });
    if (this.#telos.trapped) return false;
    const { abandoned } = this.#telos.request<{ abandoned: boolean }>("drop_execution", {
      execution: id,
    });
    return abandoned;
  }

  [Symbol.dispose](): void {
    this.dispose();
  }
}

export { Tuple, UNIT, Variant, type Value };
