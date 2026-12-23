// A lesson section that steps through one piece of syntax: a short explanation, buttons
// that change the inputs, and what the runtime did with them. Which expressions ran,
// their order and their values come from evaluating the example (trace.ts). Any lesson
// can list sections; Page.ts draws them under the editor.
import { Command, Component, UiSchema } from "@effect/ui";
import { Html } from "@effect/ui/html";
import { Effect, Layer, Schema, Semaphore } from "effect";
import { Interpreter, layer } from "../../repl/Interpreter.ts";
import { highlighted } from "../highlight.ts";
import {
  ExampleSchema,
  initialValues,
  isArm,
  pieces,
  trace,
  TraceSchema,
  type Trace,
} from "./trace.ts";

export interface Section {
  /** The syntax, as the reader would write it. */
  readonly form: string;
  readonly title: string;
  /** Teaches the form before the example; backquotes mark code. */
  readonly text: string;
  readonly example: typeof ExampleSchema.Type;
}

const ValuesSchema = Schema.Record(Schema.String, Schema.String);

export const Message = UiSchema.TaggedEnum({
  Pick: { name: Schema.String, value: Schema.String },
  Traced: { id: Schema.Finite, trace: TraceSchema },
});

export class Evaluate extends Command.Service<Evaluate>()("tour/Explorer/Evaluate", {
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
  /** What the reader picked. */
  values: ValuesSchema,
  /** The latest finished run and its inputs; null before the first. It stays on screen
      while the next one runs, so the section never collapses in between. */
  shown: Schema.NullOr(Schema.Struct({ values: ValuesSchema, trace: TraceSchema })),
  busy: Schema.Boolean,
});

type H = Html.H<typeof Message.Type>;

/** Whether a watched expression was evaluated. */
const stateOf = (result: Trace | null, mark: number) => {
  if (!result?.ok) return "unknown";
  return result.steps.some((step) => step.mark === mark) ? "ran" : "skipped";
};

const view = (h: H, example: typeof ExampleSchema.Type, model: typeof Model.Type) => {
  const run = model.shown?.trace ?? null;
  // The source belongs to the run on screen: both change together.
  const code = pieces(example, model.shown?.values ?? model.values);
  const watched = code.flatMap(({ text, mark }) => (mark === null ? [] : [text]));
  const row = (state: "ran" | "skipped", turn: string, text: string, value: string) =>
    h.li.class(state).children(
      h.span
        .class("turn")
        .attr("aria-label", state === "ran" ? `Step ${turn}` : undefined)
        .children(turn),
      h.code.children(text),
      h.span.class("became").children(value),
    );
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
            : [h.span.class("watched", stateOf(run, mark)).children(highlighted(h, text))],
        ),
      ),
    h.div
      .class("evaluation")
      .attrs({ "aria-live": "polite", "aria-busy": String(model.busy) })
      .children(
        // In evaluation order: a function body can run more than once, and its source
        // often comes before the call. What never ran goes last.
        // An example may watch nothing and only show its result.
        watched.length === 0
          ? null
          : h.ul.attr("aria-label", "What was evaluated, in order").children(
              run?.steps.map(({ mark, value }, at) =>
                row("ran", String(at + 1), watched[mark] ?? "", value),
              ),
              watched.flatMap((text, mark) =>
                stateOf(run, mark) === "skipped"
                  ? [row("skipped", "–", text, isArm(text) ? "not chosen" : "not evaluated")]
                  : [],
              ),
            ),
        h.div
          .class("result", run?.ok === false ? "failed" : "")
          .children(h.strong.children("Result"), h.pre.children(run?.result ?? "…")),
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
      return $.set({ id: 0, values, shown: null, busy: true }).run(
        Evaluate.make({ id: 0, example, values }),
      );
    },
    update: {
      Pick: ($, { name, value }) => {
        if ($.model.values[name] === value) return $.model;
        const id = $.model.id + 1;
        const values = { ...$.model.values, [name]: value };
        return $.evolve({ id, values, busy: true }).run(
          Evaluate.make({ id, example: $.props.example, values }),
        );
      },
      Traced: ($, { id, trace }) =>
        id === $.model.id
          ? $.evolve({ shown: { values: $.model.values, trace }, busy: false })
          : $.model,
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
