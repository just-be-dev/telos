// Schemas for what crosses the worker boundary and what the page keeps in its
// Model. The worker's side (engine.ts) takes only their types.
import { Schema } from "effect";

export const DefinitionSchema = Schema.Struct({
  name: Schema.String,
  kind: Schema.Literals(["effect", "error", "errorset", "impl", "let", "fn", "type", "import"]),
  source: Schema.String,
  /**
   * Other names it declares: the errors of a grouped error set (`error G { A B }`,
   * spec §8.5). A later definition of one of them does not replace the group.
   */
  declares: Schema.optionalKey(Schema.Array(Schema.String)),
});

export const ReplErrorSchema = Schema.Struct({
  /** "check" is a static rejection by the checker; "internal" a runtime fault. */
  kind: Schema.Literals(["syntax", "check", "runtime", "host", "internal"]),
  message: Schema.String,
  /** Position inside the submitted input (1-based), when known. */
  line: Schema.optionalKey(Schema.Finite),
  col: Schema.optionalKey(Schema.Finite),
  /** Set when the position is inside an earlier definition rather than the input. */
  inDefinition: Schema.optionalKey(Schema.String),
  hint: Schema.optionalKey(Schema.String),
  /** The error with its source, when it has a place in it. */
  drawing: Schema.optionalKey(
    Schema.Struct({
      wide: Schema.String,
      narrow: Schema.String,
      notes: Schema.Array(Schema.String),
    }),
  ),
});

/**
 * A host request as the REPL shows it. `task`: the path of the task that made it
 * (`"0"` is the input's own task, `"0.1"` the second task it forked; §9.3).
 */
export const RequestViewSchema = Schema.Struct({
  task: Schema.String,
  /** With the type arguments that it's asked at: `Store<Int>`. */
  effect: Schema.String,
  op: Schema.String,
  args: Schema.Array(Schema.String),
});

/** Requests the runtime withdrew on the way (a cancelled task, a lost `Wait` alternative). */
const Withdrawn = Schema.optionalKey(Schema.Array(RequestViewSchema));

export const AnswerHintSchema = Schema.Struct({
  type: Schema.String,
  example: Schema.String,
  help: Schema.String,
});

export const RequestSchema = Schema.Struct({
  type: Schema.Literal("request"),
  /** With the type arguments that it's asked at: `Store<Int>`. */
  effect: Schema.String,
  op: Schema.String,
  args: Schema.Array(Schema.String),
  /** The requesting task, when the input forked tasks (not the input's own task "0"). */
  task: Schema.optionalKey(Schema.String),
  /** The other requests waiting at the same time, any of which may be answered instead. */
  waiting: Schema.optionalKey(Schema.Array(RequestViewSchema)),
  withdrawn: Withdrawn,
  /** The answer the operation expects, when its type is known. */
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
  /** True while a host request still waits for an answer (also after a bad answer). */
  pending: Schema.Boolean,
  /** The session's definitions after this step, for the sidebar and for restarts. */
  defs: Schema.Array(DefinitionSchema),
});

/** The worker's reply, as validated at the page boundary. */
export type Reply = typeof FromWorkerSchema.Type;
