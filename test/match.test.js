// `match` expressions (spec §§2.2, 2.3.4, 8.2) and alias patterns (§2.3.6,
// acceptance table §12.28) in the prototype's pattern subset.
import { test } from "node:test";
import assert from "node:assert/strict";
import { load, formatValue, TelosError, ok } from "telos-js";

const show = (v) => formatValue(v);
const run = (source, entry = "main") => show(load(source).call(entry));

/**
 * `fn` throws a Telos error of `kind` whose message matches `pattern`. Kind "load"
 * is a program the checker rejects when it loads, before any code runs (the error's
 * kind is "syntax", its phase "check").
 */
function throwsTelos(fn, kind, pattern) {
  assert.throws(fn, (e) => {
    assert.ok(e instanceof TelosError, `expected TelosError, got ${e}`);
    if (kind === "load") {
      assert.equal(e.kind, "syntax");
      assert.equal(e.phase, "check");
    } else {
      assert.equal(e.kind, kind);
    }
    assert.match(e.message, pattern);
    return true;
  });
}

const ERRORS = `
error NotFound(id: Int)
error Unavailable(reason: String)
`;

// --- evaluation -----------------------------------------------------------------

test("match yields the first matching arm's value; literals, tuples, Bool and ()", () => {
  const source = `
fn sign(n) {
    match n {
        0 => "zero"
        n => if n > 0 { "positive" } else { "negative" }
    }
}
fn both(pair) {
    match pair {
        (true, true) => 2
        (true, false) | (false, true) => 1
        (false, false) => 0
    }
}
fn unit() { match () { () => "unit" } }
fn main() { (sign(0), sign(5), sign(-2), both((true, false)), both((false, false)), unit()) }
`;
  assert.equal(run(source), '("zero", "positive", "negative", 1, 0, "unit")');
});

test("§8.2: matching a captured Result, with nested error patterns", () => {
  const source = `${ERRORS}
fn lookup(id) {
    if id == 1 { Ok("Ada") } else if id == 2 { Err(NotFound(id)) } else { Err(Unavailable("down")) }
}
fn label(id) {
    match lookup(id) {
        Ok(name) => name
        Err(NotFound(_)) => "Guest"
        Err(Unavailable(_)) => "Offline"
    }
}
fn main() { (label(1), label(2), label(3)) }
`;
  assert.equal(run(source), '("Ada", "Guest", "Offline")');
});

test("the scrutinee is evaluated once, before any arm", () => {
  const source = `
effect Counter =
    | Next -> Int

impl counting() for Counter {
    mut n = 0

    Next => {
        n = n + 1
        n
    }
}

fn main() {
    {
        let picked = match Counter.Next {
            1 => "one"
            2 => "two"
            _ => "many"
        }
        (picked, Counter.Next)
    } given counting()
}
`;
  assert.equal(run(source), '("one", 2)');
});

test("! and bare errors inside a match leave the enclosing function, which completes with a Result", () => {
  const source = `${ERRORS}
fn find(id) { if id > 0 { Ok(id * 10) } else { Err(Unavailable("offline")) } }
// The spec's shape: propagate first, then match the success value.
fn require(id) {
    match (find(id)!) {
        10 => NotFound(id)
        n => n + 1
    }
}
fn main() { (require(2), require(1), require(0)) }
`;
  assert.equal(run(source), '(Ok(21), Err(NotFound(1)), Err(Unavailable("offline")))');
});

test("an arm body that is itself a failing match propagates from a nested arm", () => {
  const source = `${ERRORS}
fn classify(r) {
    match r {
        Ok(n) => match n {
            0 => NotFound(0)
            _ => n
        }
        Err(e) => e
    }
}
fn main() { (classify(Ok(3)), classify(Ok(0)), classify(Err(Unavailable("x")))) }
`;
  assert.equal(run(source), '(Ok(3), Err(NotFound(0)), Err(Unavailable("x")))');
});

