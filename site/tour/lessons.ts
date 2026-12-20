import { LANDING_SOURCE } from "../source.ts";

export interface Lesson {
  readonly slug: string;
  readonly group: string;
  readonly title: string;
  readonly intro: string;
  readonly explanation: string;
  readonly challenge: string;
  readonly source: string;
}

const greeter = `effect Host =
    | AskName -> String`;
const greet = `fn main() {
    let name = Host.AskName
    "Hello, {name}!"
}`;
const lookup = `error Missing

fn price(id: Int) -> Result<Int, Missing> {
    if id == 1 { 20 } else { Missing }
}`;

const first: Lesson = {
  slug: "",
  group: "Start here",
  title: "What is an effect?",
  intro:
    "Programs need to talk to the outside world. Usually the way that happens is hidden from you. Telos makes it explicit.",
  explanation:
    "An effect is a declaration of something that will happen outside a function’s control. It happens either in the host, as here where the JS runs it, or somewhere else in the program. `Host.AskName` is an effect. The host here is this page, so you supply the value, and it becomes `name`.",
  challenge:
    "Answer `Host.AskName` with a name, like `Ada`, then press Run. Plain text is a String, so quotes are optional. Try a different name. What does the program return each time?",
  source: `${greeter}\n\n${greet}`,
};

