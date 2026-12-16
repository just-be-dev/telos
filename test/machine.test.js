// Machines (spec §6.5) and the failure subset they need (`error`, `Ok`/`Err`,
// intrinsic failure, postfix `!`). Cases follow the provisional acceptance table §12.27.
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

impl audited_bank(limit: Int) for Bank {
    mut calls = 0

    Authenticate(pin) => {
        calls = calls + 1
        if pin == "1234" { Ok(7) } else { Err(BankError) }
    }
    Withdraw(account, amount) => {
        calls = calls + 1
        if amount > limit { Err(BankError) } else { Ok((account, amount)) }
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
fn entry() { flow() given atm() given test_bank("1234") }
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
fn entry() { flow() given atm() given test_bank("1234") }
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
fn entry() { flow() given atm() given audited_bank(100) }
`;
  // The refused withdrawal still reached the bank; the machine stays
  // Authenticated, so the next withdrawal needs no new authentication.
  assert.equal(run(source, "entry"), "Ok((Err(BankError), (7, 5)))");
});

test("transitions are committed only on success: nothing is written by a failing clause", () => {
  const source = `
error Refused

effect Steps =
    | Step(ok: Bool) -> Result<Int, Refused>

machine steps() for Steps {
    state = Int

    initial 0

    n, Step(true) => (n + 1, n + 1)
    _, Step(false) => Refused
}

fn main() {
    (Steps.Step(true), Steps.Step(false), Steps.Step(false), Steps.Step(true)) given steps()
}
`;
  assert.equal(run(source), "(Ok(1), Err(Refused), Err(Refused), Ok(2))");
});

// --- scoped instances -------------------------------------------------------------

test("each installation starts at its initial state; nested instances do not share it", () => {
  const source = `${ATM}
fn flow() {
    ATM.Authenticate("1234")!
    let inner = ATM.Withdraw(1) given atm()
    let outer = ATM.Withdraw(2)!
    (inner, outer)
}
fn entry() { flow() given atm() given test_bank("1234") }
`;
  assert.equal(run(source, "entry"), "Ok((Err(NotAuthenticated), (7, 2)))");
});

const COUNTED = `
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

effect Meter =
    | Add(amount: Int)
    | Read -> Int

// \`state = T\` keeps an existing type; setup and initial run once, outside.
machine meter(offset: Int) for Meter {
    state = Int

    let base = Counter.Next

    initial base + offset

    n, Add(k) => n + k
    n, Read => (n, n)
}
`;

test("a live reference shares the instance and its state; initialization runs once", () => {
  const source = `${COUNTED}
fn main() {
    {
        Meter.Add(5)
        let shared = Meter.Read given m
        Meter.Add(1) given m
        (shared, Meter.Read, Counter.Next)
    } given meter(100) as m
}
fn entry() { main() given counting_from(10) }
`;
  // base = 10 from the outer Counter; the next draw is 11, so setup ran once.
  assert.equal(run(source, "entry"), "(115, 116, 11)");
});

test("initial and setup run once per installation, before the first request", () => {
  const source = `${COUNTED}
fn main() {
    let a = Meter.Read given meter(0)
    let b = Meter.Read given meter(0)
    let c = { Counter.Next } given meter(0)
    (a, b, c)
}
fn entry() { main() given counting_from(1) }
`;
  assert.equal(run(source, "entry"), "(1, 2, 4)");
});

// --- inline effects, private state ------------------------------------------------

const TOGGLE = `
machine toggle() {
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
    } given toggle()
}
`;
  assert.equal(run(source), "(false, true, false)");
  assert.deepEqual(load(source).signature("main").requirements, []);
});

test("the outline lists source declarations; the inline effect stays inside its machine", () => {
  // Tooling (editor outlines) lists these names next to the source's declarations,
  // so the derived Toggle must not appear on its own.
  const decls = sharedTelosWasm().outline(`${TOGGLE}\nfn main() { Toggle.Peek given toggle() }`);
  assert.deepEqual(
    decls.map((d) => `${d.kind} ${d.name}`),
    ["machine toggle", "fn main"],
  );
  assert.deepEqual(
    sharedTelosWasm()
      .outline(ATM)
      .filter((d) => d.kind === "machine" || d.name === "ATM")
      .map((d) => `${d.kind} ${d.name}`),
    ["effect ATM", "machine atm"],
  );
});

test("an inline effect is still a global declaration: duplicates are rejected", () => {
  throwsTelos(
    () => load(`effect Toggle =\n    | Other\n${TOGGLE}`),
    "load",
    /Duplicate declaration Toggle/,
  );
  throwsTelos(() => load(`${TOGGLE}\neffect Toggle =\n    | Other`), "load", /Duplicate declaration Toggle/);
  throwsTelos(() => load(`${TOGGLE}\n${TOGGLE}`), "load", /Duplicate declaration (Toggle|toggle)/);
  // The derived effect is usable by name from other declarations.
  assert.equal(
    run(`${TOGGLE}\nfn peek() requires Toggle { Toggle.Peek }\nfn main() { peek() given toggle() }`),
    "false",
  );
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
  const source = ATM.replace("machine atm() for ATM {", "machine atm() for ATM requires {} {");
  throwsTelos(() => load(source), "load", /machine atm requires Bank outside/);
  assert.doesNotThrow(() =>
    load(ATM.replace("machine atm() for ATM {", "machine atm() for ATM requires Bank {")),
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

impl board() for Board {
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

fn opponent(player) { if player == "black" { "white" } else { "black" } }

fn check_move(piece, from, to) {
    if from == to {
        IllegalMove("no move")
    } else if piece != -1 && piece != from {
        IllegalMove("continue the jump")
    }
}

machine game() for Game {
    state =
        | Choosing(player: String)
        | Jumping(player: String, piece: Int)
        | Over(winner: String)

    initial Choosing("black")

    Choosing(player), Move(from, to) => {
        check_move(-1, from, to)!
        if Board.Apply(from, to) { Jumping(player, to) } else { Choosing(opponent(player)) }
    }
    Jumping(player, piece), Move(from, to) => {
        check_move(piece, from, to)!
        if Board.Apply(from, to) { Jumping(player, to) } else { Choosing(opponent(player)) }
    }
    Over(_), Move(_, _) => GameOver

    Choosing(player) | Jumping(player, _), Resign => Over(opponent(player))
    Over(winner), Resign => Over(winner)

    Over(winner), Winner => (Over(winner), winner)
    Choosing(_) | Jumping(_, _), Winner => InProgress
}
`;

test("Game: an illegal first move fails and Black is still to move", () => {
  const source = `${GAME}
fn main() {
    {
        let illegal = Game.Move(4, 4)
        let before = Game.Winner
        Game.Resign
        (illegal, before, Game.Winner, Game.Move(1, 2), Board.Moves)
    } given game() given board()
}
`;
  assert.equal(
    run(source),
    '(Err(IllegalMove("no move")), Err(InProgress), Ok("white"), Err(GameOver), 0)',
  );
});

test("Game: a jump that can continue must be continued by the same piece", () => {
  const source = `${GAME}
fn main() {
    {
        let jump = Game.Move(1, 3)
        let elsewhere = Game.Move(5, 7)
        let again = Game.Move(3, 5)
        let step = Game.Move(5, 6)
        Game.Resign
        (jump, elsewhere, again, step, Game.Winner, Board.Moves)
    } given game() given board()
}
`;
  // Black jumps twice, steps, then White resigns.
  assert.equal(
    run(source),
    '(Ok(()), Err(IllegalMove("continue the jump")), Ok(()), Ok(()), Ok("black"), 3)',
  );
});

test("Game requires Board; supplying it outside game() discharges both", () => {
  const source = `${GAME}
fn play() { Game.Move(1, 2) given game() }
fn main() { play() given board() }
`;
  const program = load(source);
  assert.deepEqual(program.signature("play").requirements, ["Board"]);
  assert.deepEqual(program.signature("main").requirements, []);
  assert.equal(show(program.call("main")), "Ok(())");
});

// --- invalid transitions and rejected forms -----------------------------------------

const machineWith = (clauses, extra = "") => `
error Nope
effect Door =
    | Open -> Result<Unit, Nope>
    | Knock -> Int
    | Close
${extra}
machine door() for Door {
    state =
        | Shut
        | Ajar(times: Int)

    initial Shut

${clauses}
}
fn main() { Door.Open given door() }
`;

const DOOR = `    Shut, Open => Ajar(0)
    Ajar(_), Open => Nope
    Shut, Knock => (Shut, 0)
    Ajar(n), Knock => (Ajar(n + 1), n + 1)
    _, Close => Shut`;

test("a complete door machine loads and runs", () => {
  assert.equal(run(machineWith(DOOR)), "Ok(())");
});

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
    /the Knock clause must return \(next state, reply\), got state of door/,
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
fn entry() { session() given atm() given test_bank("1234") }
`.replace("(Authenticated(account), receipt)", "(Authenticated(account), Ok(receipt))");
  throwsTelos(() => load(source), "load", /write the reply itself, not Ok/);
});

test("a plain reply gets the layers its operation declares (§6.5, §8.3.1)", () => {
  const machine = (answer, body) => `
error A
effect Q =
    | Get -> ${answer}
machine m() for Q {
    state = Int
    initial 0
    n, Get => ${body}
}
fn main() { (Q.Get, Q.Get) given m() }
`;
  assert.equal(run(machine("Int", "(n + 1, n)")), "(0, 1)");
  assert.equal(run(machine("Result<Int, A>", "(n + 1, n)")), "(Ok(0), Ok(1))");
  assert.equal(run(machine("Int?", "(n + 1, n)")), "(Some(0), Some(1))");
  assert.equal(run(machine("Result<Int?, A>", "(n + 1, n)")), "(Ok(Some(0)), Ok(Some(1)))");
  // A payload that is itself an option or result is written whole.
  assert.equal(run(machine("Int??", "(n + 1, Some(n))")), "(Some(Some(0)), Some(Some(1)))");
  assert.equal(run(machine("Result<Int, A>?", "(n + 1, Ok(n))")), "(Some(Ok(0)), Some(Ok(1)))");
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

machine dial() for Dial {
    state = Int

    initial 0

    n, Turn(1) => (n + 1, n + 1)
}

fn main() { (Dial.Turn(1), Dial.Turn(2)) given dial() }
`;
  throwsTelos(() => load(source).call("main"), "runtime", /no transition for <op Dial.Turn\(2\)> in state 1/);
});

