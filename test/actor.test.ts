// lib/actor: its own tests, which are written in Telos, on the Wasm module and as compiled JavaScript.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { join } from "node:path";

import { tmpdir } from "node:os";
import { expect, it } from "vitest";
import { compiled } from "telos-js/compiled";
import { formatValue, memoryModules } from "telos-js/wasm";
import { loadTelosWasm } from "telos-js/wasm/node";
import { compileFile } from "telos-js/worker/build";

const suite = fileURLToPath(new URL("../lib/actor/actor_test.telos", import.meta.url));
const library = new URL("../lib/actor/actor.telos", import.meta.url);
const PASSED = 'Ok("15 passed, 0 failed, 0 skipped, 15 total")';

it("passes its own tests", async () => {
  const telos = await loadTelosWasm();
  const modules = { main: readFileSync(suite, "utf8"), actor: readFileSync(library, "utf8") };
  const program = telos.loadModulesSync("main", memoryModules(modules));
  expect(formatValue(program.call("main"))).toBe(PASSED);
  program.dispose();
});

it("passes them as compiled JavaScript", async () => {
  const folder = mkdtempSync(join(tmpdir(), "telos-actor-"));
  try {
    const file = join(folder, "suite.mjs");
    writeFileSync(file, (await compileFile(suite, { entries: ["main"] })).code);
    const program = compiled(await import(pathToFileURL(file).href));
    expect(formatValue(await program.run("main", [], {}))).toBe(PASSED);
  } finally {
    rmSync(folder, { recursive: true });
  }
});
