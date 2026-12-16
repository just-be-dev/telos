import { test } from "node:test";
import assert from "node:assert/strict";
import { load, formatValue, UNIT } from "telos-js";

const counter = `
effect Counter = | Next -> Int
impl count(n) for Counter {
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
    (next(), f() given count(8), next()) given count(1)
}
`);
  assert.deepEqual(p.signature("save").requirements, []);
  assert.deepEqual(p.signature("draw").requirements, ["Counter"]);
  assert.deepEqual(p.start("main"), { status: "done", value: p.call("main") });
  assert.equal(formatValue(p.call("main")), "(1, (8, 9), 2)");
});

test("two explicit arguments may select distinct instances or alias one", () => {
  const p = load(`${counter}
fn migrate(source: Counter, dest: Counter) {
    (next() given source, next() given dest, source.Next)
}
fn main() {
    ((migrate(a, b), migrate(b, b), next())
      given count(1) as a)
      given count(10) as b
}
`);
  assert.deepEqual(p.signature("migrate").requirements, []);
  assert.equal(formatValue(p.call("main")), "((1, 10, 2), (11, 12, 13), 3)");
});

test("configuration runs once, setup per installation, rebinding does not reinitialize", () => {
  const p = load(`${counter}
impl wrapped(n) for Counter {
    let seed = Counter.Next
    Next => n + seed + Counter.Next
}
fn main() {
    {
        let c = wrapped(next())
        let f = pair
        (f() given c, (next() given a, next()) given c as a, next())
    } given count(1)
}
`);
  assert.equal(formatValue(p.call("main")), "((6, 7), (12, 13), 8)");
});

test("host prerequisites include configuration, setup and clauses, even before the first action", () => {
  const p = load(`${counter}
effect Log = | Write(Int) -> Unit
effect Seed = | Get -> Int
impl logged(n) for Counter {
    let seed = Seed.Get
    Next => {
        Log.Write(n)
        seed
    }
}
fn flow() { next() given logged(next()) }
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
impl store(n) for Store { Read(x) => n + x }
fn read() { Store.Read }
fn main() {
    {
        let bound = a.Read(_)
        let current = read()
        (bound(1), current(1)) given store(10)
    } given store(5) as a
}
fn unhandled() { read()(1) }
`);
  assert.equal(formatValue(p.call("main")), "(6, 11)");
  assert.deepEqual(p.signature("unhandled").requirements, ["Store"]);
});

test("rebound operations still transfer to their original owner", () => {
  const p = load(`${counter}
impl stop() for Counter { Next, resume => 42 }
fn main() { (1 + (next() given c)) given stop as c }
`);
  assert.equal(p.call("main"), 42n);
  assert.throws(() => load(`fn f() { 1 given fn() { 2 } }`).call("f"), /configured implementation/);
});

test("value pipes: order across suspension, grouping, holes and nested partials", () => {
  const p = load(`${counter}
fn sub(a, b) { a - b }
fn make() {
    Counter.Next
    sub
}
fn apply(f, n) { f(n) }
fn flow() { next() <| make()(next()) }
fn main() {
    mut n = 0
    n = 1 + 2
      |> sub(1)
      <| sub(10)
    (n, 3 |> sub(10, _), 2 <| sub(_, 3), 2 |> (sub(10, _)), 2 <| apply(sub(10, _)))
}
`);
  assert.equal(formatValue(p.call("main")), "(8, 7, -1, 8, 8)");
  const s = p.start("flow", [], { capabilities: ["Counter"] });
  assert.equal(s.resume(2n).resume(6n).resume(10n).value, 8n);
  // Piping into a call of the wrong arity is rejected when the program loads.
  assert.throws(
    () => load(`${counter}\nfn make() {\n    Counter.Next\n    fn(a, b) { a - b }\n}\nfn wrong() { 3 |> make() }`),
    /make expects 0 argument\(s\), got 1/,
  );
});

test("closure pipes wrap the accumulated input only, with inside or outside the retry", () => {
  const p = load(`${counter}
fn twice(body) { (body(), body()) }
fn double(n) { n * 2 }
fn skip(body, n) { n }
fn wrap(n, body) { (n, body()) }
fn flow() { next() |> double <- twice() }
fn nested() { next() -> twice -> twice }
fn ignored() requires {} { next() -> skip(5) }
fn main() {
    (flow() given count(2), (next() given count(2)) -> twice, next() <- wrap(next()) given count(1))
}
`);
  assert.deepEqual(p.signature("flow").requirements, ["Counter"]);
  assert.deepEqual(p.signature("nested").requirements, ["Counter"]);
  assert.equal(p.call("ignored"), 5n);
  assert.equal(formatValue(p.call("main")), "((4, 6), (2, 2), (1, 2))");
});