test("a request to the running instance is a defect; another instance is fine", () => {
  const source = `
effect Echo =
    | Ask(target: Echo) -> Int
    | Value -> Int

machine echo(value: Int) for Echo {
    state = Int

    initial value

    n, Ask(target) => (n, target.Value)
    n, Value => (n, n)
}

fn other() { (Echo.Ask(outer) given echo(2)) given echo(1) as outer }
fn own() { Echo.Ask(me) given echo(1) as me }
`;
  const program = load(source);
  assert.equal(show(program.call("other")), "1");
  throwsTelos(() => program.call("own"), "runtime", /Defect: machine echo received <op Echo.Value\(\)>/);
});

test("machine syntax errors: name, parameters, given resume, mixed forms", () => {
  throwsTelos(() => load(`effect E =\n    | A\nmachine for E {}`), "syntax", /lower-case name/);
  throwsTelos(() => load(`effect E =\n    | A\nmachine m for E {}`), "syntax", /parameter list/);
  throwsTelos(
    () => load(machineWith(DOOR.replace("_, Close => Shut", "_, Close, resume => Shut"))),
    "syntax",
    /cannot take an explicit continuation/,
  );
  throwsTelos(
    () => load(`effect E =\n    | A\nmachine m() for E {\n    effect =\n        | B\n}`),
    "syntax",
    /drop `for E` or the inline/,
  );
  throwsTelos(
    () => load(`effect E =\n    | A\nmachine m() for E {\n    state = Int\n    _, A => 0\n}`),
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

test("! unwraps Ok and leaves the enclosing function with Err; bare errors do too", () => {
  const source = `
error Odd(n: Int)

fn check(n) { if n == 3 { Odd(n) } else { n * 2 } }
fn twice(n) { check(n)! + check(n + 2)! }
fn main() { (check(2), check(3), twice(2), twice(1), Err(Odd(3)) == Err(Odd(3))) }
`;
  assert.equal(run(source), "(Ok(4), Err(Odd(3)), Ok(12), Err(Odd(3)), true)");
});
