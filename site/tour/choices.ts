// The Conditionals lesson's examples: one per conditional form in spec §2.2 and §2.3.1.
import type { Section } from "./Explorer.ts";

export const conditionals: ReadonlyArray<Section> = [
  {
    form: "condition ? value",
    title: "Keep a value when a condition is true",
    text: "The result is optional: `Some(value)` when the condition is true, `None` when it is false. The value is only evaluated when it is needed. Put a space on each side of `?`. Without the space before it, `x?` is a different operator that unwraps an optional or returns `None`.",
    example: {
      inputs: [{ name: "left", values: ["3", "8"] }],
      code: `let left = $left
‹left < 5› ? ‹"selling fast"›`,
    },
  },
  {
    form: "value ?> condition",
    title: "Write the value first",
    text: "`?>` is the same conditional with its sides swapped, for when the value matters more to the reader than the test. The condition on the right still runs first, and a false one leaves the value unevaluated.",
    example: {
      inputs: [{ name: "left", values: ["3", "8"] }],
      code: `let left = $left
‹"selling fast"› ?> ‹left < 5›`,
    },
  },
  {
    form: "condition ? value ?? fallback",
    title: "Choose between two values",
    text: "Add `?? fallback` to say what a false condition gives. Exactly one side runs, and the result is a plain value with no `Some` around it. Both sides must have the same type. Either side can be a block in braces when it needs more than one line.",
    example: {
      inputs: [
        { name: "left", values: ["6", "2"] },
        { name: "party", values: ["4", "7"] },
      ],
      code: `let left = $left
let party = $party
‹left >= party› ? ‹"come in"› ?? ‹"join the waitlist"›`,
    },
  },
  {
    form: "value ?> condition ?? fallback",
    title: "Choose, with the value first",
    text: "The value-first form takes a fallback too. Read it as “this value, if the condition holds, otherwise that one”. The condition runs first, then one of the two values.",
    example: {
      inputs: [{ name: "party", values: ["8", "2"] }],
      code: `let party = $party
‹party * 9› ?> ‹party >= 6› ?? ‹party * 12›`,
    },
  },
  {
    form: "optional ?? fallback",
    title: "Fill in a missing value",
    text: "`??` also works by itself on any optional value. It unwraps a `Some` and evaluates the fallback only for `None`. Chain several and Telos stops at the first one that is present.",
    example: {
      inputs: [
        { name: "nickname", values: ["None", 'Some("Ace")'] },
        { name: "name", values: ['Some("Ada")', "None"] },
      ],
      code: `let nickname: String? = $nickname
let name: String? = $name
‹nickname› ?? ‹name› ?? ‹"Guest"›`,
    },
  },
  {
    form: "condition ? return value",
    title: "Leave early",
    text: "The value can be a `return`, which ends the function on the spot. When the condition is false, the function carries on with the next line. Inside a loop, `break` and `continue` work the same way. Put the condition first here: `return x ?> condition` returns the optional `x ?> condition`.",
    example: {
      inputs: [{ name: "left", values: ["0", "5"] }],
      code: `fn status(left: Int) -> String {
    ‹left == 0› ? ‹return "sold out"›
    ‹"{left} seats left"›
}

status($left)`,
    },
  },
  {
    form: "match { condition => value }",
    title: "Test several conditions",
    text: "A `match` with nothing between the keyword and the brace tries conditions from top to bottom. The first true one picks the result, and the conditions below it never run. End with `_` for when none are true.",
    example: {
      inputs: [{ name: "age", values: ["15", "8", "40"] }],
      code: `let age = $age
match {
    ‹age < 12› => ‹"child"›
    ‹age < 18› => ‹"teen"›
    _ => ‹"adult"›
}`,
    },
  },
  {
    form: "pattern ?> condition => value",
    title: "Add a condition to a pattern",
    text: "In a `match` on a value, `?>` after a pattern adds a guard. The guard runs only if the pattern fits, and it can use the names the pattern binds. If it is false, matching moves on to the next arm. Guards can’t perform effects. They also work in the arms of a `catch`.",
    example: {
      inputs: [{ name: "place", values: ["Some(2)", "Some(9)", "None"] }],
      code: `let place: Int? = $place
match place {
    Some(n) ?> ‹n <= 3› => ‹"almost there"›
    Some(n) => ‹"number {n} in line"›
    None => ‹"not in the queue"›
}`,
    },
  },
];