test("a bound error re-raises the original occurrence or can be explicitly captured", () => {
  const program = load(`
error Missing
fn raise(r) {
    match r {
        Ok(n) => n
        Err(e) => e
    }
}
fn capture(r) {
    match r {
        Ok(n) => (Ok(n), n)
        Err(Missing as e) => (Err(e), 0)
    }
}
fn missing() { Missing }
`);
  // Values cross the host boundary by structure, so the host sees the error
  // re-raised as an equal value, not as the same object.
  const missing = program.call("missing");
  assert.equal(show(missing), "Err(Missing)");
  assert.equal(show(program.call("raise", ok(7n))), "Ok(7)");
  assert.deepEqual(program.call("raise", missing), missing);
  assert.equal(show(program.call("capture", missing)), "(Err(Missing), 0)");
});

test("bare errors stop initializers and payload evaluation; Err captures only its operand", () => {
  const source = `${ERRORS}
fn stop() {
    let unused = NotFound(1)
    42
}
fn nested() { Err(NotFound(Unavailable("down"))) }
fn forward(flag) { if flag { NotFound(2) } else { Ok(3) } }
fn main() { (stop(), nested(), forward(false), Err(NotFound(4))) }
`;
  assert.equal(run(source), '(Err(NotFound(1)), Err(Unavailable("down")), Ok(3), Err(NotFound(4)))');
  throwsTelos(() => load('fn main() { Err("missing") }'), "load", /Err expects an error construction or a bound error/);
});

test("a match can suspend to the host in its scrutinee and in an arm", () => {
  const source = `
effect Ask =
    | Number -> Int
    | Word(n: Int) -> String

fn flow() {
    match Ask.Number {
        0 => "none"
        n => Ask.Word(n)
    }
}
`;
  const program = load(source);
  assert.deepEqual(program.signature("flow").requirements, ["Ask"]);
  let s = program.start("flow", [], { capabilities: ["Ask"] });
  assert.equal(s.request.op, "Number");
  s = s.resume(3n);
  assert.equal(s.request.op, "Word");
  assert.deepEqual(s.request.args, [3n]);
  assert.equal(s.resume("three").value, "three");
  // Cancelling while suspended inside the arm ends the execution; the token is one-shot.
  s = program.start("flow", [], { capabilities: ["Ask"] }).resume(4n);
  assert.equal(s.cancel().status, "cancelled");
  throwsTelos(() => s.resume("four"), "host", /already cancelled/);
});

test("requirement inference sees the scrutinee, every arm, and functions bound by a pattern", () => {
  const source = `
effect Log =
    | Write(line: String)
effect Clock =
    | Now -> Int

fn noisy() { Log.Write("hi") }
fn pick(flag) {
    match flag {
        true => Clock.Now
        false => 0
    }
}
fn call_bound() {
    match noisy {
        f as g => g()
    }
}
`;
  const program = load(source);
  assert.deepEqual(program.signature("pick").requirements, ["Clock"]);
  assert.deepEqual(program.signature("call_bound").requirements, ["Log"]);
});

test("match may be written inside closures and impl clauses", () => {
  const source = `
effect Grade =
    | Of(score: Int) -> String

impl grading() for Grade {
    Of(score) => match score >= 50 {
        true => "pass"
        false => "fail"
    }
}

fn main() {
    let label = fn(r) {
        match r {
            Ok(v) => v
            Err(_) => "?"
        }
    }
    (Grade.Of(70), Grade.Of(10), label(Ok("x"))) given grading()
}
`;
  assert.equal(run(source), '("pass", "fail", "x")');
});

// --- coverage -------------------------------------------------------------------------

test("a match missing a provable case is rejected at load", () => {
  throwsTelos(
    () => load(`fn f(r) {\n    match r {\n        Ok(v) => v\n    }\n}`),
    "load",
    /does not cover Err\(_\)/,
  );
  throwsTelos(
    () => load(`fn f(n) {\n    match n {\n        0 => 1\n        1 => 2\n    }\n}`),
    "load",
    /does not cover _/,
  );
  throwsTelos(
    () => load(`fn f(r) {\n    match r {\n        Ok(true) => 1\n        Err(_) => 0\n    }\n}`),
    "load",
    /does not cover Ok\(false\)/,
  );
  throwsTelos(
    () => load(`fn f(p) {\n    match p {\n        (true, x) => x\n    }\n}`),
    "load",
    /does not cover \(false, _\)/,
  );
});

