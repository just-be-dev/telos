// Plain JavaScript importing the package by name, as a host would: the default
// entry ("telos-js") runs the Rust runtime in Wasm, not the TypeScript reference
// ("telos-js/reference"). See test/default-entry.test.ts for the Effect and
// checker entries and the browser condition.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { TelosWasmError, formatValue, load, sharedTelosWasm } from "telos-js";
import * as Reference from "telos-js/reference";
import { Program as WasmProgram } from "telos-js/wasm";
import { load as loadByPath } from "../src/index.js";

const APPROVAL = readFileSync(new URL("../examples/approval.telos", import.meta.url), "utf8");
const ILL_TYPED = 'fn main() -> Int { "not an int" }';

test("telos-js loads into the shared Rust Wasm instance", () => {
  const before = sharedTelosWasm().stats().programs;
  const program = load(APPROVAL);
  assert.ok(program instanceof WasmProgram);
  assert.ok(!(program instanceof Reference.Program));
  assert.equal(sharedTelosWasm().stats().programs, before + 1);
  assert.equal(formatValue(program.call("main")), "((10, 11), (12, 13))");
});

test("telos-js checks on load; the reference does not", () => {
  assert.throws(() => load(ILL_TYPED), (e) => e instanceof TelosWasmError && e.phase === "check");
  assert.ok(Reference.load(ILL_TYPED) instanceof Reference.Program);
});

test("src/index.js (by path) is the same default entry", () => {
  assert.equal(loadByPath, load);
});
