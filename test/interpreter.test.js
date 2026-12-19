import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, formatValue, TelosError, UNIT } from "telos-js";

const show = (v) => formatValue(v);

const COUNTER = `
effect Counter =
    | Next -> Int

impl counting_from(start: Int) for Counter {
    mut current = start

    Next => {
        let value = current
        current = current + 1
        value
    }
}
`;

const LOGGER = `
effect Logger =
    | Info(message: String) -> Unit
`;

function throwsTelos(fn, kind, pattern) {
  assert.throws(fn, (e) => {
    assert.ok(e instanceof TelosError, `expected TelosError, got ${e}`);
    assert.equal(e.kind, kind);
    assert.match(e.message, pattern);
    return true;
  });
}

/** `load` rejects the program in the checker, before any code runs. */
function rejectedAtLoad(source, pattern) {
  assert.throws(() => load(source), (e) => {
    assert.ok(e instanceof TelosError, `expected TelosError, got ${e}`);
    assert.equal(e.kind, "syntax");
    assert.equal(e.phase, "check");
    assert.match(e.message, pattern);
    return true;
  });
}

// --- spec examples ----------------------------------------------------------

test("§1 complete script: main() returns ((10, 11), (12, 13))", () => {
  const program = load(readFileSync(new URL("../examples/approval.telos", import.meta.url), "utf8"));
  assert.equal(show(program.call("main")), "((10, 11), (12, 13))");
  // Calling main again installs a fresh counter.
  assert.equal(show(program.call("main")), "((10, 11), (12, 13))");
});

test("§2.1 block with let bindings inside and outside an installation yields 21", () => {
  const program = load(`${COUNTER}
fn result() -> Int {
    let result = {
        let start = 10
        {
            let first = Counter.Next
            first + Counter.Next
        } given counting_from(start)
    }
    result
}
`);
  assert.equal(program.call("result"), 21n);
});

test("§6.1 nested installations and scoped references", () => {
  const program = load(`${COUNTER}
fn sample() -> (Int, (Int, Int, Int), Int) {
    {
        let a = Counter.Next
        let middle = (Counter.Next, first.Next, second.Next) given counting_from(50) as second
        (a, middle, Counter.Next)
    } given counting_from(10) as first
}
`);
  assert.equal(show(program.call("sample")), "(10, (50, 11, 51), 12)");
});

test("§10.8.3 explicit resume returns to the handler", () => {
  const program = load(`
effect Choose =
    | Value -> Int

impl add_one() for Choose {
    Value, resume => {
        let answer = resume(10)
        answer + 1
    }
}

fn main() -> Int {
    Choose.Value * 2 given add_one
}
`);
  assert.equal(program.call("main"), 21n);
});

test("§7 fixed(value) resumes once per request", () => {
  const program = load(`${COUNTER}
impl fixed(value: Int) for Counter {
    Next, resume => {
        resume(value)
    }
}

fn main() -> (Int, Int) {
    (Counter.Next, Counter.Next) given fixed(7)
}
`);
  assert.equal(show(program.call("main")), "(7, 7)");
});

// --- one-shot continuations in scripts ---------------------------------------

test("a script continuation that is resumed twice is rejected at load (§7)", () => {
  rejectedAtLoad(`${COUNTER}
impl twice() for Counter {
    Next, resume => {
        let a = resume(1)
        let b = resume(2)
        a + b
    }
}

fn main() -> Int {
    Counter.Next given twice()
}
`, /one-shot continuation `resume` again/);
});

test("a clause that does not resume discards the rest of the body", () => {
  const program = load(`${COUNTER}${LOGGER}
impl stop() for Counter {
    Next, resume => {
        0
    }
}

fn main() -> Int requires Logger {
    {
        Logger.Info("before")
        let n = Counter.Next
        Logger.Info("after")
        n + 100
    } given stop
}
`);
  const log = [];
  let s = program.start("main", [], { capabilities: ["Logger"] });
  while (s.status === "suspended") {
    log.push(s.request.args[0]);
    s = s.resume(UNIT);
  }
  assert.deepEqual(log, ["before"]);
  assert.equal(s.value, 0n);
});

