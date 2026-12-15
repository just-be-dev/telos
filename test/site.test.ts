import { describe, expect, it } from "vitest";
import { ReplEngine, isDefinition } from "../repl/engine.ts";
import { EXAMPLES } from "../repl/examples.ts";
import { checkProgram, formatDiagnostic } from "../src/check/index.ts";
import { parse } from "../src/parser.ts";
import { TelosWasm } from "../src/wasm/index.ts";
import { readWasm } from "../src/wasm/node.ts";
import { LANDING_RESULT, LANDING_SOURCE } from "../site/source.ts";

// The page runs the Rust runtime (Wasm); the static checks below stay on the
// TypeScript checker (telos-check), whose spec they are.
const module = new WebAssembly.Module(readWasm());

const expectVerified = (label: string, source: string) => {
  const report = checkProgram(parse(source));
  expect(
    report.status,
    `${label}:\n${report.diagnostics.map((d) => formatDiagnostic(d)).join("\n")}`,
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

describe("REPL starter examples", () => {
  // A session accumulates definitions, so each example's definition steps are
  // checked together as one program.
  for (const example of EXAMPLES) {
    const definitions = example.steps.filter(isDefinition);
    if (definitions.length === 0) continue;
    // The TypeScript prototype has no `type` declarations (spec §2.3); examples
    // that declare data are checked by the Rust checker the page runs.
    // Nor error sets (§8.5) or catch (§8.4).
    const declaresData = definitions.some(
      (d) => /^type /m.test(d) || /^error \w+ *[={]/m.test(d) || /\bcatch\b/.test(d),
    );
    it(`"${example.title}" definitions pass the static checker`, () => {
      const source = definitions.join("\n");
      if (!declaresData) return expectVerified(example.id, source);
      const report = TelosWasm.instantiateSync(module).check(source);
      expect(report.status, JSON.stringify(report.diagnostics)).toBe("verified");
    });
  }
});
