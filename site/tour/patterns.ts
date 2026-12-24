// The Pattern matching lesson's examples: matching on a value, on conditions and with
// guards (spec §2.2), then the kinds of pattern (§2.1, §2.3.2, §2.3.3, §2.3.6, §2.3.7, §2.3.10).
import type { Section } from "./Explorer.ts";

export const patterns: ReadonlyArray<Section> = [
  {
    form: "match value { pattern => result }",
    title: "Match a value",
    text: "Put the value after `match` and one arm on each line. An arm is a pattern, `=>`, and a result. The first pattern that fits is chosen, and only its result is evaluated. A pattern can be an exact number, string or `Bool`. `_` fits anything, so it goes last to catch the rest.",
    example: {
      inputs: [{ name: "light", values: ['"amber"', '"red"', '"blue"'] }],
      code: `let light = $light
match light {
    ‹"red" => "stop"›
    ‹"amber" => "slow down"›
    ‹"green" => "go"›
    ‹_ => "call for repairs"›
}`,
    },
  },
  {
    form: "match { condition => result }",
    title: "Match on conditions alone",
    text: "Leave out the value and each arm starts with a condition instead of a pattern. This is a bare match. Telos evaluates the conditions from top to bottom and stops at the first true one. The last arm must be `_`, for when none are true. Use it when the arms test different things.",
    example: {
      inputs: [
        { name: "raining", values: ["false", "true"] },
        { name: "degrees", values: ["31", "12"] },
      ],
      code: `let raining = $raining
let degrees = $degrees
match {
    ‹raining› => ‹"umbrella"›
    ‹degrees > 25› => ‹"sunglasses"›
    _ => ‹"jacket"›
}`,
    },
  },
  {
    form: "pattern ?> condition => result",
    title: "Add a condition to an arm",
    text: "`?>` after a pattern adds a condition called a guard. It runs only when the pattern fits, and it can use names from the pattern. If the guard is false, matching carries on with the next arm. A guard can’t perform effects, and an arm with one never counts as covering every case.",
    example: {
      inputs: [{ name: "order", values: ['("tea", 12)', '("tea", 2)', '("cake", 12)'] }],
      code: `let order = $order
match order {
    ("tea", n) ?> ‹n >= 10› => ‹"{n} teas, in an urn"›
    ("tea", n) => ‹"{n} teas, in cups"›
    (item, _) => ‹"no {item} today"›
}`,
    },
  },
  {
    form: "low..high => result",
    title: "Match a range of numbers",
    text: "`1..9` fits every `Int` from 1 to 9, including both ends. The ends must be written as numbers, not names. A plain name such as `n` fits anything, like `_`, and lets the result use the value.",
    example: {
      inputs: [{ name: "floor", values: ["9", "0", "14"] }],
      code: `let floor = $floor
match floor {
    ‹0 => "lobby"›
    ‹1..9 => "take the stairs"›
    ‹n => "take the lift to {n}"›
}`,
    },
  },
  {
    form: "pattern | pattern => result",
    title: "Share a result between patterns",
    text: "`|` means “or”. The arm is chosen when any of its patterns fits. If the patterns bind names, each one must bind the same names, so the result can use them whichever pattern fitted.",
    example: {
      inputs: [{ name: "score", values: ["(0, 3)", "(2, 0)", "(1, 1)"] }],
      code: `let score = $score
match score {
    ‹(0, n) | (n, 0) => "a shutout, by {n}"›
    ‹_ => "both sides scored"›
}`,
    },
  },
  {
    form: "(pattern, pattern) => result",
    title: "Take a tuple apart",
    text: "A tuple pattern has one pattern for each part, and every part has to fit. Mix exact values, names and `_` as you need. Matching on a tuple is a handy way to decide on two values at once.",
    example: {
      inputs: [
        { name: "member", values: ["true", "false"] },
        { name: "books", values: ["3", "0"] },
      ],
      code: `let member = $member
let books = $books
match (member, books) {
    ‹(_, 0) => "nothing to borrow"›
    ‹(true, n) => "borrow {n}"›
    ‹(false, _) => "join first"›
}`,
    },
  },
  {
    form: "Variant(pattern) => result",
    title: "Unpack a variant",
    text: "A tagged union is a type with several named variants, covered in the next lesson. Name a variant to match it, and put patterns in parentheses for the values it carries. A variant that carries nothing has no parentheses. There is no `_` here because the arms cover every variant. Leave one out and Telos rejects the match.",
    example: {
      inputs: [{ name: "parcel", values: ["Shipped(3)", "Packed", 'Returned("torn")'] }],
      code: `type Parcel =
    | Packed
    | Shipped(days: Int)
    | Returned(reason: String)

let parcel: Parcel = $parcel
match parcel {
    ‹Packed => "waiting for the van"›
    ‹Shipped(days) => "{days} days away"›
    ‹Returned(reason) => "came back: {reason}"›
}`,
    },
  },
  {
    form: "{ field, field: pattern, ..rest } => result",
    title: "Match a record",
    text: "In a record pattern, a field name alone binds a name to that field. `field: pattern` also checks the field’s value. `..rest` collects the remaining fields into a new record.",
    example: {
      inputs: [
        {
          name: "guest",
          values: ['{ name: "Ada", vip: true, seat: 4 }', '{ name: "Bo", vip: false, seat: 9 }'],
        },
      ],
      code: `let guest = $guest
match guest {
    ‹{ name, vip: true, ..rest } => ("front row, {name}", rest)›
    ‹{ name, vip: false, ..rest } => ("welcome, {name}", rest)›
}`,
    },
  },
  {
    form: "[first, ..rest] => result",
    title: "Take a list apart",
    text: "`[a, b]` fits a list of exactly two items, and `[]` an empty one. `..` stands for any number of items, also none, so `[_, ..]` fits every list but the empty one. Put it first, last or between, and give it a name to get those items as a list. Telos checks that the arms cover every length.",
    example: {
      inputs: [
        { name: "queue", values: ['["Ada", "Bo", "Cy", "Di"]', '["Ada", "Bo"]', '["Ada"]', "[]"] },
      ],
      code: `let queue: List<String> = $queue
match queue {
    ‹[] => ("nobody waits", [])›
    ‹[only] => ("{only} is next", [])›
    ‹[first, ..between, last] => ("{first} is next, {last} is last", between)›
}`,
    },
  },
  {
    form: "Some((pattern, pattern)) => result",
    title: "Put patterns inside patterns",
    text: "Patterns nest to any depth, so one arm can check and unpack a whole structure. This value is an optional tuple. The first arm fits only when the tuple is present and its second part is exactly 1.",
    example: {
      inputs: [{ name: "found", values: ['Some(("key", 1))', 'Some(("coin", 5))', "None"] }],
      code: `let found: (String, Int)? = $found
match found {
    ‹Some((item, 1)) => "one {item}"›
    ‹Some((item, n)) => "{n} of {item}"›
    ‹None => "nothing"›
}`,
    },
  },
  {
    form: "pattern as name => result",
    title: "Keep the whole value too",
    text: "`as` gives a name to everything its pattern matched, next to the names inside it. Here `x` is one part of the point and `point` is the whole tuple. Use it when you need to look inside a value and also pass it on.",
    example: {
      inputs: [{ name: "target", values: ["Some((3, 4))", "None"] }],
      code: `let target: (Int, Int)? = $target
match target {
    ‹Some((x, _) as point) => (x, point)›
    ‹None => (0, (0, 0))›
}`,
    },
  },
  {
    form: "let pattern = value",
    title: "Unpack without a match",
    text: "`let` takes a pattern too, and so do function parameters. There is no other arm to fall back on, so the pattern must fit every possible value. Tuples and records of names are fine. `let Some(x) = …` is an error, because the value could be `None`.",
    example: {
      inputs: [{ name: "size", values: ["(6, 7)", "(2, 9)"] }],
      code: `let (rows, seats) = $size
let { price, ..rest } = { price: 5, currency: "EUR" }
(‹rows * seats * price›, ‹rest›)`,
    },
  },
];
