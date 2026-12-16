// The portable fixture format, version 1. A case is a JSON file next to the
// Telos source it exercises. These schemas are the single definition of the
// format: `case.schema.json` (for non-TypeScript runners such as the Rust
// rewrite) is generated from `Case` by `node conformance/run.ts --schema`.
//
// The README in conformance/ explains every field and which ones are
// normative.

import * as Schema from "effect/Schema";

export const FORMAT = "telos-conformance/1";

// --- values ------------------------------------------------------------------------

/** An exact integer as decimal text, so no runner goes through a float. */
export const IntText = Schema.String.check(Schema.isPattern(/^-?(0|[1-9][0-9]*)$/));

/**
 * A finite IEEE 754 binary64 value as decimal text (`1.5`, `-0.0`, `3`,
 * `1e-7`, `2.5E+300`). The text denotes the nearest binary64 value (ties to
 * even, as `Number(text)` and Rust's `str::parse::<f64>` read it), which must
 * be finite. Two float texts are equal when they denote the same value, `-0.0`
 * and `0.0` being different values (see `floatEquals`). Provisional:
 * P9 (Float is a finite binary64).
 */
export const FloatText = Schema.String.check(
  Schema.isPattern(/^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?$/),
  Schema.makeFilter((text: string) => Number.isFinite(Number(text)), {
    expected: "a finite binary64 value",
  }),
);

/** Whether two float texts denote the same binary64 value (`-0` differs from `0`). */
export const floatEquals = (a: string, b: string): boolean => Object.is(Number(a), Number(b));

/**
 * A Telos value. Externally tagged, one key per object (serde's default enum
 * encoding), except `"unit"`.
 */
export type Value =
  | { readonly int: string }
  | { readonly float: string }
  | { readonly bool: boolean }
  | { readonly string: string }
  | "unit"
  | { readonly tuple: ReadonlyArray<Value> }
  | { readonly list: ReadonlyArray<Value> }
  | { readonly range: { readonly first: string; readonly last: string } }
  | { readonly ok: Value }
  | { readonly err: Value }
  | { readonly error: { readonly name: string; readonly fields: ReadonlyArray<Value> } }
  | {
      readonly variant: {
        readonly family: string;
        readonly tag: string;
        readonly fields: ReadonlyArray<Value>;
      };
    }
  | { readonly opaque: string };

const ValueRef = Schema.suspend((): Schema.Codec<Value> => Value);

export const Value: Schema.Codec<Value> = Schema.Union([
  Schema.Struct({ int: IntText }),
  Schema.Struct({ float: FloatText }),
  Schema.Struct({ bool: Schema.Boolean }),
  Schema.Struct({ string: Schema.String }),
  Schema.Literal("unit"),
  Schema.Struct({ tuple: Schema.Array(ValueRef) }),
  Schema.Struct({ list: Schema.Array(ValueRef) }),
  Schema.Struct({ range: Schema.Struct({ first: IntText, last: IntText }) }),
  Schema.Struct({ ok: ValueRef }),
  Schema.Struct({ err: ValueRef }),
  Schema.Struct({ error: Schema.Struct({ name: Schema.String, fields: Schema.Array(ValueRef) }) }),
  Schema.Struct({
    variant: Schema.Struct({
      family: Schema.String,
      tag: Schema.String,
      fields: Schema.Array(ValueRef),
    }),
  }),
  Schema.Struct({ opaque: Schema.String }),
]).annotate({ identifier: "Value" });

// --- outcomes ----------------------------------------------------------------------

/** 1-based line and column; the column counts Unicode scalar values. */
export const Loc = Schema.Struct({ line: Schema.Int, col: Schema.Int }).annotate({
  identifier: "Loc",
});
export interface Loc extends Schema.Schema.Type<typeof Loc> {}

export const FailureKind = Schema.Literals(["syntax", "runtime", "host"]);
export type FailureKind = typeof FailureKind.Type;

export const Failure = Schema.Struct({
  kind: FailureKind,
  loc: Schema.NullOr(Loc),
  /** Informative: the reference wording, without the location suffix. */
  message: Schema.optionalKey(Schema.String),
}).annotate({ identifier: "Failure" });
export interface Failure extends Schema.Schema.Type<typeof Failure> {}

export const Request = Schema.Struct({
  effect: Schema.String,
  op: Schema.String,
  args: Schema.Array(Value),
}).annotate({ identifier: "Request" });
export interface Request extends Schema.Schema.Type<typeof Request> {}

export const Outcome = Schema.Union([
  Schema.Struct({
    value: Value,
    /** Informative: the reference rendering (`formatValue`). */
    display: Schema.optionalKey(Schema.String),
  }),
  Schema.Struct({ failure: Failure }),
  Schema.Struct({ cancelled: Schema.Literal(true) }),
  /** The script ended while the execution still waits on this request. */
  Schema.Struct({ pending: Request }),
]).annotate({ identifier: "Outcome" });
export type Outcome = typeof Outcome.Type;

export const LoadOutcome = Schema.Union([
  Schema.Literal("ok"),
  Schema.Struct({ failure: Failure }),
]).annotate({ identifier: "LoadOutcome" });
export type LoadOutcome = typeof LoadOutcome.Type;

// --- host scripts ------------------------------------------------------------------

/** Expect `request`, then answer it through the current token. */
export const Resume = Schema.Struct({ request: Request, resume: Value });
/** Expect `request`, then cancel the current token. */
export const Cancel = Schema.Struct({ request: Request, cancel: Schema.Literal(true) });
/** Use the token consumed by the previous step again; it must fail. */
export const Reuse = Schema.Struct({
  reuse: Schema.Literals(["resume", "cancel"]),
  answer: Schema.optionalKey(Value),
  expect: Failure,
});
export const Exchange = Schema.Union([Resume, Cancel, Reuse]).annotate({ identifier: "Exchange" });
export type Exchange = typeof Exchange.Type;

