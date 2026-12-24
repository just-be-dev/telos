// Machines (spec §6.5) and the failure subset they need (`error`, `Ok`/`Err`,
// intrinsic failure, postfix `!`). Cases follow the provisional acceptance table §12.27.
//
// Machine behaviour that needs neither the host nor examples/atm.telos is tested in
// Telos: test/lang/machines.telos (`mise run std:test machines`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, formatValue, sharedTelosWasm, TelosError, Tuple, ok, err, errorValue } from "telos-js";

const ATM = readFileSync(new URL("../examples/atm.telos", import.meta.url), "utf8");
const show = (v) => formatValue(v);
const request = (s) => `${s.request.effect}.${s.request.op}(${s.request.args.map(show).join(", ")})`;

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

const run = (source, entry = "main") => show(load(source).call(entry));

// --- the ATM of §6.5 ----------------------------------------------------------

test("§6.5 session: Authenticate, Withdraw and Logout with a working bank", () => {
  assert.equal(run(ATM, "offline"), "(Ok((7, 50)), (Err(BankError), Err(NotAuthenticated)))");
});

// A bank that counts its calls and refuses withdrawals above a limit, so a
// test can see which effects ran.
const BANK = `
effect Audit =
    | Calls -> Int

impl AuditedBank(limit: Int) for Bank {
    mut calls = 0

    Authenticate(pin) => {
        calls = calls + 1
        pin == "1234" ? { Ok(7) } ?? { Err(BankError) }
    }
    Withdraw(account, amount) => {
        calls = calls + 1
        amount > limit ? { Err(BankError) } ?? { Ok((account, amount)) }
    }
}
`;

test("Withdraw while Locked fails with NotAuthenticated and the state stays Locked", () => {
  const source = `${ATM}
fn flow() {
    let a = ATM.Withdraw(5)
    ATM.Logout
    let b = ATM.Withdraw(6)
    let c = ATM.Authenticate("1234")
    let d = ATM.Withdraw(7)
    (a, b, c, d)
}
fn entry() { flow() given { Atm, TestBank("1234") } }
`;
  assert.equal(
    run(source, "entry"),
    "(Err(NotAuthenticated), Err(NotAuthenticated), Ok(()), Ok((7, 7)))",
  );
});

test("a bank failure inside Authenticate reaches the caller and leaves the machine Locked", () => {
  const source = `${ATM}
fn flow() {
    let a = ATM.Authenticate("0000")
    let b = ATM.Withdraw(1)
    let c = ATM.Authenticate("1234")
    (a, b, c, ATM.Withdraw(2))
}
fn entry() { flow() given { Atm, TestBank("1234") } }
`;
  assert.equal(
    run(source, "entry"),
    "(Err(BankError), Err(NotAuthenticated), Ok(()), Ok((7, 2)))",
  );
});

test("a bank failure inside Withdraw keeps the state; effects already performed stay", () => {
  const source = `${ATM}${BANK}
fn flow() {
    ATM.Authenticate("1234")!
    let refused = ATM.Withdraw(500)
    let paid = ATM.Withdraw(5)!
    (refused, paid)
}
fn entry() { flow() given { Atm, AuditedBank(100) } }
`;
  // The refused withdrawal still reached the bank; the machine stays
  // Authenticated, so the next withdrawal needs no new authentication.
  assert.equal(run(source, "entry"), "Ok((Err(BankError), (7, 5)))");
});

// --- scoped instances -------------------------------------------------------------

test("each installation starts at its initial state; nested instances do not share it", () => {
  const source = `${ATM}
fn flow() {
    ATM.Authenticate("1234")!
    let inner = ATM.Withdraw(1) given Atm
    let outer = ATM.Withdraw(2)!
    (inner, outer)
}
fn entry() { flow() given { Atm, TestBank("1234") } }
`;
  assert.equal(run(source, "entry"), "Ok((Err(NotAuthenticated), (7, 2)))");
});


// --- inline effects, private state ------------------------------------------------

const TOGGLE = `
machine Toggle {
    effect =
        | Flip
        | Peek -> Bool

    state =
        | Off
        | On

    initial Off

    Off, Flip => On
    On, Flip => Off
    Off, Peek => (Off, false)
    On, Peek => (On, true)
}
`;

