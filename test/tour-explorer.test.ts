import { HtmlLocator, HtmlScene } from "@effect/ui/html/testing";
import { Locator } from "@effect/ui/testing";
import { Effect } from "effect";
import { describe, expect, it } from "vitest";
import { ReplEngine } from "../repl/engine.ts";
import { Evaluate, Explorer, Message } from "../site/tour/Explorer.ts";
import { lessons } from "../site/tour/lessons.ts";
import {
  initialValues,
  pieces,
  trace,
  type Example,
  type Trace,
  type Values,
} from "../site/tour/trace.ts";
import { readWasm } from "../src/wasm/node.ts";

const module = new WebAssembly.Module(readWasm());

const evaluate = (example: Example, values: Values) => {
  const repl = ReplEngine.fromModule(module);
  return trace(example, values, (step) =>
    Effect.sync(() => (step.type === "submit" ? repl.submit(step.input) : repl.answer(step.text))),
  );
};

/** One row for each time a watched expression ran, and one for each that never did. */
const rowsOf = (example: Example, values: Values, { steps }: Trace) => {
  const ran = new Set(steps.map(({ mark }) => mark));
  return (
    steps.length + pieces(example, values).filter((p) => p.mark !== null && !ran.has(p.mark)).length
  );
};

describe("tour explorer", () => {
  for (const { slug, sections } of lessons) {
    for (const { form, example } of sections ?? []) {
      // Emptying the evaluation until the next result arrives collapses the section and
      // makes the page jump.
      it(`${slug}: keeps the last run of ${form} on screen until the next is ready`, () =>
        Effect.gen(function* () {
          const s = yield* HtmlScene.make(Explorer, { example });
          const code = Locator.attr("class", "example");
          const evaluation = Locator.attr("class", "evaluation");
          const shown = () => [s.get(code), s.get(evaluation)].map(Locator.textOf);
          let values = initialValues(example);
          let id = 0;
          s.resolve(Evaluate, Message.Traced({ id, trace: yield* evaluate(example, values) }));
          for (const input of example.inputs) {
            for (const value of [...input.values.slice(1), input.values[0]]) {
              const before = shown();
              values = { ...values, [input.name]: value };
              s.click(
                Locator.inside(
                  HtmlLocator.role("group", { name: `Value of ${input.name}` }),
                  HtmlLocator.role("button", { name: value }),
                ),
              );
              s.expectExact(Evaluate.make({ id: ++id, example, values }));
              s.expect(evaluation).toHaveAttribute("aria-busy", "true");
              expect(shown()).toEqual(before);
              const traced = yield* evaluate(example, values);
              s.resolve(Evaluate, Message.Traced({ id, trace: traced }));
              s.expect(evaluation).toHaveAttribute("aria-busy", "false");
              expect(shown()).not.toEqual(before);
              expect(s.all(Locator.tag("li"))).toHaveLength(rowsOf(example, values, traced));
            }
          }
        }).pipe(Effect.scoped, Effect.runPromise));
    }
  }
});
