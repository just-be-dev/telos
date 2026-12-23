import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, formatValue, TelosError } from "telos-js";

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

// Value behaviour of scripts (blocks, installations, resumption, closures, clause
// matching, labels) is tested in Telos: test/lang/core.telos (`mise run std:test core`).
// This file keeps what only the host API shows: signatures, tokens, capabilities and
// load-time rejections.

test("a returned closure's declared empty row is its signature's requirements", () => {
  const program = load(`${COUNTER}
fn draw() -> Int requires Counter { Counter.Next }
fn later() requires {} { fn { draw() } }
`);
  assert.deepEqual(program.signature("later").requirements, []);
});

// --- host boundary -----------------------------------------------------------

const HOSTED = `${COUNTER}
effect Approval =
    | Wait(text: String) -> Bool

fn review(text: String) -> (Int, Bool) requires Approval {
    {
        let n = Counter.Next
        let ok = Approval.Wait(text)
        ok ? { (n, true) } ?? { (0 - n, false) }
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
fn a(n) { n == 0 ? { Counter.Next } ?? { b(n - 1) } }
fn b(n) { a(n) }
fn c() requires { Logger, Counter } { b(3) }
fn main() requires {} { b(3) given counting_from(4) }
`);
  assert.deepEqual(p.signature("b").requirements, ["Counter"]);
  assert.deepEqual(p.signature("c").requirements, ["Logger","Counter"]);
  assert.equal(p.call("main"),4n);
  rejectedAtLoad(`${COUNTER}
fn bad() -> Int requires {} { Counter.Next }
`, /(requires|needs) Counter/);
});

test("answers are not callable", () => {
  rejectedAtLoad(`${COUNTER}
fn main() { Counter.Next() given counting_from(0) }
`, /Int is not callable/);
});

test("an installation reference cannot escape its scope (§6.3)", () => {
  rejectedAtLoad(`${COUNTER}
fn main() -> Int {
    let escaped = fn { c.Next } given counting_from(0) as c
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
