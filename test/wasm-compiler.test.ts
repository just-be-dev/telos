// The module that compiles to JavaScript (scripts/build-wasm.sh compiler: target/wasm/telos-compiler.wasm, or
// $TELOS_COMPILER_WASM), which the site ships. What its JavaScript does is checked for `telos compile --js`
// (blood/tools/check_js.py), so here it only has to be the same.
import { assert, describe, it } from "@effect/vitest";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { afterAll } from "vitest";
import { compiled } from "telos-js/compiled";
import { TelosWasm, TelosWasmError, Tuple } from "telos-js/wasm";
import { readWasm } from "telos-js/wasm/node";
import { TELOS } from "../scripts/telos-command.ts";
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
    for (const metered of [false, true]) {
      const out = join(folder, "app.js");
      const flags = metered ? ["--metered"] : [];
      execFileSync(TELOS, ["compile", "--js", ...flags, "--out", out, source]);
      const written = readFileSync(out, "utf8");
      const nameless = written.replace(/^artifact: "[0-9a-f]{64}",$/m, 'artifact: "",');
      assert.notStrictEqual(nameless, written);
      assert.isTrue(load(source).compile({ metered }) === nameless);
    }
  });

  it("gives a program that runs, and says where it fails", async () => {
    const program = compiled(await evaluate(load("app.telos").compile()));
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
    const { default: written } = await evaluate(program.compile({ entries: ["half"] }));
    assert.deepStrictEqual(written.functions, ["half"]);
    assert.isBelow(
      program.compile({ entries: ["half"] }).length,
      program.compile({ entries: ["sorted"] }).length,
    );
    assert.throws(() => program.compile({ entries: ["nope"] }), /No function named nope/);
    assert.throws(() => program.entrypoints(["half", "nope"]), /No function named nope/);
    for (const [request, message] of [
      ['{"program":1,"metered":1}', "metered must be a boolean"],
      ['{"program":1,"entries":"half"}', "entries must be an array of strings"],
      ['{"program":99}', "No program 99"],
    ] as const) {
      const fresh = TelosWasm.instantiateSync(COMPILER);
      fresh.load("fn half() { 1 }");
      assert.include(fresh.raw("compile", request), message);
      assert.include(fresh.raw("entrypoints", request), message);
    }
  });

  it("writes a module for each entry, with what they share in one", async () => {
    const program = load("app.telos");
    const { shared, modules } = program.entrypoints(["half", "main", "sorted"]);
    assert.deepStrictEqual(Object.keys(modules).toSorted(), ["half", "main", "sorted"]);
    // Only `sorted` needs the library.
    assert.include(modules["sorted"], "function sort");
    assert.notInclude(shared, "function sort");
    writeFileSync(join(folder, "shared.telos.js"), shared);
    for (const [name, text] of Object.entries(modules))
      writeFileSync(join(folder, `${name}.telos.js`), text);
    writeFileSync(join(folder, "package.json"), `{ "type": "module" }`);

    const from = (name: string) =>
      import(/* @vite-ignore */ pathToFileURL(join(folder, `${name}.telos.js`)).href);
    const whole = compiled(await from("shared"));
    assert.throws(() => whole.call("half", 5n), /half/);
    await from("half");
    assert.strictEqual(whole.call("half", 5n), 2n);
    // Places are still those of the source.
    try {
      whole.call("half", 0n);
      assert.fail("10 / 0 has an answer");
    } catch (error) {
      if (!(error instanceof TelosWasmError)) throw error;
      assert.deepStrictEqual(error.loc, { line: 7, col: 8 });
    }
    await from("main");
    await from("sorted");
    assert.strictEqual(await whole.run("main", [], { Ask: { Name: () => "Ada" } }), "Hello, Ada!");
    assert.deepStrictEqual(whole.call("sorted"), [1n, 2n, 3n]);
  });

  it("counts edits and steps for all of them in the module they share", async () => {
    // Only `kept` uses `copied`, which ends the right to edit the rows that it copies.
    const program = telos.load(`fn kept(n: Int) {
    mut rows = [[n]]
    let copy = copied(rows)
    rows[0] = [n, n]
    (rows, copy)
}

fn copied(rows: List<List<Int>>) {
    mut out = [[0]]
    for row in rows {
        out = [..out, row]
    }
    out
}

fn other(n: Int) {
    n
}
`);
    for (const metered of [false, true]) {
      const { shared, modules } = program.entrypoints(["kept", "other"], { metered });
      const work = mkdtempSync(join(folder, "counts-"));
      writeFileSync(join(work, "shared.telos.js"), shared);
      writeFileSync(join(work, "kept.telos.js"), modules["kept"] ?? "");
      const from = (name: string) =>
        import(/* @vite-ignore */ pathToFileURL(join(work, `${name}.telos.js`)).href);
      const whole = compiled(await from("shared"));
      await from("kept");
      const answer = whole.call("kept", 5n);
      assert.deepStrictEqual(answer instanceof Tuple ? answer.items : [], [
        [[5n, 5n]],
        [[0n], [5n]],
      ]);
    }
  });

  it("checks as the full module does, and has nothing to run a program with", () => {
    assert.isTrue(telos.compilerOnly);
    assert.isFalse(telos.runtimeOnly);
    assert.throws(() => telos.load("fn main() { 1 + true }"), TelosWasmError);
    const program = telos.load("fn main() { 1 }");
    assert.deepStrictEqual(program.signature("main").requirements, []);
    assert.lengthOf(program.contract().entries, 1);
    assert.throws(() => program.call("main"), /only compiles.*Program#compile/);
    assert.throws(() => program.start("main"), /only compiles/);
    assert.throws(() => telos.loadArtifact(new Uint8Array(8)), /only compiles/);
  });

  it("draws an error as the command does on a terminal", () => {
    const sources = [{ name: "app.telos", text: "fn main() {\n    1 + true\n}\n" }];
    const at = { start: 20, end: 24 };
    const found = { severity: "error", code: "type-mismatch", message: "Expected Int, found Bool" };
    const colorless = { width: 60, color: false, unicode: false };
    assert.strictEqual(
      telos.draw({ ...found, origin: "app.telos", span: at, related: [] }, sources, colorless),
      [
        "Error: type-mismatch",
        "",
        "  x Expected Int, found Bool",
        "   ,-[app.telos:2:9]",
        " 1 | fn main() {",
        " 2 |     1 + true",
        "   :         ^^^^",
        " 3 | }",
        "   `----",
        "",
      ].join("\n"),
    );
    // A place in the standard library, whose source the module has.
    assert.include(
      telos.draw({ ...found, origin: "std/list.telos", span: at, related: [] }, [], {}),
      "[std/list.telos:1:21]",
    );
  });

  it("survives a drawing request that makes no sense", () => {
    const text = '"é😀"\r\n\u0000';
    for (const width of [0, 1, 7, 4_294_967_295]) {
      for (const [start, end] of [
        [0, 0],
        [2, 5],
        [9, 3],
        [12, 4_294_967_295],
      ] as const) {
        const span = { start, end };
        const related = [{ span, message: "here" }, { message: "nowhere" }];
        const fresh = TelosWasm.instantiateSync(COMPILER);
        const drawn = fresh.draw(
          { severity: "what", code: "", message: "", span, related, help: { message: "" } },
          [{ name: "", text }],
          { width },
        );
        assert.isString(drawn);
      }
    }
    for (const [request, message] of [
      ["{}", "diagnostic must be an object"],
      ['{"sources":1}', "sources must be an array"],
      ['{"diagnostic":{"severity":"error","code":"a","message":"b"},"width":-1}', "width must be"],
    ] as const) {
      assert.include(TelosWasm.instantiateSync(COMPILER).raw("draw", request), message);
    }
  });

  it("frees the programs it compiled", () => {
    const fresh = TelosWasm.instantiateSync(COMPILER);
    const program = fresh.load("fn main() { 1 }");
    program.compile();
    program.dispose();
    assert.deepStrictEqual(fresh.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("is the only one that writes JavaScript", () => {
    const full = TelosWasm.instantiateSync(readWasm(process.env["TELOS_WASM"]));
    assert.isFalse(full.compilerOnly || full.supports("compile"));
    assert.throws(() => full.load("fn main() { 1 }").compile(), /build:wasm:compiler/);
    assert.throws(() => full.load("fn main() { 1 }").entrypoints(["main"]), /build:wasm:compiler/);
    assert.isFalse(full.supports("draw"));
    assert.throws(
      () => full.draw({ severity: "error", code: "a", message: "b", related: [] }, []),
      /build:wasm:compiler/,
    );
  });
});