test("the inline form declares the effect named after the machine", () => {
  const source = `${TOGGLE}
fn main() {
    {
        let before = Toggle.Peek
        Toggle.Flip
        let after = Toggle.Peek
        Toggle.Flip
        (before, after, Toggle.Peek)
    } given Toggle
}
`;
  // The flips themselves are tested in test/lang/machines.telos.
  assert.deepEqual(load(source).signature("main").requirements, []);
});

test("the outline lists source declarations; the inline effect stays inside its machine", () => {
  // Tooling (editor outlines) lists these names next to the source's declarations,
  // so the derived Toggle must not appear on its own.
  const decls = sharedTelosWasm().outline(`${TOGGLE}\nfn main() { Toggle.Peek given Toggle }`);
  assert.deepEqual(
    decls.map((d) => `${d.kind} ${d.name}`),
    ["machine Toggle", "fn main"],
  );
  assert.deepEqual(
    sharedTelosWasm()
      .outline(ATM)
      .filter((d) => d.kind === "machine" || d.name === "ATM")
      .map((d) => `${d.kind} ${d.name}`),
    ["effect ATM", "machine Atm"],
  );
});

test("an inline effect is still a global declaration: duplicates are rejected", () => {
  throwsTelos(
    () => load(`effect Toggle =\n    | Other\n${TOGGLE}`),
    "load",
    /Duplicate declaration Toggle/,
  );
  throwsTelos(() => load(`${TOGGLE}\neffect Toggle =\n    | Other`), "load", /Duplicate declaration Toggle/);
  throwsTelos(() => load(`${TOGGLE}\n${TOGGLE}`), "load", /Duplicate declaration Toggle/);
});

test("state constructors are private to the machine", () => {
  throwsTelos(() => load(`${TOGGLE}\nfn main() { On }`), "load", /Unknown name On/);
});

// --- requirements and host effects ------------------------------------------------

test("the machine requires Bank and discharges ATM", () => {
  const program = load(ATM);
  assert.deepEqual(program.signature("main").requirements, ["Bank"]);
  assert.deepEqual(program.signature("session").requirements, ["ATM"]);
  assert.deepEqual(program.signature("offline").requirements, []);
});

test("a requires bound on a machine is checked", () => {
  const source = ATM.replace("machine Atm for ATM {", "machine Atm for ATM requires {} {");
  throwsTelos(() => load(source), "load", /machine Atm (requires|needs) Bank/);
  assert.doesNotThrow(() =>
    load(ATM.replace("machine Atm for ATM {", "machine Atm for ATM requires Bank {")),
  );
});

test("a clause suspends on a host effect and commits after the host answers", () => {
  const program = load(ATM);
  let s = program.start("main", [], { capabilities: ["Bank"] });
  assert.equal(request(s), 'Bank.Authenticate("1234")');
  s = s.resume(ok(7n));
  // The Authenticated(7) state is visible to the next clause.
  assert.equal(request(s), "Bank.Withdraw(7, 50)");
  s = s.resume(ok(new Tuple([7n, 50n])));
  assert.equal(s.status, "done");
  assert.equal(show(s.value), "Ok((7, 50))");
});

test("a failing host answer leaves the machine in its old state", () => {
  const program = load(ATM);
  let s = program.start("attempt", [], { capabilities: ["Bank"] });
  assert.equal(request(s), 'Bank.Authenticate("0000")');
  s = s.resume(err(errorValue("BankError")));
  // Withdraw is refused in Locked without asking the host.
  assert.equal(s.status, "done");
  assert.equal(show(s.value), "(Err(BankError), Err(NotAuthenticated))");
});

test("cancelling inside a clause unwinds it; the token stays one-shot", () => {
  const program = load(ATM);
  const s = program.start("main", [], { capabilities: ["Bank"] });
  assert.equal(s.cancel().status, "cancelled");
  throwsTelos(() => s.resume(ok(7n)), "host", /already cancelled/);
});

test("run() answers Bank with async host functions", async () => {
  const program = load(ATM);
  const calls = [];
  const value = await program.run("main", [], {
    Bank: {
      Authenticate: async (pin) => {
        calls.push(`Authenticate(${show(pin)})`);
        return ok(3n);
      },
      Withdraw: async (account, amount) => {
        calls.push(`Withdraw(${show(account)}, ${show(amount)})`);
        return ok(new Tuple([account, amount]));
      },
    },
  });
  assert.equal(show(value), "Ok((3, 50))");
  assert.deepEqual(calls, ['Authenticate("1234")', "Withdraw(3, 50)"]);
});

