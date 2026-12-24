// The Mutable variables lesson's examples: assignment, loops, updates to part of a value
// and closures over a variable (spec §2.1, §2.2, §2.3.10, §5.1 to §5.3.1).
import type { Section } from "./Explorer.ts";

export const mutability: ReadonlyArray<Section> = [
  {
    form: "mut name = value",
    title: "Change a variable",
    text: "`mut` declares a variable, and a later `=` gives it a new value of the same type. The right side can use the old value. Everything else that has a name stays fixed: a `let`, a function’s parameters, the names in a pattern. To change one of those, start a variable from it, as in `mut left = seats`.",
    example: {
      inputs: [{ name: "seats", values: ["6", "10"] }],
      code: `mut left = $seats
left = ‹left - 2›
‹left›`,
    },
  },
  {
    form: "for item in list { total += item }",
    title: "Build up a result in a loop",
    text: "`for` runs its body once for each item, in order. The loop itself returns nothing, so declare a variable before it to collect the result. `total += price` is short for `total = total + price`, and `-=` and `*=` work the same way. An empty list skips the body.",
    example: {
      inputs: [{ name: "prices", values: ["[3, 5, 4]", "[]"] }],
      code: `mut total = 0
for price in $prices {
    total += ‹price›
}
‹total›`,
    },
  },
  {
    form: "while condition { body }",
    title: "Repeat while a condition is true",
    text: "`while` checks its condition before each turn and stops the first time it is false. The body has to change something the condition depends on, or the loop never ends.",
    example: {
      inputs: [{ name: "people", values: ["10", "4"] }],
      code: `mut waiting = $people
mut rides = 0
while ‹waiting > 0› {
    waiting -= 4
    rides += 1
}
‹rides›`,
    },
  },
  {
    form: "name.field = value, name[index] = value",
    title: "Change one part",
    text: "Put a field or an index on the left to replace that part and keep the rest. You can combine them, as in `order.items[0]`. Indexes start at 0, and an index outside the list stops the program with an error.",
    example: {
      inputs: [{ name: "at", values: ["0", "1"] }],
      code: `mut order = { table: 4, items: ["tea", "cake"] }
order.table = ‹order.table + 1›
order.items[$at] = ‹"coffee"›
‹order›`,
    },
  },
  {
    form: "list = [..list, item]",
    title: "Add to a list",
    text: "`..` inside a list literal puts in all the items of another list. Use it as often as you like, anywhere in the literal. Assigning `[..guests, name]` back to `guests` adds one item at the end, and takes no longer when the list is long.",
    example: {
      inputs: [{ name: "late", values: ['["Cy", "Di"]', "[]"] }],
      code: `let late: List<String> = $late
mut guests = ["Ada"]
guests = ‹[..guests, "Bo"]›
guests = ‹["host", ..guests, ..late]›
‹guests›`,
    },
  },
  {
    form: "mut copy = original",
    title: "Keep the original",
    text: "Only the variable changes, never the value it held. Here `after` starts with the same list as `before`. The assignment gives `after` a new list, and `before` still has the old one. That makes it safe to pass a list or record to any function: nothing can change it behind your back.",
    example: {
      inputs: [{ name: "list", values: ["[1, 2, 3]", "[5]"] }],
      code: `let before = $list
mut after = before
after[0] = ‹before[0] * 10›
(‹before›, ‹after›)`,
    },
  },
  {
    form: "fn { name += value }",
    title: "Share a variable with a closure",
    text: "A closure uses the variable itself, so each call sees the latest value and can change it. `start` is a `let`, so it keeps the value `count` had on that line. The variable ends with the function that declares it, and Telos rejects a closure that would outlive it. To keep state for longer, put it in a handler, as the Shared state lesson does.",
    example: {
      inputs: [{ name: "count", values: ["0", "5"] }],
      code: `mut count = $count
let start = count
let bump = fn {
    count += 1
    ‹count›
}
bump()
bump()
(‹start›, ‹count›)`,
    },
  },
];
