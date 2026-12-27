// The portable fixture format, version 1. A case is a JSON file next to the
// Telos source it exercises. These schemas are the definition of the format
// that `conformance/run.ts` checks the cases against.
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
 * and `0.0` being different values. Provisional: P9 (Float is a finite binary64).
 */
export const FloatText = Schema.String.check(
  Schema.isPattern(/^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?$/),
  Schema.makeFilter((text: string) => Number.isFinite(Number(text)), {
    expected: "a finite binary64 value",
  }),
);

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

export const FailureKind = Schema.Literals(["syntax", "runtime", "host"]);

export const Failure = Schema.Struct({
  kind: FailureKind,
  loc: Schema.NullOr(Loc),
  /** Informative: the wording, without the location suffix. */
  message: Schema.optionalKey(Schema.String),
}).annotate({ identifier: "Failure" });

export const Request = Schema.Struct({
  effect: Schema.String,
  /** The type arguments of a generic effect. */
  types: Schema.optionalKey(Schema.Array(Schema.String)),
  op: Schema.String,
  args: Schema.Array(Value),
}).annotate({ identifier: "Request" });

export const Outcome = Schema.Union([
  Schema.Struct({
    value: Value,
    /** Informative: how the value is shown. */
    display: Schema.optionalKey(Schema.String),
  }),
  Schema.Struct({ failure: Failure }),
  Schema.Struct({ cancelled: Schema.Literal(true) }),
  /** The script ended while the execution still waits on this request. */
  Schema.Struct({ pending: Request }),
]).annotate({ identifier: "Outcome" });

export const LoadOutcome = Schema.Union([
  Schema.Literal("ok"),
  Schema.Struct({ failure: Failure }),
]).annotate({ identifier: "LoadOutcome" });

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

// --- cases -------------------------------------------------------------------------

export const Tier = Schema.Literals(["normative", "legacy"]);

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

export const Signature = Schema.Struct({
  params: Schema.Array(Schema.String),
  requirements: Schema.Array(Schema.String),
}).annotate({ identifier: "Signature" });

export const Diagnostic = Schema.Struct({
  code: Schema.String,
  severity: Schema.Literals(["error", "warning", "incomplete"]),
  loc: Schema.NullOr(Loc),
  /** Informative. */
  message: Schema.optionalKey(Schema.String),
}).annotate({ identifier: "Diagnostic" });

export const CheckExpect = Schema.Struct({
  status: Schema.Literals(["verified", "incomplete", "rejected"]),
  diagnostics: Schema.Array(Diagnostic),
  /** Informative: the types of top-level names, as they are shown. */
  types: Schema.optionalKey(Schema.Record(Schema.String, Schema.String)),
}).annotate({ identifier: "CheckExpect" });

/** What an `import` names (spec §11.5): any text but `main`, the entry. */
const ModulePath = /^(?!main$)[^]+$/;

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
  ...classification,
  tier: Tier,
  /** Outcome of loading the source (parse and build declarations). */
  load: LoadOutcome,
  /** Static checker report, when the case covers the checker. */
  check: Schema.optionalKey(CheckExpect),
  /** Entry contracts (`Program#signature`), by entry name. */
  signatures: Schema.optionalKey(Schema.Record(Schema.String, Signature)),
  runs: Schema.Array(Run),
}).annotate({ identifier: "Case" });
export interface Case extends Schema.Schema.Type<typeof Case> {}
