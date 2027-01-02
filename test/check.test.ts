// The checker's JS surface: "telos-js/check" (the checker in Wasm) and the
// telos-check CLI. What the checker accepts and rejects is tested in
// blood/check.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Check from "telos-js/check";
import { load, memoryModules, sharedTelosWasm } from "telos-js";
import { main as cli } from "../src/check/cli.ts";

const example = (path: string) =>
  readFileSync(new URL(`../examples/${path}`, import.meta.url), "utf8");

/** A receiver whose effect only a later use in its group determines: incomplete. */
const RECEIVER_LATER =
  "effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x) {\n    let n = x.Get\n    g(x)\n}\nfn g(y: A) -> Int { f(y) }";

describe("static checker: Effect API and CLI", () => {
  it("verifies the examples without running them", () => {
    for (const file of ["approval.telos", "atm.telos", "checkers/checkers.telos"]) {
      const report = sharedTelosWasm().checkModulesSync(
        "main",
        memoryModules({ main: example(file) }),
      );
      assert.strictEqual(
        report.status,
        "verified",
        report.diagnostics.map((d) => Check.formatDiagnostic(d, file)).join("\n"),
      );
    }
    // Running main would not terminate; checking it returns at once.
    const forever = `fn forever(n: Int) -> Int { forever(n + 1) }\nfn main() -> Int { forever(0) }`;
    assert.strictEqual(sharedTelosWasm().check(forever).status, "verified");
  });

  it.effect("check reports diagnostics without failing", () =>
    Effect.gen(function* () {
      const r = yield* Check.check(`fn f() { 1 + "a" }`);
      assert.strictEqual(r.status, "rejected");
      const [first] = r.diagnostics;
      assert.strictEqual(
        first && Check.formatDiagnostic(first, "x.telos"),
        "x.telos:1:14: error[type-mismatch]: + operand: expected Int, found String",
      );
      assert.strictEqual((yield* Check.check(RECEIVER_LATER)).status, "incomplete");
    }).pipe(Effect.provide(Check.layerDefault)),
  );

  it.effect("check fails with TelosSyntaxError on unparsable input", () =>
    Effect.gen(function* () {
      const error = yield* Effect.flip(Check.check("fn main( {"));
      assert.strictEqual(error._tag, "TelosSyntaxError");
      assert.deepStrictEqual(error.loc, { line: 1, col: 11 });
    }).pipe(Effect.provide(Check.layerDefault)),
  );

  it.effect("loadChecked gates loading on the report; runtime is unchanged", () =>
    Effect.gen(function* () {
      const program = yield* Check.loadChecked(example("approval.telos"));
      assert.deepStrictEqual(program.call("main"), load(example("approval.telos")).call("main"));
      const rejected = yield* Effect.flip(Check.loadChecked(`fn f() -> Int { 1 + "one" }`));
      assert.strictEqual(rejected._tag, "TelosTypeError");
      assert.strictEqual(rejected._tag === "TelosTypeError" && rejected.status, "rejected");
      const incomplete = yield* Effect.flip(Check.loadChecked(RECEIVER_LATER));
      assert.strictEqual(incomplete._tag === "TelosTypeError" && incomplete.status, "incomplete");
    }).pipe(Effect.scoped, Effect.provide(Check.layerDefault)),
  );

  it.effect("the CLI exits 0, 1, 2 or 64", () =>
    Effect.gen(function* () {
      const quiet = <A, E>(eff: Effect.Effect<A, E>, lines?: Array<string>) =>
        Effect.acquireUseRelease(
          Effect.sync(() => {
            const log = console.log;
            console.log = (line: string) => void lines?.push(line);
            return log;
          }),
          () => eff,
          (log) => Effect.sync(() => (console.log = log)),
        );
      const dir = new URL("../examples/", import.meta.url).pathname;
      const tmp = mkdtempSync(join(tmpdir(), "telos-check-"));
      try {
        const incomplete = join(tmp, "incomplete.telos");
        writeFileSync(incomplete, RECEIVER_LATER);
        assert.strictEqual(yield* quiet(cli([`${dir}atm.telos`])), 0);
        assert.strictEqual(yield* quiet(cli([`${dir}run.js`])), 1);
        assert.strictEqual(yield* quiet(cli([incomplete])), 2);
        assert.strictEqual(yield* quiet(cli(["--allow-incomplete", incomplete])), 0);
        // A file can't move the cursor, by its text or its name.
        const hostile = join(tmp, "a\x1b[2J.telos");
        writeFileSync(hostile, "fn main() { \x07 }");
        const lines: Array<string> = [];
        yield* quiet(cli([hostile, `${dir}atm.telos`]), lines);
        const shown = join(tmp, "a␛[2J.telos");
        assert.deepStrictEqual(lines, [
          `${shown}:1:13: error[syntax]: Unexpected character '␇'`,
          `${shown}: rejected`,
          `${dir}atm.telos: verified`,
        ]);
        // Show the checker's advice and point to the declaration, even in a second file.
        const typo = join(tmp, "typo.telos");
        const use = join(tmp, "use.telos");
        const calcs = join(tmp, "calcs.telos");
        writeFileSync(typo, "fn main() { let colour = 3\n color }");
        writeFileSync(use, "import calcs\nfn main() { calcs.plus(1) }");
        writeFileSync(calcs, "pub fn plus(a: Int, b: Int) { a + b }");
        const details: Array<string> = [];
        assert.strictEqual(yield* quiet(cli([typo, use]), details), 1);
        assert.deepStrictEqual(details, [
          `${typo}:2:2: error[unknown-name]: Unknown name color`,
          "    help: did you mean `colour`?",
          `${typo}: rejected`,
          `${use}:2:23: error[arity]: calcs.plus expects 2 argument(s), got 1`,
          `    ${calcs}:1:8  plus  declared here`,
          `${use}: rejected`,
        ]);
        // Imports come from the script's folder and the standard library.
        assert.strictEqual(yield* quiet(cli([`${dir}modules/counter/main.telos`])), 0);
        assert.strictEqual(yield* quiet(cli([`${dir}consumers.telos`])), 0);
        const outside = join(tmp, "outside.telos");
        writeFileSync(outside, "import ../incomplete\nfn main() { 1 }");
        assert.strictEqual(yield* quiet(cli([outside])), 1);
      } finally {
        rmSync(tmp, { recursive: true, force: true });
      }
      const errs = console.error;
      console.error = () => {};
      try {
        assert.strictEqual(yield* quiet(cli([])), 64);
        assert.strictEqual(yield* quiet(cli(["--reference", `${dir}atm.telos`])), 64);
      } finally {
        console.error = errs;
      }
    }),
  );
});
