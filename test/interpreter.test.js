import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, formatValue, TelosError, UNIT } from "../src/index.js";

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
        run counting_from(start) {
            let first = run Counter.Next
            first + (run Counter.Next)
        }
    }
    result
}
`);
  assert.equal(program.call("result"), 21n);
});

test("§6.1 nested installations and scoped references", () => {
  const program = load(`${COUNTER}
fn sample() -> (Int, (Int, Int, Int), Int) {
    run counting_from(10) { first =>
        let a = run Counter.Next
        let middle = {
            run counting_from(50) { second =>
                (run Counter.Next, run first.Next, run second.Next)
            }
        }
        (a, middle, run Counter.Next)
    }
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
    run add_one() {
        (run Choose.Value) * 2
    }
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
    run fixed(7) {
        (run Counter.Next, run Counter.Next)
    }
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
    run twice() {
        run Counter.Next
    }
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

fn main() -> Effect<Int, Logger> {
    run stop() {
        run Logger.Info("before")
        let n = run Counter.Next
        run Logger.Info("after")
        n + 100
    }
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

// --- construction versus execution (observable timing) ------------------------

function drive(program, name, args = [], answers = () => UNIT) {
  const log = [];
  let s = program.start(name, args, { capabilities: ["Logger"] });
  while (s.status === "suspended") {
    log.push(s.request.args.map(show).join(", "));
    s = s.resume(answers(s.request));
  }
  return { log, value: s.value };
}

test("constructing a workflow performs nothing; each run executes again", () => {
  const program = load(`${LOGGER}
fn step(label: String) -> Effect<(), Logger> {
    run Logger.Info(label)
}

fn flow() -> Effect<Int, Logger> {
    let work = step("work")
    run Logger.Info("constructed")
    run work
    run work
    1
}
`);
  const { log, value } = drive(program, "flow");
  assert.deepEqual(log, ['"constructed"', '"work"', '"work"']);
  assert.equal(value, 1n);
});

test("arguments are evaluated at construction, the body at each execution", () => {
  const program = load(`${COUNTER}
fn tag(n: Int) -> Effect<(Int, Int), Counter> {
    (n, run Counter.Next)
}

fn main() -> ((Int, Int), (Int, Int)) {
    run counting_from(0) {
        let work = tag(run Counter.Next)
        (run work, run work)
    }
}
`);
  assert.equal(show(program.call("main")), "((0, 1), (0, 2))");
});

test("a workflow built under one default runs under each execution site's default", () => {
  const program = load(`${COUNTER}
fn draw() -> Effect<Int, Counter> {
    run Counter.Next
}

fn main() -> (Int, Int, Int) {
    let work = run counting_from(1) {
        let w = draw()
        w
    }
    let a = run counting_from(10) { run work }
    let b = run counting_from(20) { run work }
    let c = run counting_from(1) { run Counter.Next }
    (a, b, c)
}
`);
  // Nothing was drawn while constructing under counting_from(1): a fresh
  // counting_from(1) still answers 1.
  assert.equal(show(program.call("main")), "(10, 20, 1)");
});

test("execution consumes one layer: an effect answering an effect yields it intact", () => {
  const program = load(`${COUNTER}
fn inner() -> Effect<Int, Counter> {
    run Counter.Next
}

fn outer() -> Effect<Effect<Int, Counter>> {
    inner()
}

fn main() -> (Int, Int) {
    run counting_from(5) {
        let once = run outer()
        let first = run once
        (first, run once)
    }
}
`);
  assert.equal(show(program.call("main")), "(5, 6)");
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

fn review(text: String) -> Effect<(Int, Bool), Approval> {
    run counting_from(1) {
        let n = run Counter.Next
        let ok = run Approval.Wait(text)
        if ok { (n, true) } else { (0 - n, false) }
    }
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
  throwsTelos(() => program.call("review", "x"), "host", /workflow constructor/);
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

test("an eager function cannot perform an unhandled operation", () => {
  const program = load(`${COUNTER}
fn bad() -> Int {
    run Counter.Next
}

fn main() -> Int {
    run counting_from(0) { bad() }
}
`);
  throwsTelos(() => program.call("bad"), "runtime", /Unhandled operation Counter.Next/);
  // Even under a caller's installation: the declared row of bad is closed.
  throwsTelos(() => program.call("main"), "runtime", /Unhandled operation Counter.Next/);
});

test("calling an effect value is an error; run executes it", () => {
  const program = load(`${COUNTER}
fn pair() -> Effect<Int, Counter> { run Counter.Next }

fn main() -> Int {
    run counting_from(0) {
        let work = pair()
        work()
    }
}
`);
  throwsTelos(() => program.call("main"), "runtime", /is a computation, not a function; use 'run'/);
});

test("implicit discard of a computation is rejected; let _ = discards explicitly", () => {
  const program = load(`${COUNTER}
fn implicit() -> Int {
    Counter.Next
    1
}

fn explicit() -> Int {
    let _ = Counter.Next
    1
}
`);
  throwsTelos(() => program.call("implicit"), "runtime", /Implicit discard/);
  assert.equal(program.call("explicit"), 1n);
});

test("an installation reference cannot be used after its scope ends", () => {
  const program = load(`${COUNTER}
fn main() -> Int {
    let escaped = run counting_from(0) { c => c }
    run counting_from(5) { run escaped.Next }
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
    run only_a() { (run Two.A) + (run Two.B) }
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
    run mock_directory() { (run Directory.Find(42), run Directory.Find(7)) }
}
`);
  assert.equal(show(program.call("main")), '("alice", "nobody")');
});

test("unsupported or unspecified syntax is rejected, not guessed", () => {
  throwsTelos(() => load(`fn f() -> String { "Rolled {n}" }`), "syntax", /interpolation/);
  throwsTelos(() => load(`fn f() -> Int { 1 |> g }`), "syntax", /Pipelines/);
  throwsTelos(() => load(`fn f() -> Int { run g() + 1 }`), "syntax", /Parenthesize/);
  throwsTelos(() => load(`fn f() -> Int { run g()! }`), "syntax", /Propagation/);
  throwsTelos(() => load(`fn f() -> Int { add(1, _) }`), "syntax", /Partial application/);
  throwsTelos(() => load(`type User = { id: Int }`), "syntax", /Type declarations/);
  throwsTelos(() => load(`fn f() -> Int { let x = 1 2 }`), "syntax", /new line/);
});

test("no type checking: an ill-typed but well-formed script fails only at run time", () => {
  // A checker would reject this at load time; the prototype only notices
  // when the addition executes.
  const program = load(`fn f() -> Int { 1 + "one" }`);
  throwsTelos(() => program.call("f"), "runtime", /expects Int operands/);
});