test("an unreachable arm is rejected, also behind an alias or an or-pattern", () => {
  throwsTelos(
    () => load(`fn f(n) {\n    match n {\n        x => 1\n        0 => 2\n    }\n}`),
    "load",
    /arm 0 is unreachable/,
  );
  throwsTelos(
    () => load(`fn f(r) {\n    match r {\n        Ok(_) | Err(_) => 1\n        Ok(v) as all => 2\n    }\n}`),
    "load",
    /arm Ok\(v\) as all is unreachable/,
  );
});

test("adding an alias changes no coverage result", () => {
  const src = (arm) => `fn f(r) {\n    match r {\n        ${arm} => 1\n        Err(_) => 0\n    }\n}`;
  load(src("Ok(_)"));
  load(src("Ok(_) as whole"));
  throwsTelos(() => load(src("Ok(true)")), "load", /does not cover Ok\(false\)/);
  throwsTelos(() => load(src("Ok(true) as whole")), "load", /does not cover Ok\(false\)/);
});

test("patterns of different kinds in one position are rejected", () => {
  throwsTelos(
    () => load(`fn f(x) {\n    match x {\n        Ok(_) => 1\n        0 => 2\n        _ => 3\n    }\n}`),
    "load",
    /Pattern 0 cannot match: expected Int, found Result/,
  );
});