// --- direct calls and delayed work -------------------------------------------

function drive(program, name, args = [], answers = () => UNIT) {
  const log = [];
  let s = program.start(name, args, { capabilities: ["Logger"] });
  while (s.status === "suspended") {
    log.push(s.request.args.map(show).join(", "));
    s = s.resume(answers(s.request));
  }
  return { log, value: s.value };
}

test("a call runs now; a callback can repeat it", () => {
  const program = load(`${LOGGER}
fn step(label: String) { Logger.Info(label) }
fn flow() -> Int {
    step("now")
    let work = fn() { step("work") }
    Logger.Info("constructed")
    work()
    work()
    1
}
`);
  const { log, value } = drive(program, "flow");
  assert.deepEqual(log, ['"now"', '"constructed"', '"work"', '"work"']);
  assert.equal(value, 1n);
});

test("partial application stores supplied arguments; invocation runs the body", () => {
  const program = load(`${COUNTER}
fn tag(n, offset) { (n, Counter.Next + offset) }
fn main() {
    {
        let work = tag(Counter.Next, _)
        (work(0), work(0))
    } given counting_from(0)
}
`);
  assert.equal(show(program.call("main")), "((0, 1), (0, 2))");
});

test("a returned closure uses the invocation site's default", () => {
  const program = load(`${COUNTER}
fn draw() -> Int requires Counter { Counter.Next }
fn later() requires {} { fn() { draw() } }
fn main() {
    let work = later() given counting_from(1)
    (work() given counting_from(10), work() given counting_from(20), draw() given counting_from(1))
}
`);
  assert.deepEqual(program.signature("later").requirements, []);
  assert.equal(show(program.call("main")), "(10, 20, 1)");
});

test("stored answers never repeat an operation", () => {
  const program = load(`${COUNTER}
fn main() {
    {
        let once = Counter.Next
        (once, once, Counter.Next)
    } given counting_from(5)
}
`);
  assert.equal(show(program.call("main")), "(5, 5, 6)");
});

test("closures share a mutable location", () => {
  const program = load(`
fn main() -> Int {
    mut total = 1
    let bump = fn() { total = total * 3 }
    bump()
    bump()
    total
}
`);
  assert.equal(program.call("main"), 9n);
});

// --- host boundary -----------------------------------------------------------

const HOSTED = `${COUNTER}
effect Approval =
    | Wait(text: String) -> Bool

fn review(text: String) -> (Int, Bool) requires Approval {
    {
        let n = Counter.Next
        let ok = Approval.Wait(text)
        if ok { (n, true) } else { (0 - n, false) }
    } given counting_from(1)
}
`;

test("host handles one operation through a one-shot token", () => {
  const program = load(HOSTED);
  const s = program.start("review", ["draft"], { capabilities: ["Approval"] });
  assert.equal(s.status, "suspended");
  assert.deepEqual({ ...s.request, args: [...s.request.args] }, { effect: "Approval", op: "Wait", args: ["draft"] });
  const done = s.resume(false);
  assert.equal(done.status, "done");
  assert.equal(show(done.value), "(-1, false)");
  throwsTelos(() => s.resume(true), "host", /already resumed/);
  throwsTelos(() => s.cancel(), "host", /already resumed/);
});

test("cancelling consumes the token; a late completion is rejected", () => {
  const program = load(HOSTED);
  const s = program.start("review", ["draft"], { capabilities: ["Approval"] });
  assert.equal(s.cancel().status, "cancelled");
  throwsTelos(() => s.resume(true), "host", /already cancelled/);
});

test("host answers are checked against the declared answer type", () => {
  const program = load(HOSTED);
  const s = program.start("review", ["draft"], { capabilities: ["Approval"] });
  throwsTelos(() => s.resume("yes"), "host", /Expected Bool/);
});

