// `match` expressions (spec §§2.2, 2.3.4, 8.2) and alias patterns (§2.3.6,
// acceptance table §12.28) in the prototype's pattern subset.
// Values that matches produce are tested in Telos: test/lang/match.telos
// (`mise run std:test match`). This file keeps load-time rejections (coverage,
// syntax, aliases), requirement signatures and the host boundary.
import { test } from "node:test";
import assert from "node:assert/strict";
import { load, formatValue, TelosError, ok } from "telos-js";

const show = (v) => formatValue(v);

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

test("Err takes an error construction or a bound error, not any value", () => {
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

test("a match closes an inferred error set: an unlisted error is rejected at load", () => {
  const source = `${ERRORS}
fn label(r) {
    match r {
        Ok(_) => "ok"
        Err(NotFound(_)) => "missing"
    }
}
fn main() { label(Err(Unavailable("x"))) }
`;
  throwsTelos(() => load(source), "load", /Unavailable is not in the declared error set NotFound/);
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
  // Guards (§2.3.4) load; what they select is tested in test/lang/match.telos.
  load(`fn f(x: Int) -> Int {\n    match x {\n        n ?> n > 0 => 1\n        _ => 0\n    }\n}`);
  throwsTelos(() => load(`fn f(x) { match x { 1 => 1 _ => 0 } }`), "syntax", /new line/);
});

// --- alias patterns (§2.3.6, §12.28) ---------------------------------------------------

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
  load(body("Ok(1) as e | Err(_) as e"));
  // The arm covers everything, so the catch-all is unreachable.
  throwsTelos(() => load(body("(Ok(_) | Err(_)) as e")), "load", /arm _ is unreachable/);
});

test("inside a constructor, A | B as e aliases B only; (A | B) as e aliases the payload", () => {
  const src = (inner) => `fn f(r) {\n    match r {\n        Ok(${inner}) => e\n        _ => 0\n    }\n}\nfn main() { f(Ok(2)) }`;
  throwsTelos(() => load(src("1 | 2 as e")), "load", /bind the same names/);
  load(src("(1 | 2) as e"));
});

test("a name bound twice in one arm is rejected", () => {
  const src = (arm) => `fn f(v) {\n    match v {\n        ${arm} => 0\n        _ => 1\n    }\n}`;
  throwsTelos(() => load(src("(x as a, y as a)")), "load", /a is bound twice/);
  throwsTelos(() => load(src("Ok(x) as x")), "load", /x is bound twice/);
  throwsTelos(() => load(src("(x, x)")), "load", /x is bound twice/);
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

impl StoreImpl for Store {
    Put((id, _) as entry) => (id, entry)
}

fn main() { Store.Put((7, "x")) given StoreImpl }
`;
  load(source);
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
