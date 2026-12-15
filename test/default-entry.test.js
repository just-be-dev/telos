// Plain JavaScript importing the package by name, as a host would: the default
// entry ("telos-js") runs the Rust runtime in Wasm. See test/default-entry.test.ts for the Effect and
// checker entries and the browser condition.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { TelosWasmError, formatValue, load, sharedTelosWasm } from "telos-js";
import { Program as WasmProgram } from "telos-js/wasm";
import { load as loadByPath } from "../src/index.js";

const APPROVAL = readFileSync(new URL("../examples/approval.telos", import.meta.url), "utf8");
const ILL_TYPED = 'fn main() -> Int { "not an int" }';

test("telos-js loads into the shared Rust Wasm instance", () => {
  const before = sharedTelosWasm().stats().programs;
  const program = load(APPROVAL);
  assert.ok(program instanceof WasmProgram);
  assert.equal(sharedTelosWasm().stats().programs, before + 1);
  assert.equal(formatValue(program.call("main")), "((10, 11), (12, 13))");
});

test("telos-js checks on load", () => {
  assert.throws(() => load(ILL_TYPED), (e) => e instanceof TelosWasmError && e.phase === "check");
});

test("src/index.js (by path) is the same default entry", () => {
  assert.equal(loadByPath, load);
});