test("missing capabilities are rejected before any script code runs", () => {
  const program = load(HOSTED);
  throwsTelos(() => program.start("review", ["draft"]), "host", /requires Approval/);
});

test("entry kinds: call() for eager entries, start()/run() for workflows", () => {
  const program = load(HOSTED);
  throwsTelos(() => program.call("review", "x"), "host", /requires host capabilities/);
  throwsTelos(() => program.start("pair_does_not_exist"), "host", /No function/);
  throwsTelos(() => program.start("review", [1]), "host", /Expected String/);
  assert.deepEqual(program.signature("review"), {
    name: "review", params: ["text"], workflow: true, requirements: ["Approval"],
  });
});

test("run() drives the workflow with async host functions", async () => {
  const program = load(HOSTED);
  const seen = [];
  const value = await program.run("review", ["publish"], {
    Approval: {
      Wait: async (text) => {
        seen.push(text);
        return true;
      },
    },
  });
  assert.deepEqual(seen, ["publish"]);
  assert.equal(show(value), "(1, true)");
});

// --- negative cases --------------------------------------------------------------

test("explicit rows bound inferred dependencies, including recursive calls", () => {
  const p=load(`${COUNTER}${LOGGER}
fn a(n) { if n == 0 { Counter.Next } else { b(n - 1) } }
fn b(n) { a(n) }
fn c() requires { Logger, Counter } { b(3) }
fn main() requires {} { b(3) given counting_from(4) }
`);
  assert.deepEqual(p.signature("b").requirements, ["Counter"]);
  assert.deepEqual(p.signature("c").requirements, ["Logger","Counter"]);
  assert.equal(p.call("main"),4n);
  rejectedAtLoad(`${COUNTER}
fn bad() -> Int requires {} { Counter.Next }
`, /requires Counter/);
});

test("answers are not callable", () => {
  rejectedAtLoad(`${COUNTER}
fn main() { Counter.Next() given counting_from(0) }
`, /Int is not callable/);
});

test("an installation reference cannot escape its scope (§6.3)", () => {
  rejectedAtLoad(`${COUNTER}
fn main() -> Int {
    let escaped = fn() { c.Next } given counting_from(0) as c
    escaped() given counting_from(5)
}
`, /valid only inside its installation/);
});

test("a handler without a clause for an operation it is installed for is rejected", () => {
  rejectedAtLoad(`
effect Two =
    | A -> Int
    | B -> Int

impl only_a() for Two {
    A => 1
}

fn main() -> Int {
    Two.A + Two.B given only_a()
}
`, /impl only_a has no clause for Two.B/);
});

test("clauses match arguments in source order", () => {
  const program = load(`
effect Directory =
    | Find(id: Int) -> String

impl mock_directory() for Directory {
    Find(42) => "alice"
    Find(_) => "nobody"
}

fn main() -> (String, String) {
    (Directory.Find(42), Directory.Find(7)) given mock_directory
}
`);
  assert.equal(show(program.call("main")), '("alice", "nobody")');
});

test("unsupported or unspecified syntax is rejected, not guessed", () => {
  throwsTelos(() => load(`fn f() { run g() }`), "syntax", /new line/);
  throwsTelos(() => load(`fn f() { g() {} {} }`), "syntax", /one trailing closure/);
  throwsTelos(() => load(`fn f() { g() { a: 1 } }`), "syntax", /not a record/);
  throwsTelos(() => load(`fn f() { 1 |> g(_, _) }`), "syntax", /one hole/);
  throwsTelos(() => load(`fn f() { 1 <- g(_) }`), "syntax", /immediate holes/);
  throwsTelos(() => load(`fn f() -> Int { let x = 1 2 }`), "syntax", /new line/);
});

test("an ill-typed but well-formed script is rejected when it loads", () => {
  rejectedAtLoad(`fn f() -> Int { 1 + "one" }`, /\+ operand: expected Int, found String/);
  rejectedAtLoad(`effect E = | Get -> Int
fn f(r: Effect<Int, E>) { r }`, /Expected an effect with all its type arguments/);
});