// --- cases -------------------------------------------------------------------------

export const Tier = Schema.Literals(["normative", "legacy"]);
export type Tier = typeof Tier.Type;

/** Classification shared by cases and runs; a run inherits its case's. */
const classification = {
  tier: Schema.optionalKey(Tier),
  /** Spec sections or acceptance rows (`§6.5`, `12.27`) backing the outcome. */
  spec: Schema.optionalKey(Schema.Array(Schema.String)),
  /** Why a legacy expectation is not (or not yet) required by the spec. */
  quirk: Schema.optionalKey(Schema.String),
  note: Schema.optionalKey(Schema.String),
};

export const Run = Schema.Struct({
  name: Schema.String,
  /** `call`: synchronous eager call. `start`: an execution driven by `script`. */
  mode: Schema.Literals(["call", "start"]),
  entry: Schema.String,
  args: Schema.Array(Value),
  /** `start` only: effects the host grants. */
  capabilities: Schema.optionalKey(Schema.Array(Schema.String)),
  /** `start` only: the host's side of the conversation, in order. */
  script: Schema.optionalKey(Schema.Array(Exchange)),
  expect: Outcome,
  ...classification,
}).annotate({ identifier: "Run" });
export interface Run extends Schema.Schema.Type<typeof Run> {}

export const Signature = Schema.Struct({
  params: Schema.Array(Schema.String),
  requirements: Schema.Array(Schema.String),
}).annotate({ identifier: "Signature" });
export interface Signature extends Schema.Schema.Type<typeof Signature> {}

export const Diagnostic = Schema.Struct({
  code: Schema.String,
  severity: Schema.Literals(["error", "warning", "incomplete"]),
  loc: Schema.NullOr(Loc),
  /** Informative. */
  message: Schema.optionalKey(Schema.String),
}).annotate({ identifier: "Diagnostic" });
export interface Diagnostic extends Schema.Schema.Type<typeof Diagnostic> {}

export const CheckExpect = Schema.Struct({
  status: Schema.Literals(["verified", "incomplete", "rejected"]),
  diagnostics: Schema.Array(Diagnostic),
  /** Informative: the reference rendering of top-level types, by name. */
  types: Schema.optionalKey(Schema.Record(Schema.String, Schema.String)),
}).annotate({ identifier: "CheckExpect" });
export interface CheckExpect extends Schema.Schema.Type<typeof CheckExpect> {}

/** A logical module path: lower-case identifiers separated by `/`, never `main`. */
const ModulePath = /^(?!main$)[a-z_][A-Za-z0-9_]*(\/[a-z_][A-Za-z0-9_]*)*$/;

export const Case = Schema.Struct({
  format: Schema.Literal(FORMAT),
  title: Schema.String,
  /** The Telos source, relative to this file; with `modules`, the entry module `main`. */
  source: Schema.String,
  /**
   * The other modules of the case's module graph (§11.5): logical path, as an
   * `import` writes it, to a Telos file relative to this file.
   */
  modules: Schema.optionalKey(
    Schema.Record(Schema.String.check(Schema.isPattern(ModulePath)), Schema.String),
  ),
  tier: Tier,
  spec: Schema.optionalKey(Schema.Array(Schema.String)),
  quirk: Schema.optionalKey(Schema.String),
  note: Schema.optionalKey(Schema.String),
  /** Outcome of loading the source (parse and build declarations). */
  load: LoadOutcome,
  /** Static checker report, when the case covers the checker. */
  check: Schema.optionalKey(CheckExpect),
  /** Entry contracts (`Program#signature`), by entry name. */
  signatures: Schema.optionalKey(Schema.Record(Schema.String, Signature)),
  runs: Schema.Array(Run),
}).annotate({ identifier: "Case" });
export interface Case extends Schema.Schema.Type<typeof Case> {}

// --- drafts (authoring only) -------------------------------------------------------

// A draft is a case whose expectations may be missing; `run.ts --capture`
// fills them from the reference. Only the inputs are decoded here.

export const DraftExchange = Schema.Union([
  Schema.Struct({ request: Schema.optionalKey(Request), resume: Value }),
  Schema.Struct({ request: Schema.optionalKey(Request), cancel: Schema.Literal(true) }),
  Schema.Struct({
    reuse: Schema.Literals(["resume", "cancel"]),
    answer: Schema.optionalKey(Value),
    expect: Schema.optionalKey(Failure),
  }),
]);
export type DraftExchange = typeof DraftExchange.Type;

export const DraftRun = Schema.Struct({
  ...Run.fields,
  args: Schema.optionalKey(Schema.Array(Value)),
  script: Schema.optionalKey(Schema.Array(DraftExchange)),
  expect: Schema.optionalKey(Outcome),
});
export interface DraftRun extends Schema.Schema.Type<typeof DraftRun> {}

export const DraftCase = Schema.Struct({
  ...Case.fields,
  format: Schema.optionalKey(Schema.Literal(FORMAT)),
  load: Schema.optionalKey(LoadOutcome),
  /** `true` asks for a checker report. */
  check: Schema.optionalKey(Schema.Union([Schema.Literal(true), CheckExpect])),
  /** A list of entry names asks for their signatures. */
  signatures: Schema.optionalKey(
    Schema.Union([Schema.Array(Schema.String), Schema.Record(Schema.String, Signature)]),
  ),
  runs: Schema.optionalKey(Schema.Array(DraftRun)),
});
export interface DraftCase extends Schema.Schema.Type<typeof DraftCase> {}
