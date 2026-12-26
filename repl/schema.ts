// Schemas for what crosses the worker boundary and what the page keeps in its
// Model. The plain TypeScript types in engine.ts and protocol.ts stay the
// source of truth: the checks at the bottom fail to compile if a Schema drifts
// from them.
import { Schema } from "effect";
import type { Definition, Outcome, ReplError } from "./engine.ts";
import type { FromWorker } from "./protocol.ts";

export const DefinitionSchema = Schema.Struct({
  name: Schema.String,
  kind: Schema.Literals([
    "effect",
    "error",
    "errorset",
    "impl",
    "machine",
    "actor",
    "fn",
    "type",
    "import",
  ]),
  source: Schema.String,
  declares: Schema.optionalKey(Schema.Array(Schema.String)),
});

export const ReplErrorSchema = Schema.Struct({
  kind: Schema.Literals(["syntax", "check", "runtime", "host", "internal"]),
  message: Schema.String,
  line: Schema.optionalKey(Schema.Finite),
  col: Schema.optionalKey(Schema.Finite),
  inDefinition: Schema.optionalKey(Schema.String),
  hint: Schema.optionalKey(Schema.String),
  drawing: Schema.optionalKey(
    Schema.Struct({
      wide: Schema.String,
      narrow: Schema.String,
      notes: Schema.Array(Schema.String),
    }),
  ),
});

export const RequestViewSchema = Schema.Struct({
  task: Schema.String,
  effect: Schema.String,
  op: Schema.String,
  args: Schema.Array(Schema.String),
});

const Withdrawn = Schema.optionalKey(Schema.Array(RequestViewSchema));

export const AnswerHintSchema = Schema.Struct({
  type: Schema.String,
  example: Schema.String,
  help: Schema.String,
});

export const RequestSchema = Schema.Struct({
  type: Schema.Literal("request"),
  effect: Schema.String,
  op: Schema.String,
  args: Schema.Array(Schema.String),
  task: Schema.optionalKey(Schema.String),
  waiting: Schema.optionalKey(Schema.Array(RequestViewSchema)),
  withdrawn: Withdrawn,
  expects: Schema.optionalKey(AnswerHintSchema),
});

export const OutcomeSchema = Schema.Union([
  Schema.Struct({ type: Schema.Literal("empty") }),
  Schema.Struct({ type: Schema.Literal("defined"), names: Schema.Array(Schema.String) }),
  Schema.Struct({ type: Schema.Literal("value"), text: Schema.String, withdrawn: Withdrawn }),
  RequestSchema,
  Schema.Struct({ type: Schema.Literal("cancelled"), withdrawn: Withdrawn }),
  Schema.Struct({ type: Schema.Literal("error"), error: ReplErrorSchema }),
]);

export const FromWorkerSchema = Schema.Struct({
  id: Schema.Finite,
  outcome: OutcomeSchema,
  pending: Schema.Boolean,
  defs: Schema.Array(DefinitionSchema),
});

/** The worker's reply, as validated at the page boundary. */
export type Reply = typeof FromWorkerSchema.Type;

// Compile-time drift checks: a value of the engine's type must be accepted
// as the Schema's type, and the other way round.
type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
const sameDefinition: Same<typeof DefinitionSchema.Type, Definition> = true;
const sameError: Same<typeof ReplErrorSchema.Type, ReplError> = true;
const sameOutcome: Same<typeof OutcomeSchema.Type, Outcome> = true;
const sameReply: Same<Reply, FromWorker> = true;
export const schemaChecks: ReadonlyArray<true> = [
  sameDefinition,
  sameError,
  sameOutcome,
  sameReply,
];
