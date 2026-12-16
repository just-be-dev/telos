import { describe, expect, it } from "vitest";
import { ReplEngine, isDefinition } from "../repl/engine.ts";
import { EXAMPLES } from "../repl/examples.ts";
import { TelosWasm } from "../src/wasm/index.ts";
import { readWasm } from "../src/wasm/node.ts";
import { LANDING_RESULT, LANDING_SOURCE } from "../site/source.ts";
import { lessons, pathFor } from "../site/tour/lessons.ts";

// The page runs the Rust runtime (Wasm); the static checks use its checker too.
const module = new WebAssembly.Module(readWasm());
const telos = TelosWasm.instantiateSync(module);

const expectVerified = (label: string, source: string) => {
  const report = telos.check(source);
  expect(
    report.status,
    `${label}:\n${report.diagnostics.map((d) => d.rendered ?? d.message).join("\n")}`,
  ).toBe("verified");
};

describe("landing example", () => {
  it("prints what the page says it prints", () => {
    const repl = ReplEngine.fromModule(module);
    expect(repl.submit(LANDING_SOURCE).type).toBe("defined");
    expect(repl.submit("main()")).toEqual({ type: "value", text: LANDING_RESULT });
  });

  it("passes the static checker", () => {
    expectVerified("landing", LANDING_SOURCE);
  });
});

describe("language tour", () => {
  const results: Record<string, string> = {
    "": '"shipped"',
    values: "(42, false)",
    choices: '"come in"',
    functions: "62",
    patterns: '"discuss"',
    unions: "3",
    effects: "(42, true)",
    handlers: '"held"',
    state: LANDING_RESULT,
    machines: "(true, false)",
    errors: "(Ok(40), Err(Missing))",
    recovery: "(20, 15)",
  };
  it("gives each lesson its own URL", () => {
    expect(new Set(lessons.map(pathFor)).size).toBe(lessons.length);
  });
  for (const { slug, source } of lessons) {
    it(`runs ${slug || "the opening lesson"} in a fresh interpreter`, () => {
      const repl = ReplEngine.fromModule(module);
      let out = repl.submit(source);
      if (out.type === "defined") {
        expectVerified(slug, source);
        out = repl.submit("main()");
      }
      if (slug === "" || slug === "effects") {
        expect(out).toMatchObject({ type: "request", effect: slug === "" ? "Approval" : "Seats" });
        out = repl.answer(slug === "" ? "true" : "42");
      }
      expect(out).toEqual({ type: "value", text: results[slug] });
    });
  }
});

describe("REPL starter examples", () => {
  // A session accumulates definitions, so each example's definition steps are
  // checked together as one program.
  // Indexed lists (spec 5.3.1) need a module built with them; see repl-engine.test.ts.
  const indexing = telos.check("fn f() -> Int { [1][0] }").status === "verified";
  for (const example of EXAMPLES.filter((e) => indexing || e.id !== "lists")) {
    const definitions = example.steps.filter(isDefinition);
    if (definitions.length === 0) continue;
    it(`"${example.title}" definitions pass the static checker`, () => {
      expectVerified(example.id, definitions.join("\n"));
    });
  }
});
