// Grouped machine clauses and alias state patterns (spec §6.5, acceptance
// table §12.27). A group is source sugar: it must dispatch, check and fail
// exactly like the paired clauses it expands to.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, formatValue, TelosError, Tuple, ok } from "telos-js";

const ATM = readFileSync(new URL("../examples/atm.telos", import.meta.url), "utf8");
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

const PAIRED_BODY = ATM.slice(ATM.indexOf("    Locked, Authenticate(pin)"), ATM.indexOf("}\n\nfn session"));

/** Replace the ATM machine's clauses (everything after `initial Locked`). */
const atmWith = (clauses) => ATM.replace(PAIRED_BODY, `${clauses}\n`);

// The grouped ATM of §6.5, with `Authenticate(_) => s` returning the matched state.
const GROUPED = `    Locked {
        Authenticate(pin) => {
            let account = Bank.Authenticate(pin)!
            Authenticated(account)
        }
        Withdraw(_) => NotAuthenticated
    }
    Authenticated(account) as s {
        Withdraw(amount) => {
            let receipt = Bank.Withdraw(account, amount)!
            (s, receipt)
        }
        Authenticate(_) => s
    }
    _, Logout => Locked`;

// Its expansion, written as paired clauses in the same order.
const EXPANDED = `    Locked, Authenticate(pin) => {
        let account = Bank.Authenticate(pin)!
        Authenticated(account)
    }
    Locked, Withdraw(_) => NotAuthenticated
    Authenticated(account) as s, Withdraw(amount) => {
        let receipt = Bank.Withdraw(account, amount)!
        (s, receipt)
    }
    Authenticated(account) as s, Authenticate(_) => s
    _, Logout => Locked`;

const FLOWS = `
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
fn entry() { flows() given atm() given test_bank("1234") }
`;

const outcomes = (clauses) => {
  const program = load(atmWith(clauses) + FLOWS);
  return {
    offline: show(program.call("offline")),
    entry: show(program.call("entry")),
    main: program.signature("main").requirements,
    session: program.signature("session").requirements,
  };
};

test("§6.5 grouped ATM: same answers and requirements as the paired original", () => {
  const paired = outcomes(PAIRED_BODY.trimEnd());
  assert.deepEqual(outcomes(GROUPED), paired);
  assert.deepEqual(outcomes(EXPANDED), paired);
  assert.equal(
    paired.entry,
    "(Err(NotAuthenticated), Err(BankError), Ok(()), Ok(()), Ok((7, 7)), Err(NotAuthenticated))",
  );
  assert.deepEqual(paired.main, ["Bank"]);
});

test("a grouped Bank failure reaches the caller and leaves the state unchanged", () => {
  const source = `${atmWith(GROUPED)}
impl picky_bank() for Bank {
    Authenticate(_) => Ok(7)
    Withdraw(account, amount) => if amount > 10 { Err(BankError) } else { Ok((account, amount)) }
}
fn flow() {
    ATM.Authenticate("1")!
    let refused = ATM.Withdraw(50)
    (refused, ATM.Withdraw(5)!)
}
fn entry() { flow() given atm() given picky_bank() }
`;
  assert.equal(show(load(source).call("entry")), "Ok((Err(BankError), (7, 5)))");
});

test("host suspension and cancellation inside a group clause", () => {
  const program = load(atmWith(GROUPED));
  let s = program.start("main", [], { capabilities: ["Bank"] });
  assert.equal(s.request.op, "Authenticate");
  s = s.resume(ok(3n));
  assert.equal(s.request.op, "Withdraw");
  assert.deepEqual(s.request.args, [3n, 50n]);
  assert.equal(show(s.resume(ok(new Tuple([3n, 50n]))).value), "Ok((3, 50))");
  s = program.start("main", [], { capabilities: ["Bank"] }).resume(ok(3n));
  assert.equal(s.cancel().status, "cancelled");
  throwsTelos(() => s.resume(ok(0n)), "host", /already cancelled/);
});

// --- mixing and order ---------------------------------------------------------------

