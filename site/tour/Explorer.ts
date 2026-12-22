// A lesson section that steps through one piece of syntax: a short explanation, buttons
// that change the inputs, and what the runtime did with them. Which expressions ran,
// their order and their values come from evaluating the example (trace.ts). Any lesson
// can list sections; Page.ts draws them under the editor.
import { Command, Component, UiSchema } from "@effect/ui";
import { Html } from "@effect/ui/html";
import { Effect, Layer, Schema, Semaphore } from "effect";
import { Interpreter, layer } from "../../repl/Interpreter.ts";
import { highlighted } from "../highlight.ts";
import { ExampleSchema, initialValues, pieces, trace, TraceSchema, type Trace } from "./trace.ts";

export interface Section {
  /** The syntax, as the reader would write it. */
  readonly form: string;
  readonly title: string;
  /** Teaches the form before the example; backquotes mark code. */
  readonly text: string;
  readonly example: typeof ExampleSchema.Type;
}

const ValuesSchema = Schema.Record(Schema.String, Schema.String);

const Message = UiSchema.TaggedEnum({
  Pick: { name: Schema.String, value: Schema.String },
  Traced: { id: Schema.Finite, trace: TraceSchema },
});

class Evaluate extends Command.Service<Evaluate>()("tour/Explorer/Evaluate", {
  args: { id: Schema.Finite, example: ExampleSchema, values: ValuesSchema },
  success: Message,
  mode: "switch",
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const interpreter = yield* Interpreter;
      // The sections of a page share one worker, and a run spans several steps.
      const turn = yield* Semaphore.make(1);
      return ({ id, example, values }) =>
        trace(example, values, (step) =>
          interpreter.step(step, 5000).pipe(Effect.map((reply) => reply.outcome)),
        ).pipe(
          turn.withPermits(1),
          Effect.catch((error) =>
            Effect.succeed<Trace>({
              steps: [],
              ok: false,
              result:
                error._tag === "Repl.StepTimedOut" ? "Stopped after 5 seconds." : error.message,
            }),
          ),
          Effect.map((result) => Message.Traced({ id, trace: result })),
        );
    }),
  );
}

const Model = Schema.Struct({
  id: Schema.Finite,
  values: ValuesSchema,
  /** Null while the example runs. */
  trace: Schema.NullOr(TraceSchema),
});

type H = Html.H<typeof Message.Type>;

/** What happened to a watched expression: its turn and value, or that it was skipped. */
const statusOf = (result: Trace | null, mark: number) => {
  if (!result?.ok) return { state: "unknown", turn: "", value: "" };
  const at = result.steps.findIndex((step) => step.mark === mark);
  const step = result.steps[at];
  return step === undefined
    ? { state: "skipped", turn: "–", value: "not evaluated" }
    : { state: "ran", turn: String(at + 1), value: step.value };
};

const view = (h: H, example: typeof ExampleSchema.Type, model: typeof Model.Type) => {
  const code = pieces(example, model.values);
  const watched = code.flatMap(({ text, mark }) => (mark === null ? [] : [{ text, mark }]));
  return h.div.class("explorer").children(
    h.div.class("inputs").children(
      example.inputs.map(({ name, values }) =>
        h.div
          .class("input")
          .attrs({ role: "group", "aria-label": `Value of ${name}` })
          .children(
            h.span.children(`${name} =`),
            values.map((value) =>
              h.button
                .attr("aria-pressed", String(model.values[name] === value))
                .on("click", Message.Pick({ name, value }))
                .children(value),
            ),
          ),
      ),
    ),
    h.pre
      .class("example")
      .children(
        code.flatMap(({ text, mark }) =>
          mark === null
            ? highlighted(h, text)
            : [
                h.span
                  .class("watched", statusOf(model.trace, mark).state)
                  .children(highlighted(h, text)),
              ],
        ),
      ),
    h.div
      .class("evaluation")
      .attrs({ "aria-live": "polite", "aria-busy": String(model.trace === null) })
      .children(
        h.ul.attr("aria-label", "What was evaluated, in source order").children(
          watched.map(({ text, mark }) => {
            const { state, turn, value } = statusOf(model.trace, mark);
            return h.li.class(state).children(
              h.span
                .class("turn")
                .attr("aria-label", state === "ran" ? `Step ${turn}` : undefined)
                .children(turn),
              h.code.children(text),
              h.span.class("became").children(value),
            );
          }),
        ),
        h.div
          .class("result", model.trace?.ok === false ? "failed" : "")
          .children(h.strong.children("Result"), h.pre.children(model.trace?.result ?? "…")),
      ),
  );
};

export const Explorer = Html.component({
  name: "Explorer",
  props: Schema.Struct({ example: ExampleSchema }),
  model: Model,
  message: Message,
})
  .make({
    init: ($) => {
      const { example } = $.props;
      const values = initialValues(example);
      return $.set({ id: 0, values, trace: null }).run(Evaluate.make({ id: 0, example, values }));
    },
    update: {
      Pick: ($, { name, value }) => {
        if ($.model.values[name] === value) return $.model;
        const id = $.model.id + 1;
        const values = { ...$.model.values, [name]: value };
        return $.evolve({ id, values, trace: null }).run(
          Evaluate.make({ id, example: $.props.example, values }),
        );
      },
      Traced: ($, { id, trace }) => (id === $.model.id ? $.evolve({ trace }) : $.model),
    },
    view: (h, model) => view(h, h.props.example, model),
  })
  .pipe(
    Component.provide(
      Evaluate.layer.pipe(
        Layer.provide(layer(() => new Worker("/repl/worker.js", { type: "module" }))),
      ),
    ),
  );
