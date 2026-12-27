// Starter examples. Each is a sequence of inputs: choosing one loads the first
// into the editor, and each successful run loads the next. All are editable.

export interface Example {
  readonly id: string;
  readonly title: string;
  readonly blurb: string;
  readonly steps: ReadonlyArray<string>;
  /** Every step is meant to fail, so the next one loads even after an error. */
  readonly expectsErrors?: boolean;
}

export const EXAMPLES: ReadonlyArray<Example> = [
  {
    id: "basics",
    title: "Expressions",
    blurb: "Expressions, bindings, tuples and conditional values.",
    steps: [
      "1 + 2 * 3",
      `let width = 6
let height = 7
(width * height, width == height)`,
      `let n = 15
n > 10 ? "big" ?? "small"`,
    ],
  },
  {
    id: "functions",
    title: "Functions",
    blurb: "Define once, call in later inputs.",
    steps: [
      `fn square(n) {
    n * n
}`,
      "square(12)",
      `fn sum_squares(a, b) {
    square(a) + square(b)
}`,
      "sum_squares(3, 4)",
    ],
  },
  {
    id: "match",
    title: "match",
    blurb: "Literals, tuples, or-patterns, and a fallback.",
    steps: [
      `fn sign(n) {
    match n {
        0 => "zero"
        n => match {
            n > 0 => "positive"
            _ => "negative"
        }
    }
}

fn both(pair) {
    match pair {
        (true, true) => 2
        (true, false) | (false, true) => 1
        (false, false) => 0
    }
}`,
      `(sign(0), sign(5), sign(-2), both((true, false)), both((false, false)))`,
    ],
  },
  {
    id: "data",
    title: "Records and unions",
    blurb: "Tagged unions, spreads, records, Option, and a union answered by you.",
    steps: [
      `type Shape =
    | Circle(radius: Int)
    | Rect(w: Int, h: Int)

type Drawing =
    | ..Shape
    | Blank

fn area(s: Shape) -> Int {
    match s {
        Circle(r) => 3 * r * r
        Rect(w, h) => w * h
    }
}

fn describe(d: Drawing) -> String {
    match d {
        Circle(_) => "circle"
        Rect(_, _) => "rect"
        Blank => "blank"
    }
}`,
      `(area(Circle(2)), describe(Rect(3, 4)), describe(Blank))`,
      `let ada = { name: "Ada", langs: ["Telos", "Rust"] }
{ ..ada, name: "Grace" }`,
      `fn positive(n: Int) -> Int? {
    match {
        n > 0 => Some(n)
        _ => None
    }
}`,
      `(positive(3), positive(-1), positive(0) ?? 7)`,
      `effect Canvas =
    | Pick(prompt: String) -> Shape`,
      `// Answer with a shape, e.g. Rect(3, 4)
let s = Canvas.Pick("a shape?")
{ shape: s, area: area(s) }`,
    ],
  },
  {
    id: "lists",
    title: "Lists and indexing",
    blurb: "List.filled, xs[i], List.get, updates through mut, and .. in lists.",
    steps: [
      `// Indices start at 0. A [ at the start of a line begins a list literal.
let zeros = List.filled(3, 0)
mut grid = List.filled(2, List.filled(3, 0))
grid[0][1] = 7
let row = grid[1]
(grid[0][1], row[1], List.get(zeros, 3))`,
      `// An update replaces the value in one binding; copies keep theirs.
let original = [1, 2, 3]
mut copy = original
copy[0] = 99
(original, copy, List.get(copy, -1))`,
      `fn replaced<T>(xs: List<T>, i: Int, v: T) -> List<T> {
    mut out = xs
    out[i] = v
    out
}`,
      `// Out of range is a runtime error at the [: try index 3.
replaced(["a", "b", "c"], 1, "B")`,
      `// .. puts the items of a list into another, and stands for any items in a pattern.
fn without_ends(xs: List<String>) -> List<String> {
    match xs {
        [_, ..between, _] => between
        _ => []
    }
}`,
      `let word = ["a", "b", "c"]
without_ends([..word, "d", ..word])`,
    ],
  },
  {
    id: "ranges",
    title: "Ranges",
    blurb: "Inclusive a..b in for loops and match arms, and a range from you.",
    steps: [
      `// a..b includes both ends; 3..1 is empty. .. binds looser than + and *.
mut total = 0
for n in 1..2 * 5 {
    total = total + n
}
(total, 0..0, 3..1, 1..0 == 2..0)`,
      `fn size(n: Int) -> String {
    match n {
        -9..-1 => "negative digit"
        0 => "zero"
        1..9 => "digit"
        10..99 | 100..999 => "small"
        _ => "large"
    }
}`,
      `(size(-3), size(0), size(7), size(500), size(1000))`,
      `effect Pick =
    | Span(prompt: String) -> Range

fn sum(r: Range) -> Int {
    mut t = 0
    for n in r {
        t = t + n
    }
    t
}`,
      `// Answer with a range, e.g. -2..5
let r = Pick.Span("which integers?")
(r, sum(r))`,
    ],
  },
  {
    id: "effects",
    title: "Effects and handlers",
    blurb: "Declare an effect, implement it, and handle it with `given`.",
    steps: [
      `effect Counter =
    | Next -> Int

impl CountingFrom(start: Int) for Counter {
    mut current = start

    Next => {
        let value = current
        current = current + 1
        value
    }
}

fn pair() -> (Int, Int) {
    (Counter.Next, Counter.Next)
}`,
      "pair() given CountingFrom(10)",
      `(pair(), pair()) given CountingFrom(100)`,
    ],
  },
  {
    id: "host",
    title: "Ask the host",
    blurb: "An unhandled effect pauses and asks you for the answer.",
    steps: [
      `effect Approval =
    | Wait(text: String) -> Bool

fn review(text: String) {
    let approved = Approval.Wait(text)
    match {
        approved => (text, "shipped")
        _ => (text, "held")
    }
}`,
      `review("v1.2")`,
    ],
  },
  {
    id: "machine",
    title: "A state machine",
    blurb: "An ATM with std/machine: states, failures and `!`.",
    steps: [
      `import std/machine {Machine, or_stay}

error BankError
error NotAuthenticated

effect Bank =
    | Authenticate(pin: String) -> Result<Int, BankError>
    | Withdraw(account: Int, amount: Int) -> Result<(Int, Int), BankError>

effect ATM =
    | Authenticate(pin: String) -> Result<Unit, BankError>
    | Withdraw(amount: Int) -> Result<(Int, Int), BankError | NotAuthenticated>
    | Logout -> Unit

type Atm = Locked | Authenticated(account: Int)

fn atm<A>(state: Atm, request: Effect<ATM, A>) -> (Atm, A) requires Bank {
    match (state, request) {
        (Locked, ATM.Authenticate(pin)) => or_stay(state) {
            let account = Bank.Authenticate(pin)!
            (Authenticated(account), ())
        }
        (Authenticated(account), ATM.Withdraw(amount)) => or_stay(state) {
            let receipt = Bank.Withdraw(account, amount)!
            (state, receipt)
        }
        (Locked, ATM.Withdraw(_)) => (state, Err(NotAuthenticated))
        (Authenticated(_), ATM.Authenticate(_)) => (state, Ok(()))
        (_, ATM.Logout) => (Locked, ())
    }
}

impl TestBank(pin: String) for Bank {
    Authenticate(provided) => match {
        provided == pin => 7
        _ => BankError
    }
    Withdraw(account, amount) => Ok((account, amount))
}`,
      `fn session() {
    ATM.Authenticate("1234")!
    let receipt = ATM.Withdraw(50)!
    ATM.Logout
    receipt
}`,
      'session() given { Machine<ATM>(Locked, atm), TestBank("1234") }',
      `// Withdrawing while Locked fails, and the machine stays Locked.
fn locked() {
    ATM.Withdraw(50)
}`,
      `locked() given { Machine<ATM>(Locked, atm), TestBank("1234") }`,
    ],
  },
  {
    id: "recovery",
    title: "Error sets and recovery",
    blurb: "Name a set of errors, propagate with !, recover by matching the result.",
    steps: [
      `error Io {
    Missing(path: String)
    Denied
}
error Gone
error Lookup = ..Io | Gone`,
      `fn open(n: Int) -> Result<Int, Lookup> {
    match n {
        0 => Missing("notes.txt")
        1 => Denied
        2 => Gone
        _ => n
    }
}`,
      `// A guarded arm never counts toward coverage; the unguarded one does.
fn safe(n: Int) -> Result<Int, Gone> {
    match ({
        let v = open(n)!
        v * 10
    }) {
        Ok(value) => value
        Err(Missing(p)) ?> p == "notes.txt" => -1
        Err(Missing(_)) => -2
        Err(Denied as e) => Gone caused_by e
        Err(e) => e
    }
}`,
      "(safe(4), safe(0), safe(1), safe(2))",
      `match open(3) {
    Ok(value) => value
    Err(_) => 0
}`,
    ],
  },
  {
    id: "errors",
    title: "Errors",
    blurb: "See syntax, name and type errors with positions.",
    expectsErrors: true,
    steps: ["1 +", "undefined_name + 1", `"a" + "b"`],
  },
  {
    id: "slow",
    title: "Slow program (try Stop)",
    blurb: "Exponential fib: press Stop, or wait for the timeout.",
    steps: [
      `fn fib(n) {
    match {
        n < 2 => n
        _ => fib(n - 1) + fib(n - 2)
    }
}`,
      "fib(10)",
      "fib(45)",
    ],
  },
];