export const lessons: ReadonlyArray<Lesson> = [
  first,
  {
    slug: "values",
    group: "Basics",
    title: "Values and names",
    intro:
      "`let` gives a value a name. Write `let name = value`, then use the name on any later line in place of the value.",
    explanation:
      "The last expression is the result. Here it’s a tuple, two values in parentheses: the product `rows * seats`, and the `Bool` from comparing `rows` with `seats`.",
    challenge: "Change `rows` to `7`. Both parts of the result update.",
    source: `let rows = 6
let seats = 7
(rows * seats, rows == seats)`,
  },
  {
    slug: "choices",
    group: "Basics",
    title: "Conditionals",
    intro:
      "`if` picks one of two blocks to run, depending on a condition. The condition must be a `Bool`, either `true` or `false`.",
    explanation:
      "A comparison such as `left >= party` produces a `Bool`. `if` is an expression, so the block it picks supplies its value. Both blocks must give the same type, and here the value is named `message`.",
    challenge: "Set `left` to `4`, then replace `>=` with `>`. Which message do you get?",
    source: `let left = 6
let party = 4
let message = if left >= party {
    "come in"
} else {
    "join the waitlist"
}
message`,
  },
  {
    slug: "functions",
    group: "Basics",
    title: "Functions",
    intro:
      "A function names a calculation so you can reuse it. Define one with `fn`, list its parameters with their types, and give the return type after `->`.",
    explanation:
      "`add` takes two `Int` parameters and returns an `Int`. Call it with `add(2, 3)`. A function can also take another function as an argument. When the last argument is a function, write it in braces after the parentheses, as in `twice(5) { x => x * 3 }`. That is the same as `twice(5, fn(x) { x * 3 })`. This is called a trailing closure. If a program only defines functions, the tour calls `main()` for you.",
    challenge: "Change the trailing closure to `x => x + 10`. What does `twice(5)` give now?",
    source: `fn add(a: Int, b: Int) -> Int {
    a + b
}

fn twice(n: Int, f: fn(Int) -> Int) -> Int {
    f(f(n))
}

fn main() {
    (add(2, 3), twice(5) { x => x * 3 })
}`,
  },
  {
    slug: "patterns",
    group: "Basics",
    title: "Pattern matching",
    intro: "Two reviewers each vote. Instead of nesting `if`s, list the possible pairs of votes.",
    explanation:
      "`match` tries patterns from top to bottom, and the first one that fits decides the result. `|` lets two patterns share one answer.",
    challenge:
      "Change the votes so the result is unanimous. Then replace the last pattern with `_`, which matches anything.",
    source: `let votes = (true, false)
match votes {
    (true, true) => "ship"
    (true, false) | (false, true) => "discuss"
    (false, false) => "hold"
}`,
  },
  {
    slug: "unions",
    group: "Basics",
    title: "Tagged unions",
    intro:
      "A stage is round or rectangular, and each shape has different measurements. A union lets you say which measurements go with which shape.",
    explanation:
      "`Circle` and `Rect` build values of type `Shape`. Matching a constructor also unpacks its contents. In the second arm, `w` and `h` are the width and height.",
    challenge: "Replace `Rect(3, 4)` with `Circle(3)`. What width does the round stage have?",
    source: `type Shape =
    | Circle(radius: Int)
    | Rect(width: Int, height: Int)

fn width(shape: Shape) -> Int {
    match shape {
        Circle(r) => 2 * r
        Rect(w, h) => w
    }
}

fn main() { width(Rect(3, 4)) }`,
  },
  {
    slug: "effects",
    group: "Effects",
    title: "Ask the host",
    intro:
      "How many tickets can we sell? Only the venue knows how many seats are free, so the script has to get that number from outside.",
    explanation:
      "The effect declares an operation, `Free`, and the type of its answer, `Int`. With no handler in the program, the request goes to the host. In this tour the host is your browser.",
    challenge:
      "Answer `42`. Then replace `n > 0` with `Seats.Free` and answer with a different number each time.",
    source: `effect Seats =
    | Free -> Int

fn main() {
    let n = Seats.Free
    (n, n > 0)
}`,
  },
  {
    slug: "handlers",
    group: "Effects",
    title: "Install a handler",
    intro: "Back to the greeting. How do you test it without someone typing a name?",
    explanation:
      "`impl` defines a handler. This one answers every request with the same name. `given` installs it for the expression on its left only. The `Host.AskName` call is unchanged.",
    challenge:
      "Change the name passed to `fixed`. Then remove the `given` clause to answer it yourself again.",
    source: `${greeter}

impl fixed(answer: String) for Host {
    AskName => answer
}

fn main() {
    let name = Host.AskName given fixed("Ada")
    "Hello, {name}!"
}`,
  },
  {
    slug: "state",
    group: "Effects",
    title: "Shared state",
    intro:
      "A ticket dispenser has to remember the last number it gave out. A handler can hold that state privately.",
    explanation:
      "`mut` makes `current` changeable. Each `Next` call increments it and returns the old value. Both calls in `pair()` use the same handler.",
    challenge:
      "Start the counter at `100`. Work out the second pair before you look at the result.",
    source: LANDING_SOURCE,
  },
  {
    slug: "machines",
    group: "Effects",
    title: "State machines",
    intro:
      "A turnstile has two states. A ticket unlocks it, one person can pass, and then it locks again.",
    explanation:
      "A `machine` handles effects by matching on the current state and the operation together. `initial` sets the starting state. Each `Pass` rule returns a pair: the next state and the answer to the caller.",
    challenge: "Remove `Gate.Ticket`. Does either person get through? Then try starting in `Open`.",
    source: `effect Gate =
    | Ticket -> Unit
    | Pass -> Bool

machine gate() for Gate {
    state =
        | Locked
        | Open
    initial Locked

    _, Ticket => Open
    Open, Pass => (Locked, true)
    Locked, Pass => (Locked, false)
}

fn visit() {
    Gate.Ticket
    (Gate.Pass, Gate.Pass)
}

fn main() { visit() given gate() }`,
  },
  {
    slug: "errors",
    group: "Errors",
    title: "Passing errors on",
    intro:
      "Ticket 1 has a price, but ticket 2 doesn’t exist. A missing price is not the same as a free ticket.",
    explanation:
      "`Result<Int, Missing>` tells callers about both outcomes. `!` unwraps a success so it can be multiplied. On failure, it returns the error from `total` immediately.",
    challenge:
      "Change the second call to `total(1)`. Then set the price to zero and compare that with a missing ticket.",
    source: `${lookup}

fn total(id: Int) -> Result<Int, Missing> {
    let each = price(id)!
    each * 2
}

fn main() { (total(1), total(2)) }`,
  },
  {
    slug: "recovery",
    group: "Errors",
    title: "Recovering with catch",
    intro:
      "The box office should show a fallback price when the lookup fails. Here the error is handled on the spot.",
    explanation:
      "`catch` matches errors from the block on its left. If the price exists, it is kept. If `!` raises `Missing`, the matching arm supplies a replacement. Either way `quote` returns an integer.",
    challenge:
      "Give `quote` a second parameter for the fallback price. Open it in the REPL and try a few more calls.",
    source: `${lookup}

fn quote(id: Int) -> Int {
    { price(id)! } catch {
        Missing => 15
    }
}

fn main() { (quote(1), quote(2)) }`,
  },
];

export const pathFor = (lesson: Lesson) =>
  lesson.slug === "" ? "/tour/" : `/tour/${lesson.slug}/`;
