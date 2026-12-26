// `match` expressions (spec §§2.2, 2.3.4, 8.2) and alias patterns (§2.3.6,
// acceptance table §12.28).
// Values that matches produce are tested in Telos: test/lang/match.telos
// (`mise run std:test match`). This file keeps load-time rejections (coverage,
// aliases), requirement signatures and the host boundary.
import { test } from "node:test";
import assert from "node:assert/strict";
import { load, formatValue, ok } from "telos-js";
import { throwsTelos } from "./support/throws-telos.js";

const show = (v) => formatValue(v);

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

// --- coverage -------------------------------------------------------------------------

test("adding an alias changes no coverage result", () => {
  const src = (arm) => `fn f(r) {\n    match r {\n        ${arm} => 1\n        Err(_) => 0\n    }\n}`;
  load(src("Ok(_)"));
  load(src("Ok(_) as whole"));
  throwsTelos(() => load(src("Ok(true)")), "load", /does not cover Ok\(false\)/);
  throwsTelos(() => load(src("Ok(true) as whole")), "load", /does not cover Ok\(false\)/);
});

// --- alias patterns (§2.3.6, §12.28) ---------------------------------------------------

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

test("one arm takes one pattern: a comma after it is refused", () => {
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
