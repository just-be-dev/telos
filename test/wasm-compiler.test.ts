// The module that compiles to JavaScript (scripts/build-wasm.sh compiler: target/wasm/telos-compiler.wasm, or
// $TELOS_COMPILER_WASM), which the site ships. What its JavaScript does is checked for `telos compile --js`
// (blood/tools/check_js.py), so here it only has to be the same.
import { assert, describe, it } from "@effect/vitest";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll } from "vitest";
import { compiled } from "telos-js/compiled";
import { TelosWasm, TelosWasmError } from "telos-js/wasm";
import { readWasm } from "telos-js/wasm/node";
import { COMPILER, evaluate } from "./support/compiler.ts";

const SOURCE = `import std/list {sort}

effect Ask =
    | Name -> String

fn half(n: Int) -> Int {
    10 / n
}

fn sorted() {
    sort([3, 1, 2])
}

fn main() -> String requires Ask {
    let name = Ask.Name
    "Hello, {name}!"
}
`;

const telos = TelosWasm.instantiateSync(COMPILER);
const load = (name: string) =>
  telos.loadModulesSync(name, {
    resolve: ({ specifier }) => specifier,
    load: () => ({ origin: name, text: SOURCE }),
  });

const folder = mkdtempSync(join(tmpdir(), "telos-compiler-"));
afterAll(() => rmSync(folder, { recursive: true }));

describe("the module that compiles to JavaScript", () => {
  it("writes what `telos compile --js` writes, except which artifact it is", () => {
    const source = join(folder, "app.telos");
    writeFileSync(source, SOURCE);
    const command = fileURLToPath(new URL("../blood/out/telos", import.meta.url));
    for (const metered of [false, true]) {
      const out = join(folder, "app.js");
      const flags = metered ? ["--metered"] : [];
      execFileSync(command, ["compile", "--js", ...flags, "--out", out, source]);
      const written = readFileSync(out, "utf8");
      const nameless = written.replace(/^artifact: "[0-9a-f]{64}",$/m, 'artifact: "",');
      assert.notStrictEqual(nameless, written);
      assert.isTrue(load(source).javascript({ metered }) === nameless);
    }
  });

  it("gives a program that runs, and says where it fails", async () => {
    const program = compiled(await evaluate(load("app.telos").javascript()));
    assert.strictEqual(
      await program.run("main", [], { Ask: { Name: () => "Ada" } }),
      "Hello, Ada!",
    );
    assert.deepStrictEqual(program.call("sorted"), [1n, 2n, 3n]);
    try {
      program.call("half", 0n);
      assert.fail("10 / 0 has an answer");
    } catch (error) {
      if (!(error instanceof TelosWasmError)) throw error;
      assert.deepInclude(error, { code: "division-by-zero", origin: "app.telos" });
      assert.deepStrictEqual(error.loc, { line: 7, col: 8 });
    }
  });

  it("writes only the entries that are asked for", async () => {
    const program = load("app.telos");
    const { default: written } = await evaluate(program.javascript({ entries: ["half"] }));
    assert.deepStrictEqual(written.functions, ["half"]);
    assert.isBelow(
      program.javascript({ entries: ["half"] }).length,
      program.javascript({ entries: ["sorted"] }).length,
    );
    assert.throws(() => program.javascript({ entries: ["nope"] }), /No function named nope/);
    for (const [request, message] of [
      ['{"program":1,"metered":1}', "metered must be a boolean"],
      ['{"program":1,"entries":"half"}', "entries must be an array of strings"],
      ['{"program":99}', "No program 99"],
    ] as const) {
      const fresh = TelosWasm.instantiateSync(COMPILER);
      fresh.load("fn half() { 1 }");
      assert.include(fresh.raw("javascript", request), message);
    }
  });

  it("checks as the full module does, and has nothing to run a program with", () => {
    assert.isTrue(telos.compilerOnly);
    assert.isFalse(telos.runtimeOnly);
    assert.throws(() => telos.load("fn main() { 1 + true }"), TelosWasmError);
    const program = telos.load("fn main() { 1 }");
    assert.deepStrictEqual(program.signature("main").requirements, []);
    assert.lengthOf(program.contract().entries, 1);
    assert.throws(() => program.call("main"), /only compiles.*javascript/);
    assert.throws(() => program.start("main"), /only compiles/);
    assert.throws(() => telos.loadArtifact(new Uint8Array(8)), /only compiles/);
  });

  it("frees the programs it compiled", () => {
    const fresh = TelosWasm.instantiateSync(COMPILER);
    const program = fresh.load("fn main() { 1 }");
    program.javascript();
    program.dispose();
    assert.deepStrictEqual(fresh.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("is the only one that writes JavaScript", () => {
    const full = TelosWasm.instantiateSync(readWasm(process.env["TELOS_WASM"]));
    assert.isFalse(full.compilerOnly || full.supports("javascript"));
    assert.throws(() => full.load("fn main() { 1 }").javascript(), /build:wasm:compiler/);
  });
});
