// The default entries ("telos-js", "telos-js/effect") run the Telos runtime in Wasm,
// through the package's own name. Also: the browser condition has no file system
// loader, and a browser bundle of the defaults has none either.
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Telos from "telos-js";
import * as TelosEffect from "telos-js/effect";
import * as Wasm from "telos-js/wasm";
import { sharedTelosWasm } from "telos-js/wasm/node";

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
});

describe("telos-js/effect (default entry)", () => {
  it.effect("runs on an instance from layerDefault", () =>
    Effect.gen(function* () {
      const telos = yield* TelosEffect.TelosWasm;
      assert.notStrictEqual(telos, sharedTelosWasm());
      const program = yield* TelosEffect.load(APPROVAL);
      assert.instanceOf(program, Wasm.Program);
      assert.strictEqual(telos.stats().programs, 1);
      // runWith also takes a bare capability list.
      const viaList = yield* TelosEffect.runWith(
        program,
        "ticket_review",
        ["ship it"],
        ["Approval"],
        () => Effect.succeed(true),
      );
      assert.strictEqual(Telos.formatValue(viaList), "((100, 101), true)");
    }).pipe(Effect.scoped, Effect.provide(TelosEffect.layerDefault)),
  );
});

describe("package exports", () => {
  it("lead to files that are there", () => {
    const pkg: { exports: Record<string, string> } = JSON.parse(
      readFileSync(new URL("package.json", root), "utf8"),
    );
    for (const file of Object.values(pkg.exports)) {
      assert.isTrue(existsSync(new URL(file, root)), file);
    }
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
