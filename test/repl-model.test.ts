// What the REPL's page and the tour offer for an answer (repl/hint.ts).
import { expect, it } from "vitest";
import { answerPrompt } from "../repl/hint.ts";
import { newEngine } from "./support/compiler.ts";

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
