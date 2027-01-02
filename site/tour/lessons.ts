import { conditionals } from "./choices.ts";
import type { Section } from "./Explorer.ts";
import { functions } from "./functions.ts";
import { generics } from "./generics.ts";
import { mutability } from "./mutability.ts";
import { patterns } from "./patterns.ts";
import { recovery } from "./recovery.ts";
import { testing } from "./testing.ts";
import { ui } from "./ui.ts";

export interface Lesson {
  readonly slug: string;
  readonly group: string;
  readonly title: string;
  readonly intro: string;
  readonly explanation: string;
  readonly challenge: string;
  readonly source: string;
  /** The program draws, so a live view takes the place of the output. */
  readonly live?: boolean;
  /** Pieces of syntax to step through, under the editor. */
  readonly sections?: ReadonlyArray<Section>;
}

const greeter = `effect Host =
    | AskName -> String`;
const greet = `fn main() {
    let name = Host.AskName
    "Hello, {name}!"
}`;
const lookup = `error Missing

fn price(id: Int) -> Result<Int, Missing> {
    id == 1 ? 20 ?? Missing
}`;

const first: Lesson = {
  slug: "",
  group: "Start here",
  title: "What is an effect?",
  intro:
    "An effect is a set of operations a function can call without knowing how they are carried out. `effect Host` declares one operation, `AskName`, which returns a `String`.",
  explanation:
    "`main` calls `Host.AskName` and gets a name back. Where the name comes from is decided outside `main`: a handler elsewhere in the program can supply it, and if there is none the call goes to the host, the app running the script. This program has no handler and the host is this page, so it pauses and asks you.",
  challenge:
    "Type a name, like `Ada`, in the Output pane and press Answer. Plain text is a String, so quotes are optional. Press Run to be asked again and give a different name. What does the program return each time?",
  source: `${greeter}\n\n${greet}`,
};