// --- the turn flow of §6.5.1 (checkers) --------------------------------------------

// The prototype has no `match` or `Option`, so the jump continuation is an
// \`if\` and "no piece" is -1. Board writes happen after the move is checked.
const GAME = `
error IllegalMove(reason: String)
error GameOver
error InProgress

effect Board =
    | Apply(from: Int, to: Int) -> Bool
    | Moves -> Int

impl BoardImpl for Board {
    mut moves = 0

    Apply(from, to) => {
        moves = moves + 1
        to - from == 2
    }
    Moves => moves
}

effect Game =
    | Move(from: Int, to: Int) -> Result<Unit, IllegalMove | GameOver>
    | Resign -> Unit
    | Winner -> Result<String, InProgress>

fn opponent(player) { player == "black" ? { "white" } ?? { "black" } }

fn check_move(piece, from, to) {
    from == to ? {
        IllegalMove("no move")
    } ?? piece != -1 && piece != from ? {
        IllegalMove("continue the jump")
    }
}

machine GameMachine for Game {
    state =
        | Choosing(player: String)
        | Jumping(player: String, piece: Int)
        | Over(winner: String)

    initial Choosing("black")

    Choosing(player), Move(from, to) => {
        check_move(-1, from, to)!
        Board.Apply(from, to) ? { Jumping(player, to) } ?? { Choosing(opponent(player)) }
    }
    Jumping(player, piece), Move(from, to) => {
        check_move(piece, from, to)!
        Board.Apply(from, to) ? { Jumping(player, to) } ?? { Choosing(opponent(player)) }
    }
    Over(_), Move(_, _) => GameOver

    Choosing(player) | Jumping(player, _), Resign => Over(opponent(player))
    Over(winner), Resign => Over(winner)

    Over(winner), Winner => (Over(winner), winner)
    Choosing(_) | Jumping(_, _), Winner => InProgress
}
`;

test("Game requires Board; supplying it outside GameMachine() discharges both", () => {
  const source = `${GAME}
fn play() { Game.Move(1, 2) given GameMachine }
fn main() { play() given BoardImpl }
`;
  const program = load(source);
  assert.deepEqual(program.signature("play").requirements, ["Board"]);
  assert.deepEqual(program.signature("main").requirements, []);
});

// --- invalid transitions and rejected forms -----------------------------------------

const machineWith = (clauses, extra = "") => `
error Nope
effect Door =
    | Open -> Result<Unit, Nope>
    | Knock -> Int
    | Close
${extra}
machine DoorMachine for Door {
    state =
        | Shut
        | Ajar(times: Int)

    initial Shut

${clauses}
}
fn main() { Door.Open given DoorMachine }
`;

const DOOR = `    Shut, Open => Ajar(0)
    Ajar(_), Open => Nope
    Shut, Knock => (Shut, 0)
    Ajar(n), Knock => (Ajar(n + 1), n + 1)
    _, Close => Shut`;

test("an uncovered (state, operation) pair is rejected at load", () => {
  throwsTelos(
    () => load(machineWith(DOOR.replace("    Ajar(_), Open => Nope\n", ""))),
    "load",
    /does not handle Door.Open in state Ajar/,
  );
  throwsTelos(
    () => load(machineWith(DOOR.replace("    _, Close => Shut", ""))),
    "load",
    /no clause for Door.Close/,
  );
});

test("a clause shadowed by earlier clauses is rejected", () => {
  throwsTelos(
    () => load(machineWith(`${DOOR}\n    Shut, Close => Shut`)),
    "load",
    /Close clause is unreachable/,
  );
});

test("alternatives must bind the same names; patterns name real states", () => {
  throwsTelos(
    () => load(machineWith(DOOR.replace("    _, Close => Shut", "    Shut | Ajar(n), Close => Shut"))),
    "load",
    /bind the same names/,
  );
  throwsTelos(
    () => load(machineWith(DOOR.replace("    _, Close => Shut", "    Gone, Close => Shut"))),
    "load",
    /Unknown constructor Gone/,
  );
  throwsTelos(
    () => load(machineWith(DOOR.replace("    _, Close => Shut", "    _, Slam => Shut"))),
    "load",
    /Door has no operation Slam/,
  );
});

