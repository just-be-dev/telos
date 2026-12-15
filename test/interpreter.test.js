import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, formatValue, TelosError, UNIT } from "telos-js/reference";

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
        } with counting_from(start)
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
        let middle = (Counter.Next, first.Next, second.Next) with counting_from(50) as second
        (a, middle, Counter.Next)
    } with counting_from(10) as first
}
`);
  assert.equal(show(program.call("sample")), "(10, (50, 11, 51), 12)");
});

test("§10.8.3 explicit resume returns to the handler", () => {
  const program = load(`
effect Choose =
    | Value -> Int

impl add_one() for Choose {
    Value with resume => {
        let answer = resume(10)
        answer + 1
    }
}

fn main() -> Int {
    Choose.Value * 2 with add_one
}
`);
  assert.equal(program.call("main"), 21n);
});

test("§7 fixed(value) resumes once per request", () => {
  const program = load(`${COUNTER}
impl fixed(value: Int) for Counter {
    Next with resume => {
        resume(value)
    }
}

fn main() -> (Int, Int) {
    (Counter.Next, Counter.Next) with fixed(7)
}
`);
  assert.equal(show(program.call("main")), "(7, 7)");
});

// --- one-shot continuations in scripts ---------------------------------------

test("a script continuation rejects a second resume", () => {
  const program = load(`${COUNTER}
impl twice() for Counter {
    Next with resume => {
        let a = resume(1)
        let b = resume(2)
        a + b
    }
}

fn main() -> Int {
    Counter.Next with twice()
}
`);
  throwsTelos(() => program.call("main"), "runtime", /already resumed/);
});

test("a clause that does not resume discards the rest of the body", () => {
  const program = load(`${COUNTER}${LOGGER}
impl stop() for Counter {
    Next with resume => {
        0
    }
}

fn main() -> Int requires Logger {
    {
        Logger.Info("before")
        let n = Counter.Next
        Logger.Info("after")
        n + 100
    } with stop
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
    } with counting_from(0)
}
`);
  assert.equal(show(program.call("main")), "((0, 1), (0, 2))");
});

test("a returned closure uses the invocation site's default", () => {
  const program = load(`${COUNTER}
fn draw() -> Int requires Counter { Counter.Next }
fn later() requires {} { fn() { draw() } }
fn main() {
    let work = later() with counting_from(1)
    (work() with counting_from(10), work() with counting_from(20), draw() with counting_from(1))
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
    } with counting_from(5)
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
    } with counting_from(1)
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
fn c() requires Logger | Counter { b(3) }
fn main() requires {} { b(3) with counting_from(4) }
`);
  assert.deepEqual(p.signature("b").requirements, ["Counter"]);
  assert.deepEqual(p.signature("c").requirements, ["Logger","Counter"]);
  assert.equal(p.call("main"),4n);
  throwsTelos(()=>load(`${COUNTER}
fn bad() -> Int requires {} { Counter.Next }
`),"runtime",/requires Counter/);
});

test("answers are not callable", () => {
  const program = load(`${COUNTER}
fn main() { Counter.Next() with counting_from(0) }
`);
  throwsTelos(() => program.call("main"), "runtime", /not callable/);
});

test("an installation reference cannot be used after its scope ends", () => {
  const program = load(`${COUNTER}
fn main() -> Int {
    let escaped = fn() { c.Next } with counting_from(0) as c
    escaped() with counting_from(5)
}
`);
  throwsTelos(() => program.call("main"), "runtime", /no longer active/);
});

test("a handler without a clause for the operation fails at the request", () => {
  const program = load(`
effect Two =
    | A -> Int
    | B -> Int

impl only_a() for Two {
    A => 1
}

fn main() -> Int {
    Two.A + Two.B with only_a()
}
`);
  throwsTelos(() => program.call("main"), "runtime", /no clause for Two.B/);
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
    (Directory.Find(42), Directory.Find(7)) with mock_directory
}
`);
  assert.equal(show(program.call("main")), '("alice", "nobody")');
});

test("unsupported or unspecified syntax is rejected, not guessed", () => {
  throwsTelos(() => load(`fn f() -> String { "Rolled {n}" }`), "syntax", /interpolation/);
  throwsTelos(() => load(`fn f() -> Effect<Int, E> { g() }`), "syntax", /requires/);
  throwsTelos(() => load(`fn f() { run g() }`), "syntax", /new line/);
  throwsTelos(() => load(`fn f() { g() {} }`), "syntax", /new line/);
  throwsTelos(() => load(`fn f() { g()? }`), "syntax", /absence suffix/);
  throwsTelos(() => load(`fn f() { 1 |> g(_, _) }`), "syntax", /one hole/);
  throwsTelos(() => load(`fn f() { 1 <- g(_) }`), "syntax", /immediate holes/);
  throwsTelos(() => load(`type User = { id: Int }`), "syntax", /Type declarations/);
  throwsTelos(() => load(`fn f() -> Int { let x = 1 2 }`), "syntax", /new line/);
});

test("no type checking: an ill-typed but well-formed script fails only at run time", () => {
  // A checker would reject this at load time; the prototype only notices
  // when the addition executes.
  const program = load(`fn f() -> Int { 1 + "one" }`);
  throwsTelos(() => program.call("f"), "runtime", /expects Int operands/);
});
