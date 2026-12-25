// The default entries ("telos-js", "telos-js/effect", "telos-js/check") run the
// Telos runtime in Wasm, through the package's own name. Also: the browser
// condition has no file system loader, and a browser bundle of the defaults has
// none either.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Telos from "telos-js";
import * as Check from "telos-js/check";
import * as TelosEffect from "telos-js/effect";
import * as Wasm from "telos-js/wasm";
import * as WasmEffect from "telos-js/wasm/effect";
import { sharedTelosWasm } from "telos-js/wasm/node";
import { main as cli } from "../src/check/cli.ts";

const root = new URL("../", import.meta.url);
const path = (relative: string): string => fileURLToPath(new URL(relative, root));
const APPROVAL = readFileSync(new URL("examples/approval.telos", root), "utf8");
// Well-formed, but the checker rejects it: the Telos runtime refuses it at load.
const ILL_TYPED = 'fn main() -> Int { "not an int" }';

describe("telos-js (default entry)", () => {
  it("loads programs into the runtime's shared Wasm instance", () => {
    const telos = Telos.sharedTelosWasm();
    assert.strictEqual(telos, sharedTelosWasm(), "telos-js/wasm/node shares the instance");
    const before = telos.stats().programs;
    const program = Telos.load(APPROVAL);
    assert.instanceOf(program, Wasm.Program);
    assert.strictEqual(telos.stats().programs, before + 1);
    assert.strictEqual(Telos.formatValue(program.call("main")), "((10, 11), (12, 13))");
    program.dispose();
    assert.strictEqual(telos.stats().programs, before);
  });

  it("checks on load", () => {
    let thrown: unknown;
    try {
      Telos.load(ILL_TYPED);
    } catch (error) {
      thrown = error;
    }
    assert.instanceOf(thrown, Telos.TelosWasmError);
    assert.instanceOf(thrown, Telos.TelosError);
    if (thrown instanceof Telos.TelosWasmError) {
      assert.strictEqual(thrown.phase, "check");
      assert.strictEqual(thrown.code, "type-mismatch");
    }
  });

  it("keeps the embedding shape: start, resume, run, signature", async () => {
    const program = Telos.load(APPROVAL);
    const state = program.start("ticket_review", ["ship it"], { capabilities: ["Approval"] });
    assert.strictEqual(state.status, "suspended");
    if (state.status !== "suspended") return;
    assert.deepStrictEqual([state.request.effect, state.request.op], ["Approval", "Wait"]);
    const done = state.resume(true);
    assert.strictEqual(done.status, "done");
    const value = await program.run("ticket_review", ["ship it"], {
      Approval: { Wait: async () => true },
    });
    assert.strictEqual(Telos.formatValue(value), "((100, 101), true)");
    assert.deepStrictEqual(program.signature("ticket_review").requirements, ["Approval"]);
  });

  it("re-exports the low-level Wasm API unchanged", () => {
    assert.strictEqual(Telos.Program, Wasm.Program);
    assert.strictEqual(Telos.TelosWasm, Wasm.TelosWasm);
    assert.strictEqual(Telos.formatValue, Wasm.formatValue);
    assert.strictEqual(TelosEffect.load, WasmEffect.load);
  });
});

describe("telos-js/effect (default entry)", () => {
  it.effect("runs on an instance from layerDefault", () =>
    Effect.gen(function* () {
      const telos = yield* TelosEffect.TelosWasm;
      const program = yield* TelosEffect.load(APPROVAL);
      assert.instanceOf(program, Wasm.Program);
      assert.strictEqual(telos.stats().programs, 1);
      const answer = yield* TelosEffect.run(program, "ticket_review", ["ship it"], {
        Approval: { Wait: () => Effect.succeed(true) },
      });
      assert.strictEqual(Telos.formatValue(answer), "((100, 101), true)");
      // runWith also takes a bare capability list.
      const viaList = yield* TelosEffect.runWith(
        program,
        "ticket_review",
        ["ship it"],
        ["Approval"],
        () => Effect.succeed(true),
      );
      assert.strictEqual(Telos.formatValue(viaList), "((100, 101), true)");
      const rejected = yield* Effect.exit(TelosEffect.load(ILL_TYPED));
      assert.isTrue(Exit.isFailure(rejected));
    }).pipe(Effect.scoped, Effect.provide(TelosEffect.layerDefault)),
  );
});

