import { describe, expect, it } from "vitest";
import { ReplEngine } from "../repl/engine.ts";
import { LANDING_RESULT, LANDING_SOURCE } from "../site/source.ts";

describe("landing example", () => {
  it("prints what the page says it prints", () => {
    const repl = new ReplEngine();
    expect(repl.submit(LANDING_SOURCE).type).toBe("defined");
    expect(repl.submit("main()")).toEqual({ type: "value", text: LANDING_RESULT });
  });
});
