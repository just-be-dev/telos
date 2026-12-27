// A state machine with std/machine as a JavaScript host sees it: what it requires, a step that waits
// for the host, and errors that leave the state as it was.
// What machines answer is tested in Telos (test/std/machine.telos, `mise run std:test machine`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Tuple, err, errorValue, formatValue, memoryModules, ok, sharedTelosWasm } from "telos-js";
import { throwsTelos } from "./support/throws-telos.js";

const ATM = readFileSync(new URL("../examples/atm.telos", import.meta.url), "utf8");
/** As a module: a program that imports needs a graph, even for the standard library. */
const load = (source) => sharedTelosWasm().loadModulesSync("main", memoryModules({ main: source }));
const atmWith = (from, to) => {
  assert.ok(ATM.includes(from), from);
  return ATM.replace(from, to);
};

test("whoever installs the machine requires what its step does", () => {
  const program = load(ATM);
  assert.deepEqual(program.signature("session").requirements, ["ATM"]);
  assert.deepEqual(program.signature("main").requirements, ["Bank"]);
  assert.deepEqual(program.signature("offline").requirements, []);
});

test("the requires of a step is checked", () => {
  throwsTelos(() => load(atmWith("-> (Atm, A) requires Bank {", "-> (Atm, A) requires {} {")), "load", /Bank/);
});

test("a request that a state leaves out is rejected", () => {
  throwsTelos(
    () => load(atmWith("        (Locked, ATM.Withdraw(_)) => (state, Err(NotAuthenticated))\n", "")),
    "load",
    /does not cover/,
  );
});

test("a step suspends on the host, and can be cancelled there", () => {
  const program = load(ATM);
  let s = program.start("main", [], { capabilities: ["Bank"] });
  assert.equal(s.request.op, "Authenticate");
  s = s.resume(ok(3n));
  assert.equal(s.request.op, "Withdraw");
  assert.deepEqual(s.request.args, [3n, 50n]);
  assert.equal(formatValue(s.resume(ok(new Tuple([3n, 50n]))).value), "Ok((3, 50))");
  s = program.start("main", [], { capabilities: ["Bank"] }).resume(ok(3n));
  assert.equal(s.cancel().status, "cancelled");
  throwsTelos(() => s.resume(ok(0n)), "host", /already cancelled/);
});

test("an Err from the host keeps the state", () => {
  // Locked stays Locked: the withdrawal is refused and the bank isn't asked again.
  let s = load(ATM).start("attempt", [], { capabilities: ["Bank"] });
  s = s.resume(err(errorValue("BankError")));
  assert.equal(formatValue(s.value), "(Err(BankError), Err(NotAuthenticated))");
  // Authenticated stays Authenticated: the second withdrawal goes to the same account.
  const program = load(`${ATM}
fn flow() {
    ATM.Authenticate("1")!
    let refused = ATM.Withdraw(500)
    (refused, ATM.Withdraw(5)!)
}
fn entry() { flow() given Machine<ATM>(Locked, atm) }
`);
  s = program.start("entry", [], { capabilities: ["Bank"] }).resume(ok(7n));
  s = s.resume(err(errorValue("BankError")));
  assert.deepEqual(s.request.args, [7n, 5n]);
  assert.equal(formatValue(s.resume(ok(new Tuple([7n, 5n]))).value), "Ok((Err(BankError), (7, 5)))");
});

test("every state and request of the ATM", () => {
  const program = load(`${ATM}
fn flows() {
    let a = ATM.Withdraw(5)
    let b = ATM.Authenticate("0000")
    let c = ATM.Authenticate("1234")
    let d = ATM.Authenticate("1234")
    let e = ATM.Withdraw(7)
    ATM.Logout
    let f = ATM.Withdraw(8)
    (a, b, c, d, e, f)
}
fn entry() { flows() given { Machine<ATM>(Locked, atm), TestBank("1234") } }
`);
  assert.equal(
    formatValue(program.call("entry")),
    "(Err(NotAuthenticated), Err(BankError), Ok(()), Ok(()), Ok((7, 7)), Err(NotAuthenticated))",
  );
});

test("a step that asks its own machine is a defect", () => {
  const program = load(`
import std/machine {Machine}

effect Echo =
    | Ask(target: Echo) -> Int
    | Value -> Int

fn echo<A>(n: Int, request: Effect<Echo, A>) -> (Int, A) {
    match request {
        Echo.Ask(target) => (n, target.Value)
        Echo.Value => (n, n)
    }
}

fn own() { Echo.Ask(me) given Machine<Echo>(1, echo) as me }
`);
  throwsTelos(() => program.call("own"), "runtime", /received <op Echo.Value\(\)>/);
});