test("Effect.perform forwards composed interfaces and distinct Reader keys", () => {
  const fixture = new URL(
    "../conformance/extensions/cases/generics/effect-parameters.telos",
    import.meta.url,
  );
  const program = load(readFileSync(fixture, "utf8"));
  assert.equal(program.call("composed"), "notes");
  assert.equal(show(program.call("distinct")), '(42, "hello")');
});

test("packed requests recover their answer type only through an operation pattern", () => {
  const cases = new URL("../conformance/extensions/cases/descriptions/", import.meta.url);
  const program = load(readFileSync(new URL("packed.telos", cases), "utf8"));
  assert.equal(show(program.call("main")), '("read notes", "written")');
  rejectedAtLoad(
    readFileSync(new URL("hidden-answer.telos", cases), "utf8"),
    /answer type is hidden/,
  );
});

test("a named requirement retains its caller's instance under a nested given", () => {
  const p = load(`${COUNTER}
    fn sample() requires c: Counter {
        (c.Next, Counter.Next, c.Next) given counting_from(10)
    }
    fn main() { sample() given counting_from(1) }
  `);
  assert.equal(show(p.call("main")), "(1, 10, 2)");
});

test("a lowercase operation on a named host receiver bypasses a nested default", () => {
  const program = load(`
    effect Database = get(key: String) -> String
    impl local() for Database { get(key) => "local" }
    fn read() -> String requires db: Database { db.get("key") given local() }
  `);
  const step = program.start("read", [], { capabilities: ["Database"] });
  assert.equal(step.status, "suspended");
  assert.equal(step.request.op, "get");
  assert.deepEqual([...step.request.args], ["key"]);
  assert.equal(step.resume("host").value, "host");
});

test("record labels select the same field for a pattern, projection and spelling", () => {
  const p = load(`
    fn first<k, T, R>(r: { [k]: T, ..R }) {
        let { [k]: value, ..rest } = r
        (k, value, r[k], rest)
    }
    fn main() { first({ name: "Justin", age: 32 }) }
  `);
  assert.equal(show(p.call("main")), '("age", 32, 32, { name: "Justin" })');
});

test("member labels inspect tags and operations without a host capability", () => {
  const p = load(`
    type Change = | Created | Renamed(String)
    effect Storage = | read(key: String) -> String | clear -> Unit
    fn tag(change: Change) { match change { [k] => k } }
    fn operation(description: Effect<Storage>) requires {} {
        match description { [k] as request => k }
    }
    fn main() { (tag(Renamed("new")), operation(describe Storage.read("x"))) }
  `);
  assert.equal(show(p.call("main")), '("Renamed", "read")');
});

test("structural rows derive a union codec and reconstruct typed tags", () => {
  const p = load(`
type Event = | Created | Renamed(String)
effect Codec<T> =
    | encode(value: T) -> (String, String)
    | decode(tag: String, body: String) -> T?
impl Codec<Never> {
    encode(x) => ("", "")
    decode(tag, body) => None
}
impl Codec<Unit> {
    encode(x) => ("", "")
    decode(tag, body) => Some(())
}
impl Codec<String> {
    encode(x) => ("", x)
    decode(tag, body) => Some(body)
}
impl<k,T,R> Codec<{ [k](T), ..R }> requires { payload: Codec<T>, rest: Codec<R> } {
    encode(x) => match x {
        [k](v) => match payload.encode(v) { (_, body) => (k, body) }
        ..other => rest.encode(other)
    }
    decode(tag, body) => if tag == k {
        match payload.decode("", body) {
            Some(v) => Some([k](v))
            None => None
        }
    } else { rest.decode(tag, body) }
}
fn roundtrip(x: Event) -> Event? requires codec: Codec<Event> {
    match codec.encode(x) { (tag, body) => codec.decode(tag, body) }
}
fn main() { (roundtrip(Created), roundtrip(Renamed("new"))) }
  `);
  assert.equal(show(p.call("main")), '(Some(Created), Some(Renamed("new")))');
});
