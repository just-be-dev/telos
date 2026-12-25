// What the REPL's page holds while a program runs, asks and ends (repl/model.ts), and what the tour's
// answer field offers. The engine that answers is the worker's.
import { describe, expect, it } from "vitest";
import { EXAMPLES } from "../repl/examples.ts";
import { answerPrompt } from "../repl/hint.ts";
import {
  asking,
  cleared,
  completed,
  loadExample,
  opened,
  replied,
  setEditor,
  started,
  type Model,
} from "../repl/model.ts";
import type { Outcome } from "../repl/engine.ts";
import { newEngine } from "./support/compiler.ts";

/** The page's steps against an engine that knows the effect `Quiz`. */
const session = async () => {
  const engine = newEngine();
  await engine.submit("effect Quiz = | Guess -> Int");
  const heard = (model: Model, outcome: Outcome): Model =>
    completed(model, model.current ?? 0, {
      id: 0,
      outcome,
      defs: engine.definitions(),
      pending: engine.hasPendingRequest(),
    });
  return {
    run: async (model: Model) => heard(started(model), await engine.submit(model.text)),
    answer: (model: Model, text: string) => {
      const asked = asking(model);
      if (asked === undefined) throw new Error("nothing is asked");
      return heard(replied(model, asked), engine.answer(text));
    },
  };
};
const typed = (text: string) => setEditor(opened(null), text);
const ended = (text: string) => ({ out: { _tag: "Done", outcome: { type: "value", text } } });

describe("the REPL page's model", () => {
  it("clears the editor of what ran, and keeps what was typed meanwhile", async () => {
    const { run, answer } = await session();
    const asks = await run(typed("Quiz.Guess * 2"));
    expect(answer(asks, "21")).toMatchObject({ entries: [ended("42")], text: "" });
    const again = await run(typed("Quiz.Guess * 2"));
    expect(answer({ ...again, text: "fn next() { 1 }" }, "21")).toMatchObject({
      entries: [ended("42")],
      text: "fn next() { 1 }",
      current: null,
    });
  });

  it("starts an example that was picked during a run at its first step", async () => {
    const { run, answer } = await session();
    const example = EXAMPLES.find((e) => e.id === "functions");
    if (example === undefined) throw new Error("no such example");
    const picked = loadExample(await run(typed("Quiz.Guess")), example, 0);
    const first = answer(picked, "21");
    expect(first.text).toBe(example.steps[0]);
    expect((await run(first)).text).toBe(example.steps[1]);
  });

  it("keeps the question of a running program when the transcript is cleared", async () => {
    const { run, answer } = await session();
    const asks = cleared(await run(await run(typed("1")).then((m) => setEditor(m, "Quiz.Guess"))));
    expect(asks.entries).toMatchObject([{ input: "Quiz.Guess", out: { _tag: "Asking" } }]);
    const done = answer(asks, "21");
    expect(done.entries).toMatchObject([ended("21")]);
    expect(cleared(done).entries).toEqual([]);
  });

  it("takes one reply to a question, and another once it is refused or the next one is asked", async () => {
    const { run, answer } = await session();
    const asks = await run(typed("(Quiz.Guess, Quiz.Guess)"));
    const asked = asking(asks);
    if (asked === undefined) throw new Error("nothing is asked");
    expect(asking(replied(asks, asked))).toBeUndefined();
    const refused = answer(asks, "no");
    expect(asking(refused)?.out.error).toBe("Quiz.Guess expects an Int, like 42; got `no`");
    const next = answer(refused, "21");
    expect(asking(next)?.out.error).toBeNull();
    expect(answer(next, "4").entries).toMatchObject([ended("(21, 4)")]);
  });
});

it("offers true and false for a Bool, and a field for anything else", async () => {
  const offered = async (answer: string) => {
    const engine = newEngine();
    await engine.submit(`effect Approval = | Wait(text: String) -> ${answer}`);
    const asked = await engine.submit('Approval.Wait("x")');
    return asked.type === "request" ? answerPrompt(asked.expects).choices : undefined;
  };
  expect(await offered("Bool")).toEqual(["true", "false"]);
  expect(await offered("String")).toEqual([]);
});