test("groups and paired clauses mix freely; clause order is the expanded source order", () => {
  // A paired clause between two groups.
  const mixed = `    Locked {
        Withdraw(_) => NotAuthenticated
    }
    Authenticated(account), Withdraw(amount) => {
        let receipt = Bank.Withdraw(account, amount)!
        (Authenticated(account), receipt)
    }
    _ {
        Authenticate(pin) => Authenticated(Bank.Authenticate(pin)!)
        Logout => Locked
    }`;
  assert.deepEqual(outcomes(mixed), outcomes(PAIRED_BODY.trimEnd()));
  // An earlier paired clause shadows a later group clause, and the message names the group.
  throwsTelos(
    () => load(atmWith(`    _, Logout => Locked\n${GROUPED.replace("Authenticate(_) => s", "Authenticate(_) => s\n        Logout => Locked")}`)),
    "load",
    /Logout clause in the group Authenticated\(account\) as s \{…\} is unreachable/,
  );
  throwsTelos(
    () => load(atmWith(GROUPED.replace("Withdraw(_) => NotAuthenticated", "Withdraw(_) => NotAuthenticated\n        Withdraw(_) => Locked"))),
    "load",
    /Withdraw clause in the group Locked \{…\} is unreachable/,
  );
  throwsTelos(
    () => load(atmWith(`    _, Withdraw(_) => NotAuthenticated\n${GROUPED}`)),
    "load",
    /Withdraw clause in the group Locked \{…\} is unreachable/,
  );
});

test("coverage with groups only is the coverage of the expansion", () => {
  const noLockedWithdraw = GROUPED.replace("        Withdraw(_) => NotAuthenticated\n", "");
  throwsTelos(
    () => load(atmWith(noLockedWithdraw)),
    "load",
    /does not handle ATM.Withdraw\(_\) in state Locked/,
  );
  throwsTelos(
    () => load(atmWith(EXPANDED.replace("    Locked, Withdraw(_) => NotAuthenticated\n", ""))),
    "load",
    /does not handle ATM.Withdraw\(_\) in state Locked/,
  );
});

// --- scope and aliases --------------------------------------------------------------

test("the head's binders and alias are visible in every group clause", () => {
  const source = `
effect Tally =
    | Add(n: Int) -> Int
    | Peek -> (Int, Int)
    | Reset

machine tally() for Tally {
    state =
        | Empty
        | Counting(total: Int, steps: Int)

    initial Empty

    Empty as s {
        Add(n) => (Counting(n, 1), n)
        Peek => (s, (0, 0))
    }
    Counting(total, steps) as s {
        Add(n) => (Counting(total + n, steps + 1), total + n)
        Peek => (s, (total, steps))
    }
    _ {
        Reset => Empty
    }
}

fn main() {
    {
        let before = Tally.Peek
        Tally.Add(2)
        Tally.Add(5)
        let mid = Tally.Peek
        Tally.Reset
        (before, mid, Tally.Peek)
    } given tally()
}
`;
  assert.equal(show(load(source).call("main")), "((0, 0), (7, 2), (0, 0))");
});

test("a head alias over alternatives: A as s | B as s and (A | B) as s", () => {
  const machine = (head) => `
effect Light =
    | Toggle -> Int
    | Look -> Int

machine light() for Light {
    state =
        | Off
        | Dim(level: Int)
        | On(level: Int)

    initial Off

    Off, Toggle => (On(9), 9)
    ${head} {
        Toggle => (Off, 0)
    }
    Off, Look => (Off, 0)
    Dim(level) as s | On(level) as s, Look => (s, level)
}

fn main() { (Light.Look, Light.Toggle, Light.Look, Light.Toggle, Light.Look) given light() }
`;
  assert.equal(show(load(machine("Dim(_) as s | On(_) as s")).call("main")), "(0, 9, 9, 0, 0)");
  assert.equal(show(load(machine("(Dim(_) | On(_)) as s")).call("main")), "(0, 9, 9, 0, 0)");
  throwsTelos(() => load(machine("Dim(_) | On(_) as s")), "load", /bind the same names/);
});

test("the head and an operation pattern binding one name is a duplicate", () => {
  throwsTelos(
    () => load(atmWith(GROUPED.replace("Withdraw(amount) =>", "Withdraw(account) =>"))),
    "load",
    /account is bound twice/,
  );
  throwsTelos(
    () => load(atmWith(EXPANDED.replace("as s, Withdraw(amount)", "as account, Withdraw(amount)"))),
    "load",
    /account is bound twice/,
  );
});

