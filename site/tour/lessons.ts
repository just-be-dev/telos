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

const approval = `effect Approval =
    | Wait(version: String) -> Bool`;
const review = `fn main() {
    let ready = Approval.Wait("v1.2")
    if ready { "shipped" } else { "held" }
}`;
const lookup = `error Missing

fn price(id: Int) -> Result<Int, Missing> {
    if id == 1 { 20 } else { Missing }
}`;

const first: Lesson = {
  slug: "",
  group: "Start here",
  title: "Should we ship?",
  intro: "Version 1.2 is ready. Choose `true` to ship it or `false` to hold it.",
  explanation:
    "The program has paused at `Approval.Wait`. This is an effect: a request for someone else to supply a value. You’re the handler. Your answer becomes `ready` and the program continues.",
  challenge:
    "Choose an answer, then press Run and try the other one. Which branch of `if` runs each time?",
  source: `${approval}\n\n${review}`,
};

export const lessons: ReadonlyArray<Lesson> = [
  first,
  {
    slug: "values",
    group: "Basics",
    title: "Values and names",
    intro:
      "How many seats are in a theatre with six rows of seven seats? Give each number a name with `let` and multiply them.",
    explanation:
      "The last expression is the result. Here it’s a tuple: a pair of values in parentheses. You get the seat count and the answer to a question: is the layout square?",
    challenge: "Change `rows` to `7`. Watch both parts of the result update as you edit.",
    source: `let rows = 6
let seats = 7
(rows * seats, rows == seats)`,
  },
  {
    slug: "choices",
    group: "Basics",
    title: "Making a choice",
    intro:
      "A party of four wants tickets. We need a message that depends on how many seats are left.",
    explanation:
      "The comparison produces a `Bool`, either `true` or `false`. Just like the multiplication in the last lesson, `if` produces a value. You can give it a name and use it later.",
    challenge: "Set `left` to `4`, then replace `>=` with `>`. Would the last group get in?",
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
      "We have two theatres. Rather than work out capacity by hand for each one, put the calculation in a function with `fn`.",
    explanation:
      "Each call gives `rows` and `seats` fresh values. `Int` means integer, and `-> Int` tells us what comes back. For a program of definitions, the tour calls `main()` for you.",
    challenge:
      "Add a third call inside `main` for a theatre with ten rows of eight seats. Can you get `142`?",
    source: `fn capacity(rows: Int, seats: Int) -> Int {
    rows * seats
}

fn main() {
    capacity(6, 7) + capacity(4, 5)
}`,
  },
  {
    slug: "patterns",
    group: "Basics",
    title: "Pattern matching",
    intro:
      "Two reviewers cast their votes. Instead of nesting one `if` inside another, list the possible pairs of votes.",
    explanation:
      "`match` tries patterns from top to bottom. The first one that fits decides the result. The `|` lets two different pairs share the same answer.",
    challenge:
      "Change the votes to get a unanimous decision. Then replace the last pattern with `_`, which matches anything.",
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
      "A stage can be round or rectangular. Each shape needs different measurements. A union lets us say exactly which ones.",
    explanation:
      "`Circle` and `Rect` construct values of type `Shape`. Matching a constructor also unpacks its contents. In the second arm, `w` and `h` are the two sides.",
    challenge: "Replace `Rect(3, 4)` with `Circle(3)`. What width does the round stage need?",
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
      "How many tickets can we sell? The venue knows how many seats are free. Our script just needs a way to ask.",
    explanation:
      "The effect declares an operation, `Free`, and the type of answer it needs, `Int`. Without a handler in the program, Telos asks the host running it. In this tour, that’s your browser.",
    challenge:
      "Answer `42`. Now replace `n > 0` with `Seats.Free`. Try giving a different answer each time.",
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
    intro:
      "Back to the release. How would you test the “held” branch without someone sitting at the keyboard?",
    explanation:
      "`impl` defines a handler. This one answers every request with the same vote. `given` installs it just for the expression on its left. The call to `Approval.Wait` hasn’t changed.",
    challenge:
      "Change `vote(false)` to `vote(true)`. Then remove the whole `given` clause to take the decision back yourself.",
    source: `${approval}

impl vote(answer: Bool) for Approval {
    Wait(_) => answer
}

fn main() {
    let ready = Approval.Wait("v1.2") given vote(false)
    if ready { "shipped" } else { "held" }
}`,
  },
  {
    slug: "state",
    group: "Effects",
    title: "Shared state",
    intro:
      "A ticket dispenser needs to remember the last number it gave out. A handler can keep that memory private.",
    explanation:
      "`mut` makes `current` changeable. Each call to `Next` saves its old value, increments it and returns the old value. Both calls to `pair()` use the same handler.",
    challenge: "Start the counter at `100`. Predict the second pair before you look at the result.",
    source: LANDING_SOURCE,
  },
  {
    slug: "machines",
    group: "Effects",
    title: "State machines",
    intro:
      "A turnstile has two states. A ticket unlocks it. One person can pass before it locks again.",
    explanation:
      "A `machine` handles effects by matching the current state and the operation together. `initial` sets the starting state. Each `Pass` rule returns a pair: the next state and the answer for the caller.",
    challenge: "Remove `Gate.Ticket`. Can either person get through? Then try starting in `Open`.",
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
      "There’s a price for ticket 1, but ticket 2 doesn’t exist. A missing price is different from a free ticket.",
    explanation:
      "`Result<Int, Missing>` tells callers about both possibilities. The `!` unwraps a success so we can multiply it. On failure, it sends the error straight out of `total` instead.",
    challenge:
      "Change the second call to `total(1)`. Then change the price to zero and compare that result with a missing ticket.",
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
      "The box office wants to show a fallback price when the lookup fails. This time we’ll handle the error right here.",
    explanation:
      "`catch` matches errors from the block on its left. If the price exists we keep it. If `!` raises `Missing`, the matching arm provides a replacement. Either way, `quote` returns an integer.",
    challenge:
      "Give `quote` a second parameter for the fallback price. Open your version in the REPL and try a few more calls.",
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
