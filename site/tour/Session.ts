import { Command, UiSchema } from "@effect/ui";
import { Effect, Schema } from "effect";
import { Interpreter } from "../../repl/Interpreter.ts";
import { OutcomeSchema, RequestSchema } from "../../repl/schema.ts";

/** What the live view of a UI lesson says of its programs (live/protocol.ts). */
export const LiveEvent = Schema.Union([
  Schema.Struct({ type: Schema.Literal("drawn"), id: Schema.Finite }),
  Schema.Struct({
    type: Schema.Literal("ended"),
    id: Schema.Finite,
    outcome: OutcomeSchema,
    shown: Schema.Boolean,
  }),
]);
export type LiveEvent = typeof LiveEvent.Type;

export const Message = UiSchema.TaggedEnum({
  Edit: { text: Schema.String },
  Run: {},
  Restore: {},
  Stop: {},
  TypeAnswer: { text: Schema.String },
  Answer: { text: Schema.String },
  ToggleContents: {},
  Ignore: {},
  Completed: { id: Schema.Finite, outcome: OutcomeSchema, pending: Schema.Boolean },
  Live: { event: LiveEvent },
});

const Action = Schema.Union([
  Schema.TaggedStruct("Run", { source: Schema.String, debounce: Schema.Boolean }),
  Schema.TaggedStruct("Answer", { text: Schema.String }),
  Schema.TaggedStruct("Stop", {}),
]);

// Switch interrupts both the debounce and the worker listener. Replies already enqueued
// in the UI are gated by id as well. Only an answer may reuse a suspended interpreter.
export class Evaluate extends Command.Service<Evaluate>()("tour/Evaluate", {
  args: { id: Schema.Finite, action: Action },
  success: Message,
  mode: "switch",
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const interpreter = yield* Interpreter;
      const submit = (input: string) => interpreter.step({ type: "submit", input }, 5000);
      const run = Effect.fn("Tour.run")(function* (action: typeof Action.Type) {
        if (action._tag === "Answer") {
          return yield* interpreter.step({ type: "answer", text: action.text }, 5000);
        }
        if (action._tag === "Stop") {
          yield* interpreter.restart([]);
          return null;
        }
        const reset = interpreter.restart([]);
        yield* action.debounce ? reset.pipe(Effect.delay(350)) : reset;
        const reply = yield* submit(action.source);
        if (reply.outcome.type === "defined" && reply.outcome.names.includes("main")) {
          return yield* submit("main()");
        }
        return reply;
      });
      return ({ id, action }) =>
        run(action).pipe(
          Effect.map((reply) =>
            reply === null
              ? Message.Ignore()
              : Message.Completed({
                  id,
                  outcome: reply.outcome,
                  pending: reply.pending,
                }),
          ),
          Effect.catch((error) =>
            Effect.succeed(
              Message.Completed({
                id,
                pending: false,
                outcome: {
                  type: "error",
                  error: {
                    kind: "runtime",
                    message:
                      error._tag === "Repl.StepTimedOut"
                        ? "Stopped after 5 seconds. Try a smaller input or check for runaway recursion."
                        : error.message,
                  },
                },
              }),
            ),
          ),
        );
    }),
  );
}

export const Model = Schema.Struct({
  source: Schema.String,
  rev: Schema.Finite,
  id: Schema.Finite,
  outcome: Schema.NullOr(OutcomeSchema),
  answering: Schema.NullOr(RequestSchema),
  answer: Schema.String,
  contents: Schema.Boolean,
});
export type Model = typeof Model.Type;

export const start = (source: string, id: number, debounce = false) =>
  Evaluate.make({
    id,
    action: { _tag: "Run", source, debounce },
  });