test("a clause value must have the shape its operation declares", () => {
  const bare = machineWith(DOOR.replace("Shut, Knock => (Shut, 0)", "Shut, Knock => Shut"));
  throwsTelos(
    () => load(bare.replace("Door.Open given", "Door.Knock given")),
    "load",
    /the Knock clause must return \(next state, reply\), got state of DoorMachine/,
  );
  const pair = machineWith(DOOR.replace("_, Close => Shut", "_, Close => (Shut, 1)"));
  throwsTelos(
    () => load(pair.replace("Door.Open given", "Door.Close given")),
    "load",
    /must return the next state, not a pair/,
  );
});

// §6.5: the reply is the plain success payload; an already wrapped `Ok(…)` is not one.
test("a reply is written plain, not wrapped in Ok", () => {
  const source = `${ATM}
fn entry() { session() given { Atm, TestBank("1234") } }
`.replace("(Authenticated(account), receipt)", "(Authenticated(account), Ok(receipt))");
  throwsTelos(() => load(source), "load", /write the reply itself, not Ok/);
});

test("a reply that already has its declared layer is rejected (§6.5, §8.3.1)", () => {
  const machine = (answer, body) => `
error A
effect Q =
    | Get -> ${answer}
machine M for Q {
    state = Int
    initial 0
    n, Get => ${body}
}
fn main() { (Q.Get, Q.Get) given M }
`;
  // The layers each plain reply gets are tested in test/lang/machines.telos.
  throwsTelos(() => load(machine("Int?", "(n + 1, Some(n))")), "load", /write the reply itself, not Some/);
});

test("a bare error in a clause whose operation declares no error is a runtime error", () => {
  const source = machineWith(DOOR.replace("_, Close => Shut", "_, Close => Nope")).replace(
    "Door.Open given",
    "Door.Close given",
  );
  throwsTelos(() => load(source), "load", /Close declares no error/);
});

test("a request without a matching clause is an invalid transition at dispatch", () => {
  const source = `
effect Dial =
    | Turn(n: Int) -> Int

machine DialMachine for Dial {
    state = Int

    initial 0

    n, Turn(1) => (n + 1, n + 1)
}

fn main() { (Dial.Turn(1), Dial.Turn(2)) given DialMachine }
`;
  throwsTelos(() => load(source).call("main"), "runtime", /no transition for <op Dial.Turn\(2\)> in state 1/);
});

test("a request to the running instance is a defect; another instance is fine", () => {
  const source = `
effect Echo =
    | Ask(target: Echo) -> Int
    | Value -> Int

machine EchoMachine(value: Int) for Echo {
    state = Int

    initial value

    n, Ask(target) => (n, target.Value)
    n, Value => (n, n)
}

fn other() { (Echo.Ask(outer) given EchoMachine(2)) given EchoMachine(1) as outer }
fn own() { Echo.Ask(me) given EchoMachine(1) as me }
`;
  const program = load(source);
  // `other` (a request to another instance) is tested in test/lang/machines.telos.
  throwsTelos(() => program.call("own"), "runtime", /Defect: machine EchoMachine received <op Echo.Value\(\)>/);
});

test("machine syntax errors: name, given resume, mixed forms", () => {
  throwsTelos(() => load(`effect E =\n    | A\nmachine for E {}`), "syntax", /A machine needs a name/);
  throwsTelos(
    () => load(`effect E =\n    | A\nmachine m for E {}`),
    "syntax",
    /starts with a capital letter/,
  );
  throwsTelos(
    () => load(machineWith(DOOR.replace("_, Close => Shut", "_, Close, resume => Shut"))),
    "syntax",
    /cannot take an explicit continuation/,
  );
  throwsTelos(
    () => load(`effect E =\n    | A\nmachine M for E {\n    effect =\n        | B\n}`),
    "syntax",
    /drop `for E` or the inline/,
  );
  throwsTelos(
    () => load(`effect E =\n    | A\nmachine M for E {\n    state = Int\n    _, A => 0\n}`),
    "syntax",
    /needs an `initial` state/,
  );
});

test("become and state assignment do not exist", () => {
  throwsTelos(
    () => load(machineWith(DOOR.replace("_, Close => Shut", "_, Close => become Shut"))),
    "syntax",
    /new line/,
  );
  // `state` is not a variable inside a clause.
  throwsTelos(
    () =>
      load(
        machineWith(DOOR.replace("_, Close => Shut", "_, Close => { state = Shut\n Shut }")).replace(
          "Door.Open given",
          "Door.Close given",
        ),
      ),
    "load",
    /Unknown variable state|Unknown name state/,
  );
});

// --- the failure subset ---------------------------------------------------------------
