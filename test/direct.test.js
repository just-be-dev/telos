// The values these programs produce are tested in Telos: test/lang/calls.telos
// (`mise run std:test calls`). This file keeps requirement signatures, the host
// boundary (start, capabilities, suspension) and rejections.
import { test } from "node:test";
import assert from "node:assert/strict";
import { load, UNIT } from "telos-js";

const counter = `
effect Counter = | Next -> Int
impl Count(n) for Counter {
    mut i = n
    Next => {
        let value = i
        i = i + 1
        value
    }
}
fn next() -> Int { Counter.Next }
fn pair() { (next(), next()) }
`;

test("the row follows invoked functions, not saved functions or their result annotations", () => {
  const p = load(`${counter}
fn save() -> _ requires _ { pair }
fn draw() -> (Int, Int) { save()() }
fn main() {
    let f = save()
    (next(), f() given Count(8), next()) given Count(1)
}
`);
  assert.deepEqual(p.signature("save").requirements, []);
  assert.deepEqual(p.signature("draw").requirements, ["Counter"]);
  assert.deepEqual(p.start("main"), { status: "done", value: p.call("main") });
});

test("two explicit arguments may select distinct instances or alias one", () => {
  const p = load(`${counter}
fn migrate(source: Counter, dest: Counter) {
    (next() given source, next() given dest, source.Next)
}
`);
  assert.deepEqual(p.signature("migrate").requirements, []);
});

test("host prerequisites include configuration, setup and clauses, even before the first action", () => {
  const p = load(`${counter}
effect Log = | Write(Int) -> Unit
effect Seed = | Get -> Int
impl Logged(n) for Counter {
    let seed = Seed.Get
    Next => {
        Log.Write(n)
        seed
    }
}
fn flow() { next() given Logged(next()) }
`);
  // A requirement row is a set: compare its members, not the order they are listed in.
  assert.deepEqual([...p.signature("flow").requirements].sort(), ["Counter", "Log", "Seed"]);
  assert.throws(() => p.start("flow", [], { capabilities: ["Counter", "Seed"] }), /requires Log/);
  let s = p.start("flow", [], { capabilities: ["Counter", "Seed", "Log"] });
  assert.equal(s.request.effect, "Counter");
  s = s.resume(5n);
  assert.equal(s.request.effect, "Seed");
  s = s.resume(8n);
  assert.deepEqual(s.request.args, [5n]);
  assert.equal(s.resume(UNIT).value, 8n);
});

test("payload selections and partial applications retain only explicit receivers", () => {
  const p = load(`
effect Store = | Read(Int) -> Int
fn read() { Store.Read }
fn unhandled() { read()(1) }
`);
  assert.deepEqual(p.signature("unhandled").requirements, ["Store"]);
});

test("given takes a configured implementation, not a closure", () => {
  assert.throws(() => load(`fn f() { 1 given fn { 2 } }`).call("f"), /configured implementation/);
});

test("value pipes: order across suspension; a call of the wrong arity is refused", () => {
  const p = load(`${counter}
fn sub(a, b) { a - b }
fn make() {
    Counter.Next
    sub
}
fn flow() { make()(next(), _) <| next() }
`);
  const s = p.start("flow", [], { capabilities: ["Counter"] });
  assert.equal(s.resume(2n).resume(6n).resume(10n).value, 8n);
  // Piping into a call of the wrong arity is rejected when the program loads.
  assert.throws(
    () => load(`${counter}\nfn make() {\n    Counter.Next\n    fn(a, b) { a - b }\n}\nfn wrong() { 3 |> make() }`),
    /make expects 0 argument\(s\), got 1/,
  );
});

test("a closure pipe requires what the input it wraps requires", () => {
  const p = load(`${counter}
fn twice(body) { (body(), body()) }
fn double(n) { n * 2 }
fn flow() { twice() <- next() |> double }
fn nested() { next() -> twice -> twice }
`);
  assert.deepEqual(p.signature("flow").requirements, ["Counter"]);
  assert.deepEqual(p.signature("nested").requirements, ["Counter"]);
});