describe("telos-js/check (default entry)", () => {
  it.effect("reports with the checker's diagnostics", () =>
    Effect.gen(function* () {
      const report = yield* Check.check(ILL_TYPED);
      assert.strictEqual(report.status, "rejected");
      const [first] = report.diagnostics;
      assert.strictEqual(first?.phase, "check");
      assert.strictEqual(first?.code, "type-mismatch");
      assert.strictEqual(
        first && Check.formatDiagnostic(first, "x.telos"),
        "x.telos:1:18: error[type-mismatch]: main returns: expected Int, found String",
      );
      assert.strictEqual((yield* Check.check(APPROVAL)).status, "verified");
    }).pipe(Effect.provide(Check.layerDefault)),
  );

  it.effect("fails with TelosSyntaxError and TelosTypeError", () =>
    Effect.gen(function* () {
      const syntax = yield* Effect.flip(Check.check("fn main( {"));
      assert.strictEqual(syntax._tag, "TelosSyntaxError");
      assert.deepStrictEqual(syntax.loc, { line: 1, col: 11 });
      const typeError = yield* Effect.flip(Check.loadChecked(ILL_TYPED));
      assert.strictEqual(typeError._tag, "TelosTypeError");
      const program = yield* Check.loadChecked(APPROVAL);
      assert.instanceOf(program, Wasm.Program);
    }).pipe(Effect.scoped, Effect.provide(Check.layerDefault)),
  );

  it.effect("telos-check uses the checker", () =>
    Effect.gen(function* () {
      const lines: Array<string> = [];
      const quiet = <A, E>(eff: Effect.Effect<A, E>) =>
        Effect.acquireUseRelease(
          Effect.sync(() => {
            const log = console.log;
            console.log = (...args: Array<unknown>) => void lines.push(args.join(" "));
            return log;
          }),
          () => eff,
          (log) => Effect.sync(() => (console.log = log)),
        );
      assert.strictEqual(yield* quiet(cli([path("examples/atm.telos")])), 0);
      assert.strictEqual(yield* quiet(cli([path("examples/run.js")])), 1);
      assert.isTrue(lines.some((l) => l.endsWith("atm.telos: verified")));
    }),
  );
});

describe("package exports", () => {
  it("map every entry to the Telos runtime", () => {
    const pkg: { exports: Record<string, string> } = JSON.parse(
      readFileSync(new URL("package.json", root), "utf8"),
    );
    assert.deepStrictEqual(pkg.exports, {
      ".": "./src/index.ts",
      "./agent": "./lib/agent/host.ts",
      "./effect": "./src/wasm/effect.ts",
      "./bind": "./src/bind/index.ts",
      "./bind/effect": "./src/bind/effect.ts",
      "./check": "./src/wasm/check.ts",
      "./compiled": "./src/compiled.ts",
      "./devtools": "./src/devtools/index.ts",
      "./devtools/browser": "./src/devtools/browser.ts",
      "./devtools/node": "./src/devtools/node.ts",
      "./devtools/register": "./src/devtools/register.ts",
      "./journal": "./src/journal/index.ts",
      "./journal/node": "./src/journal/node.ts",
      "./remote": "./src/remote.ts",
      "./wasm": "./src/wasm/index.ts",
      "./wasm/effect": "./src/wasm/effect.ts",
      "./wasm/node": "./src/wasm/node.ts",
    });
  });

  it("the browser condition has no default module until initTelos", () => {
    const out = execFileSync(
      process.execPath,
      ["--conditions=browser", path("test/fixtures/browser-default.ts")],
      { encoding: "utf8" },
    );
    assert.deepStrictEqual(JSON.parse(out), {
      before: "TelosWasmNotInitialized",
      layer: "TelosWasmUnavailable",
      after: "42",
    });
  });

  it("a browser bundle of the defaults has no fs loader", () => {
    const dir = mkdtempSync(join(tmpdir(), "telos-browser-"));
    try {
      const outfile = join(dir, "bundle.js");
      execFileSync(
        "bun",
        [
          "build",
          path("test/fixtures/browser-entry.ts"),
          "--target=browser",
          `--outfile=${outfile}`,
        ],
        { stdio: ["ignore", "pipe", "inherit"] },
      );
      const bundle = readFileSync(outfile, "utf8");
      for (const marker of [
        "node:fs",
        "readFileSync",
        "telos.wasm",
        // src/wasm/module.node.ts
        "TELOS_WASM",
      ]) {
        assert.notInclude(bundle, marker, `the browser bundle contains ${marker}`);
      }
      assert.include(bundle, "TelosWasmNotInitialized");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
