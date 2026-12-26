// Value behaviour of scripts (blocks, installations, resumption, closures, clause
// matching, labels) is tested in Telos: test/lang/core.telos (`mise run std:test core`).
// This file keeps what only the host API shows.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, formatValue } from "telos-js";

const show = (v) => formatValue(v);

test("§1 complete script: main() returns ((10, 11), (12, 13))", () => {
  const program = load(readFileSync(new URL("../examples/approval.telos", import.meta.url), "utf8"));
  assert.equal(show(program.call("main")), "((10, 11), (12, 13))");
  // Calling main again installs a fresh counter.
  assert.equal(show(program.call("main")), "((10, 11), (12, 13))");
});

test("a returned closure's declared empty row is its signature's requirements", () => {
  const program = load(`
effect Counter = | Next -> Int
fn draw() -> Int requires Counter { Counter.Next }
fn later() requires {} { fn { draw() } }
`);
  assert.deepEqual(program.signature("later").requirements, []);
});

test("a lowercase operation on a named host receiver bypasses a nested default", () => {
  const program = load(`
    effect Database = get(key: String) -> String
    impl Local for Database { get(key) => "local" }
    fn read() -> String requires db: Database { db.get("key") given Local }
  `);
  const step = program.start("read", [], { capabilities: ["Database"] });
  assert.equal(step.status, "suspended");
  assert.equal(step.request.op, "get");
  assert.deepEqual([...step.request.args], ["key"]);
  assert.equal(step.resume("host").value, "host");
});