test("argument components take aliases; the operation pattern as a whole does not", () => {
  const aliased = load(
    atmWith(
      EXPANDED.replace("Locked, Withdraw(_) => NotAuthenticated", "Locked, Withdraw(_ as m) => if m > 0 { NotAuthenticated } else { NotAuthenticated }"),
    ),
  );
  assert.equal(show(aliased.call("offline")), "(Ok((7, 50)), (Err(BankError), Err(NotAuthenticated)))");
  throwsTelos(
    () => load(atmWith(EXPANDED.replace("Locked, Withdraw(_) =>", "Locked, Withdraw(_) as o =>"))),
    "syntax",
    /operation pattern cannot take `as`/,
  );
  throwsTelos(
    () => load(atmWith(GROUPED.replace("Withdraw(_) =>", "Withdraw(_) as o =>"))),
    "syntax",
    /operation pattern cannot take `as`/,
  );
});

// --- rejected forms -----------------------------------------------------------------

test("empty and nested groups, state patterns and with resume inside a group are rejected", () => {
  throwsTelos(() => load(atmWith(`    Locked {\n    }\n${EXPANDED}`)), "syntax", /at least one clause/);
  throwsTelos(
    () => load(atmWith(`    _ {\n        Locked {\n            Logout => Locked\n        }\n    }\n${EXPANDED}`)),
    "syntax",
    /cannot be nested/,
  );
  throwsTelos(
    () => load(atmWith(`    _ {\n        Locked, Logout => Locked\n    }\n${EXPANDED}`)),
    "syntax",
    /takes no state pattern/,
  );
  throwsTelos(
    () => load(atmWith(GROUPED.replace("Authenticate(_) => s", "Authenticate(_), resume => s"))),
    "syntax",
    /cannot take an explicit continuation/,
  );
  throwsTelos(
    () => load(atmWith(`    Locked Logout => Locked\n${EXPANDED}`)),
    "syntax",
    /Expected ',' \(a clause\) or '\{' \(a clause group\)/,
  );
});

test("initial ends at its line; `initial Locked as s` is rejected", () => {
  // `initial Locked` followed by a group head on the next line.
  const grouped = atmWith(GROUPED);
  assert.ok(grouped.includes("initial Locked\n\n    Locked {"));
  assert.equal(
    show(load(grouped.replace("initial Locked\n\n", "initial Locked\n")).call("offline")),
    "(Ok((7, 50)), (Err(BankError), Err(NotAuthenticated)))",
  );
  throwsTelos(
    () => load(grouped.replace("initial Locked", "initial Locked as s")),
    "syntax",
    /Expected a new line but found 'as'/,
  );
  // A pipeline continuation still continues `initial` across lines.
  const piped = `
effect Count =
    | Get -> Int

fn double(n) { n * 2 }

machine count() for Count {
    state = Int

    initial 21
        |> double

    n {
        Get => (n, n)
    }
}

fn main() { Count.Get given count() }
`;
  assert.equal(show(load(piped).call("main")), "42");
});

test("a group clause calling its own machine is a defect, as for a paired clause", () => {
  const source = `
effect Echo =
    | Ask(target: Echo) -> Int
    | Value -> Int

machine echo(value: Int) for Echo {
    state = Int

    initial value

    n {
        Ask(target) => (n, target.Value)
        Value => (n, n)
    }
}

fn other() { (Echo.Ask(outer) given echo(2)) given echo(1) as outer }
fn own() { Echo.Ask(me) given echo(1) as me }
`;
  const program = load(source);
  assert.equal(show(program.call("other")), "1");
  throwsTelos(() => program.call("own"), "runtime", /Defect: machine echo received <op Echo.Value\(\)>/);
});

test("match in a clause body sees the machine's private states; functions do not", () => {
  const source = `
effect Door =
    | Flip -> Int

machine door() for Door {
    state =
        | Shut
        | Open(times: Int)

    initial Shut

    s, Flip => match s {
        Shut => (Open(1), 1)
        Open(n) => (Shut, n)
    }
}

fn main() { (Door.Flip, Door.Flip) given door() }
`;
  assert.equal(show(load(source).call("main")), "(1, 1)");
  throwsTelos(
    () => load(source.replace("Open(n) => (Shut, n)", "Open(n) => (Shut, n)\n        Gone => (Shut, 0)")),
    "load",
    /Unknown constructor Gone/,
  );
  throwsTelos(
    () => load(`${source}\nfn peek(x) {\n    match x {\n        Shut => 1\n        _ => 0\n    }\n}`),
    "load",
    /Unknown constructor Shut/,
  );
  throwsTelos(
    () => load(source.replace("        Open(n) => (Shut, n)\n", "")),
    "load",
    /does not cover Open\(_\)/,
  );
});