export const lessons: ReadonlyArray<Lesson> = [
  first,
  {
    slug: "values",
    group: "Basics",
    title: "Values and names",
    intro:
      "`let` gives a value a name. Write `let name = value`, and later lines in the same block can use the name instead of the value.",
    explanation:
      "The last expression is the result. Here it’s a tuple, a group of values in parentheses. This one holds the product `rows * seats` and a `Bool` from comparing `rows` with `seats`.",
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
      "`condition ? value ?? fallback` picks one of two values. When the condition is true the result is `value`. Otherwise it is `fallback`, and the side that isn’t picked never runs.",
    explanation:
      "Every other conditional is built from the same pieces. Leave out the fallback and the result is optional. Write `value ?> condition` to put the value first. Use `match` when there are more than two cases. This program uses each form once, and the sections below take them one at a time.",
    challenge:
      "Set `left` to `0`, then to `3`. Which fields of the result change, and which form decided each one?",
    source: `fn seat(left: Int, party: Int) -> String {
    // Leave early.
    left == 0 ? return "sold out"
    // Choose between two values.
    left >= party ? "come in" ?? "join the waitlist"
}

fn size(party: Int) -> String {
    // The first true condition wins.
    match {
        party == 1 => "solo"
        party < 6 => "small"
        _ => "large"
    }
}

fn queue(place: Int?) -> String {
    // A guard adds a condition to a pattern.
    match place {
        Some(n) ?> n <= 3 => "almost there"
        Some(_) => "waiting"
        None => "not queued"
    }
}

fn main() {
    let left = 6
    let party = 4
    // Without a fallback, the result is optional.
    let alert = left < 5 ? "selling fast"
    let perk = "free poster" ?> party > 3
    // Value first, with a fallback.
    let price = 9 ?> party >= 6 ?? 12
    {
        seat: seat(left, party),
        size: size(party),
        queue: queue(Some(2)),
        // Fill in a missing value.
        alert: alert ?? "plenty left",
        perk,
        price,
    }
}`,
    sections: conditionals,
  },
  {
    slug: "functions",
    group: "Basics",
    title: "Functions",
    intro:
      "Define a function with `fn`, a name, its parameters, and a body in braces. The type after `->` is what it returns. Call it with arguments in parentheses.",
    explanation:
      "Functions are values, so you can write one without a name and pass it to another. `twice` takes a function and applies it two times. This program calls it in several ways, and the sections below explain each one. A program that only defines functions runs `main()`.",
    challenge:
      "Change the trailing closure to `|x| { x + 10 }`. Then make `piped` `10 |> minus(3, _)`. What changes?",
    source: `fn minus(a: Int, b: Int) -> Int {
    a - b
}

fn twice(n: Int, f: fn(Int) -> Int) -> Int {
    f(f(n))
}

fn attempt(ready: Bool, body: fn() -> String) -> String {
    ready ? body() ?? "skipped"
}

fn main() {
    // An anonymous function, saved in a name.
    let triple = fn(x) {
        x * 3
    }
    // One with no arguments. It runs when called.
    let greet = fn {
        "hello"
    }
    {
        named: minus(10, 3),
        passed: twice(5, triple),
        // A trailing closure is the last argument.
        trailing: twice(5) |x| {
            x * 3
        },
        // Leave an argument open with _.
        partial: twice(10, minus(_, 1)),
        // The arrow points at the call that gets the value.
        piped: 10 |> minus(3),
        // Pass in work that may never run.
        delayed: attempt(false) <- greet(),
    }
}`,
    sections: functions,
  },
  {
    slug: "mutability",
    group: "Basics",
    title: "Mutable variables",
    intro:
      "A name made with `let` keeps its value for good. When you need one that changes, declare it with `mut` and give it a new value with `=`.",
    explanation:
      "A variable belongs to the function that declares it. Callers can’t see it or tell that it is there. Changing a variable never changes a value that something else is using, which is why `menu` and `today` end up different. The sections below take this program’s uses of `mut` one at a time.",
    challenge:
      "Change `today.cake = 4` to `menu.cake = 4`. What does Telos say? Put it back, then call `arrive()` a third time.",
    source: `fn total(prices: List<Int>) -> Int {
    // Collect a result in a loop.
    mut sum = 0
    for price in prices {
        sum += price
    }
    sum
}

fn rides(people: Int) -> Int {
    // A parameter is fixed, so count down from a copy.
    mut waiting = people
    mut count = 0
    while waiting > 0 {
        waiting -= 4
        count += 1
    }
    count
}

fn main() {
    let menu = { tea: 3, cake: 5 }
    // Change one field. The menu stays as it was.
    mut today = menu
    today.cake = 4
    // A closure can change a variable outside it.
    mut visits = 0
    let arrive = fn {
        visits += 1
    }
    arrive()
    arrive()
    { menu, today, visits, total: total([3, 5, 4]), rides: rides(10) }
}`,
    sections: mutability,
  },
  {
    slug: "patterns",
    group: "Basics",
    title: "Pattern matching",
    intro:
      "`match` compares a value with a list of patterns, top to bottom. The first pattern that fits decides the result, and the other results never run.",
    explanation:
      "A pattern describes the shape of a value and can give names to its parts. Between them, the arms must cover every possible value, or Telos rejects the program. Add a condition to an arm with `?>`, or leave the value out and match on conditions alone. This program uses each kind of match once, and the sections below take them one at a time.",
    challenge:
      "Change the votes to `(true, true)` and `place` to `Some(8)`. Then delete the `None` arm in `queue`. What does Telos say?",
    source: `fn decide(votes: (Bool, Bool)) -> String {
    // Match a value. | lets patterns share a result.
    match votes {
        (true, true) => "ship"
        (true, false) | (false, true) => "discuss"
        (false, false) => "hold"
    }
}

fn queue(place: Int?) -> String {
    // A guard adds a condition to an arm.
    match place {
        Some(n) ?> n <= 3 => "almost there"
        Some(n) => "number {n}"
        None => "not queued"
    }
}

fn pack(raining: Bool, degrees: Int) -> String {
    // A bare match has conditions instead of patterns.
    match {
        raining => "umbrella"
        degrees > 25 => "sunglasses"
        _ => "jacket"
    }
}

fn main() {
    let votes = (true, false)
    let place = Some(2)
    { decision: decide(votes), queue: queue(place), pack: pack(false, 31) }
}`,
    sections: patterns,
  },
  {
    slug: "unions",
    group: "Basics",
    title: "Tagged unions",
    intro:
      "A tagged union is a type with several named variants, each with its own fields. `type Shape` has two: `Circle` with a radius, and `Rect` with a width and a height.",
    explanation:
      "`Circle(3)` and `Rect(3, 4)` build values of type `Shape`. A `match` on a `Shape` picks the arm for the variant and unpacks its fields. In the second arm, `w` and `h` are the width and height.",
    challenge: "Replace `Rect(3, 4)` with `Circle(3)`. How wide is the circle?",
    source: `type Shape =
    | Circle(radius: Int)
    | Rect(width: Int, height: Int)

fn width(shape: Shape) -> Int {
    match shape {
        Circle(r) => 2 * r
        Rect(w, h) => w
    }
}

fn main() {
    width(Rect(3, 4))
}`,
  },
  {
    slug: "generics",
    group: "Basics",
    title: "Generics",
    intro:
      "A generic function works with values of any type. Put a type parameter in angle brackets after the name, as in `fn twice<T>`, and use `T` where you would write a type.",
    explanation:
      "Each call decides what `T` is. In the first call to `twice` it is `Int`, and in the second it is `String`. You don’t say so in the call, because Telos works it out from the arguments and checks that they agree. Types can have parameters too: one `Slot<T>` serves for a seat held by a `String` and a locker held by an `Int`.",
    challenge:
      'Change the fallback `"nobody"` to `0`. Which two types don’t agree? Then change `swapped` to `swap(swap(("gate", 7)))`. What do you get back?',
    source: `type Slot<T> =
    | Free
    | Taken(by: T)

fn holder<T>(slot: Slot<T>, fallback: T) -> T {
    match slot {
        Free => fallback
        Taken(by) => by
    }
}

fn twice<T>(value: T, f: fn(T) -> T) -> T {
    f(f(value))
}

fn swap<A, B>((a, b): (A, B)) -> (B, A) {
    (b, a)
}

fn echo(word: String) -> String {
    "{word} {word}"
}

fn main() {
    {
        // T is Int here.
        number: twice(5) |n| {
            n * 3
        },
        // And String here.
        text: twice("ha", echo),
        seat: holder(Taken("Ada"), "nobody"),
        locker: holder(Free, 0),
        // Two parameters can be two types.
        swapped: swap(("gate", 7)),
    }
}`,
    sections: generics,
  },
  {
    slug: "effects",
    group: "Effects",
    title: "Ask the host",
    intro:
      "An `effect` declaration lists operations and the type each one returns. `Seats` has one operation, `Free`, which takes no arguments and returns an `Int`. Call it as `Seats.Free`.",
    explanation:
      "The script doesn’t say where the number comes from. An operation with no handler in the program goes to the host, the app running the script. In this tour the host is your browser, so the program pauses until you type the number of free seats.",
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
    intro:
      "A handler supplies the answers for an effect’s operations. `impl` defines one, and `given` installs it for the expression on its left.",
    explanation:
      '`Fixed` answers every `AskName` call with the name it was given. With `given Fixed("Ada")` installed, the call no longer reaches the host, so the program runs without asking you. The `Host.AskName` call itself is unchanged, which is how you test code that would otherwise wait for input.',
    challenge:
      "Change the name passed to `Fixed`. Then remove the `given` clause to answer it yourself again.",
    source: `${greeter}

impl Fixed(answer: String) for Host {
    AskName => answer
}

fn main() {
    let name = Host.AskName given Fixed("Ada")
    "Hello, {name}!"
}`,
  },
  {
    slug: "state",
    group: "Effects",
    title: "Shared state",
    intro:
      "A handler can keep state between calls. Declare a variable with `mut` inside the `impl`, and every call the installed handler answers sees the same variable.",
    explanation:
      "`CountingFrom(10)` starts `current` at 10. Each `Next` returns the current value and then adds one. `given` installs one handler for the whole of `(pair(), pair())`, so all four calls share it and the numbers keep climbing.",
    challenge:
      "Start the counter at `100`. Work out the second pair before you look at the result.",
    source: `effect Counter =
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
}

fn main() {
    (pair(), pair()) given CountingFrom(10)
}`,
  },
  {
    slug: "machines",
    group: "Effects",
    title: "State machines",
    intro:
      "Some handlers answer differently depending on the state they are in. `Machine` from `std/machine` makes one from the state it starts in and a function. The function gets the state and a request, and gives the next state and the answer.",
    explanation:
      "`Turnstile` lists the states. The top-level `let` gives the machine a name, and `Machine<Gate>(Locked)` answers `Gate` starting in `Locked`. That already says what `state` and `request` are, so the function needs no types. `(_, Gate.Ticket)` opens the gate from any state. Each arm gives a pair: the next state and what goes back to the caller, which is `()` for `Ticket` and a `Bool` for `Pass`. So a ticket lets one person through, and the gate locks behind them.",
    challenge:
      "Remove `Gate.Ticket` from `visit`. Does either person get through? Then try starting in `Open`.",
    source: `import std/machine {Machine}

effect Gate =
    | Ticket -> Unit
    | Pass -> Bool

type Turnstile = Locked | Open

let turnstile = Machine<Gate>(Locked) |state, request| {
    match (state, request) {
        (_, Gate.Ticket) => (Open, ())
        (Open, Gate.Pass) => (Locked, true)
        (Locked, Gate.Pass) => (Locked, false)
    }
}

fn visit() {
    Gate.Ticket
    (Gate.Pass, Gate.Pass)
}

fn main() {
    visit() given turnstile
}`,
  },
  {
    slug: "actors",
    group: "Effects",
    title: "Actors",
    intro:
      "A machine starts over at every `given`. An actor has a name, and picks up where it left off the next time you use that name. `Actor` from the `actor` library takes the same function as `Machine`: the state and a message in, the next state and the answer out.",
    explanation:
      "`rooms` says what every room does, and that it starts with no lines. `At` picks one room by name, so `lobby` and `kitchen` each keep their own lines, and both messages to the lobby end up together. A room takes one message at a time, even when several callers write to it at once. Something has to run the actors and hand each message to `room`. Here that’s `memory`, which keeps the rooms until its block is done. On Cloudflare each room can be a Durable Object that saves its lines, and `rooms` doesn’t change.",
    challenge:
      'Change `"kitchen"` to `"lobby"` in the second `At`. Who sees the soup now? Then add a third room and ask for its `History` before anyone writes there.',
    source: `import actor {Actor, ActorContext, At, Letter, memory, receive}
import std/protocol {Protocol}

effect Room =
    | Say(line: String)
    | History -> List<String>

let rooms = Actor<Room>([]) |lines, message| {
    match message {
        Room.Say(line) => ([..lines, line], ())
        Room.History => (lines, lines)
    }
}

fn room(letter: Letter) requires ActorContext {
    receive(Protocol<Room>.request, letter) given rooms
}

let lobby = At<Room>("Room", "lobby")
let kitchen = At<Room>("Room", "kitchen")

fn main() {
    memory([("Room", room)]) {
        Room.Say("Hello!") given lobby
        Room.Say("Soup is ready") given kitchen
        Room.Say("Anyone here?") given lobby
        {
            lobby: Room.History given lobby,
            kitchen: Room.History given kitchen,
        }
    }
}`,
  },
  {
    slug: "errors",
    group: "Errors",
    title: "Passing errors on",
    intro:
      "A function that can fail returns `Result<T, E>`: a value of type `T`, or an error of type `E`. Put `!` after a call to take the value out, or to return early with the error if there is one.",
    explanation:
      "`error Missing` declares the error. `price` returns 20 for ticket 1 and `Missing` for any other id. In `total`, `price(id)!` gives `each` the price on success. On failure `total` returns the error at once and the multiplication never runs.",
    challenge:
      "Change the second call to `total(1)`. Then set the price to zero and compare that with a missing ticket.",
    source: `${lookup}

fn total(id: Int) -> Result<Int, Missing> {
    let each = price(id)!
    each * 2
}

fn main() {
    (total(1), total(2))
}`,
  },
  {
    slug: "recovery",
    group: "Errors",
    title: "Recovering from errors",
    intro:
      "To deal with an error instead of passing it on, `match` the `Result`. The `Ok` arm gets the value and the `Err` arms get the error. Whatever an arm returns takes the error’s place.",
    explanation:
      "`price` can fail in two ways, and `SoldOut` carries the day the ticket is back. `quote` and `sign` deal with both errors, so they return a plain `Int` and `String` and their callers have nothing left to handle. `deposit` only deals with `SoldOut`, and its type says that `Missing` can still come out. The sections below take the program’s four kinds of recovery one at a time, and add two more.",
    challenge:
      "Call `sign` with ticket `1`, then `3`. Then delete its `Err(Missing)` arm. What does Telos say?",
    source: `import std/result {try}

error Missing
error SoldOut(until: String)

fn price(id: Int) -> Result<Int, Missing | SoldOut> {
    match id {
        1 => 20
        2 => SoldOut("Friday")
        _ => Missing
    }
}

fn quote(id: Int) -> Int {
    // Any error becomes a value.
    match price(id) {
        Ok(value) => value
        Err(_) => 15
    }
}

fn sign(id: Int) -> String {
    // Each error gets its own answer.
    match price(id) {
        Ok(value) => "costs {value}"
        Err(SoldOut(until)) => "back on {until}"
        Err(Missing) => "no such ticket"
    }
}

fn deposit(id: Int) -> Result<Int, Missing> {
    // Handle one error and pass on the rest.
    match price(id) {
        Ok(value) => value
        Err(SoldOut(_)) => 0
        Err(other) => other
    }
}

fn offer(first: Int, second: Int) -> String {
    // Recover once from several steps.
    let total = try {
        price(first)! + price(second)!
    }
    match total {
        Ok(sum) => "{sum} for both"
        Err(_) => "not together"
    }
}

fn main() {
    // Each field takes the name of the function it calls.
    { quote(3), sign(2), deposit(3), offer(1, 2) }
}`,
    sections: recovery,
  },
  {
    slug: "testing",
    group: "Testing",
    title: "Writing tests",
    intro:
      "Tests are ordinary Telos code that uses the standard library’s `std/test`. `test` names a case and holds its checks, `suite` groups cases, and `run` runs them all.",
    explanation:
      "The first line imports the functions the tests use. `greeting` asks the host for a name, so each case installs `Fixed` to answer instead, and the tests run without waiting for you. `run` returns `Ok` with the counts when every case passes. Otherwise it returns an `Err` with a line for each failed check. On the command line, `telos run` prints the same result and exits with an error status when a case fails.",
    challenge:
      "Change `stranger` to `friend` in `greeting`. Which case fails, and what did it expect? Fix the test, then add a case of your own.",
    source: `import std/test {expect_equal, run, suite, test}

${greeter}

fn greeting() -> String {
    let name = Host.AskName
    name == "" ? "Hello, stranger!" ?? "Hello, {name}!"
}

impl Fixed(answer: String) for Host {
    AskName => answer
}

fn main() {
    run([
        suite("greeting", [
            test("uses the name") {
                let text = greeting() given Fixed("Ada")
                expect_equal(text, "Hello, Ada!")
            },
            test("copes without a name") {
                let text = greeting() given Fixed("")
                expect_equal(text, "Hello, stranger!")
            },
        ]),
    ])
}`,
    sections: testing,
  },
  ...ui,
];

export const pathFor = (lesson: Lesson) =>
  lesson.slug === "" ? "/tour/" : `/tour/${lesson.slug}/`;