test("error sets are open without types: an unlisted error is a defect at runtime", () => {
  const source = `${ERRORS}
fn label(r) {
    match r {
        Ok(_) => "ok"
        Err(NotFound(_)) => "missing"
    }
}
fn main() { label(Err(Unavailable("x"))) }
`;
  const program = load(source);
  throwsTelos(() => program.call("main"), "runtime", /Defect: no match arm covers Err\(Unavailable/);
});

test("unknown constructors and machine-private states are rejected in a function's match", () => {
  throwsTelos(
    () => load(`fn f(x) {\n    match x {\n        Missing => 1\n        _ => 0\n    }\n}`),
    "load",
    /Unknown constructor Missing/,
  );
});

test("match syntax: arms on their own lines, at least one arm, optional guards", () => {
  throwsTelos(() => load(`fn f(x) { match x {} }`), "syntax", /at least one arm/);
  // Guards (§2.3.4) were outside the prototype's subset; the runtime implements them.
  const guarded = load(`fn f(x: Int) -> Int {\n    match x {\n        n if n > 0 => 1\n        _ => 0\n    }\n}`);
  assert.deepEqual([guarded.call("f", 5n), guarded.call("f", -1n)], [1n, 0n]);
  throwsTelos(() => load(`fn f(x) { match x { 1 => 1 _ => 0 } }`), "syntax", /new line/);
});

// --- alias patterns (§2.3.6, §12.28) ---------------------------------------------------

test("an alias binds the whole matched value alongside the inner binders", () => {
  const source = `${ERRORS}
fn f(r) {
    match r {
        Ok(n) as whole => (whole, n)
        Err(NotFound(id) as e) => (Err(e), id)
        Err(e) => (Err(e), 0)
    }
}
fn main() { (f(Ok(1)), f(Err(NotFound(9))), f(Err(Unavailable("x")))) }
`;
  assert.equal(
    run(source),
    '((Ok(1), 1), (Err(NotFound(9)), 9), (Err(Unavailable("x")), 0))',
  );
});

test("as binds tighter than |; parenthesize to alias the whole or-pattern", () => {
  const body = (arm) => `${ERRORS}
fn f(r) {
    match r {
        ${arm} => e
        _ => Err(NotFound(0))
    }
}
fn main() { (f(Ok(1)), f(Err(NotFound(2)))) }
`;
  // `Ok(_) | Err(_) as e` is `Ok(_) | (Err(_) as e)`: the alternatives disagree.
  throwsTelos(() => load(body("Ok(_) | Err(_) as e")), "load", /bind the same names/);
  assert.equal(run(body("Ok(1) as e | Err(_) as e")), "(Ok(1), Err(NotFound(2)))");
  // The arm covers everything, so the catch-all is unreachable.
  throwsTelos(() => load(body("(Ok(_) | Err(_)) as e")), "load", /arm _ is unreachable/);
  const whole = `
fn f(r) {
    match r {
        (Ok(1) | Ok(2)) as e => (e, "small")
        other => (other, "other")
    }
}
fn main() { (f(Ok(2)), f(Ok(3))) }
`;
  assert.equal(run(whole), '((Ok(2), "small"), (Ok(3), "other"))');
});

test("inside a constructor, A | B as e aliases B only; (A | B) as e aliases the payload", () => {
  const src = (inner) => `fn f(r) {\n    match r {\n        Ok(${inner}) => e\n        _ => 0\n    }\n}\nfn main() { f(Ok(2)) }`;
  throwsTelos(() => load(src("1 | 2 as e")), "load", /bind the same names/);
  assert.equal(run(src("(1 | 2) as e")), "2");
});

test("_ as x and y as x are accepted and denote the same value", () => {
  const source = `
fn f(v) {
    match v {
        (_ as x, y as z) => (x, y, z)
    }
}
fn main() { f((1, 2)) }
`;
  assert.equal(run(source), "(1, 2, 2)");
});

test("a name bound twice in one arm is rejected", () => {
  const src = (arm) => `fn f(v) {\n    match v {\n        ${arm} => 0\n        _ => 1\n    }\n}`;
  throwsTelos(() => load(src("(x as a, y as a)")), "load", /a is bound twice/);
  throwsTelos(() => load(src("Ok(x) as x")), "load", /x is bound twice/);
  throwsTelos(() => load(src("(x, x)")), "load", /x is bound twice/);
});

test("an alias shadows an outer name like any binder; with/as in a body is unrelated", () => {
  const source = `
effect Counter =
    | Next -> Int

impl counting(start: Int) for Counter {
    mut n = start

    Next => {
        n = n + 1
        n
    }
}

fn main() {
    let value = "outer"
    match Ok(5) {
        Ok(_) as value => (value, c.Next given counting(10) as c)
        Err(_) => (Ok(0), 0)
    }
}
`;
  assert.equal(run(source), "(Ok(5), 11)");
});

test("as is not an expression operator outside with, and with cannot appear in a pattern", () => {
  throwsTelos(() => load(`fn f() {\n    let x = 1 as y\n    x\n}`), "syntax", /new line/);
  throwsTelos(
    () => load(`fn f(v) {\n    match v {\n        x, h => 0\n    }\n}`),
    "syntax",
    /Expected =>/,
  );
});

test("impl clauses accept aliases on argument components, not on the operation", () => {
  const source = `
effect Store =
    | Put(entry: (Int, String)) -> (Int, (Int, String))

impl store() for Store {
    Put((id, _) as entry) => (id, entry)
}

fn main() { Store.Put((7, "x")) given store() }
`;
  assert.equal(run(source), '(7, (7, "x"))');
  throwsTelos(
    () => load(source.replace("Put((id, _) as entry) =>", "Put(entry) as whole =>")),
    "syntax",
    /operation pattern cannot take `as`/,
  );
  throwsTelos(
    () => load(source.replace("Put((id, _) as entry) =>", "Put((id, _) as id) =>")),
    "load",
    /id is bound twice/,
  );
});

test("ok values built by the host match like script values", () => {
  const program = load(`fn f(r) {\n    match r {\n        Ok(n) => n + 1\n        Err(_) => 0\n    }\n}`);
  assert.equal(program.call("f", ok(1n)), 2n);
});

// Regression: the Tree-sitter grammar once lacked a `()` pattern, so this
// accepted source failed the editor parity check (tree-sitter-telos fixtures).
test("() is a pattern in match arms, impl arguments and machine state heads", () => {
  const source = `
effect Cell =
    | Put(key: Unit, value: Int) -> Int
    | Get -> Unit

impl cell() for Cell {
    Put((), value) => value
    Get => ()
}

machine unit_state() for Cell {
    state = Unit

    initial ()

    () as s, Put(_, value) => (s, value)
    () {
        Get => ()
    }
}

fn main() {
    let a = match () { () => "unit" }
    (a, Cell.Put((), 1) given cell(), Cell.Put((), 2) given unit_state(), Cell.Get given unit_state())
}
`;
  assert.equal(run(source), '("unit", 1, 2, ())');
});
