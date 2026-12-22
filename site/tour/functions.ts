// The Functions lesson's examples: definitions, closures, trailing closures and pipes,
// as in spec §3 to §3.2.3.
import type { Section } from "./Explorer.ts";

export const functions: ReadonlyArray<Section> = [
  {
    form: "fn name(param: Type) -> Type { body }",
    title: "Name a function",
    text: "A call evaluates its arguments from left to right, then the body. The last expression in the body is the result, so there is no need for `return` unless you want to leave early. You can omit the types and Telos infers them, but on a named function they tell the reader what it expects.",
    example: {
      inputs: [{ name: "count", values: ["2", "5"] }],
      code: `fn total(price: Int, count: Int) -> Int {
    ‹price * count›
}

total(‹4›, ‹$count + 1›)`,
    },
  },
  {
    form: "fn(param) { body }",
    title: "Leave out the name",
    text: "An anonymous function is a value. Give it a name with `let`, store it, or pass it to another function. It can use names from the code around it, such as `discount` here. A named function is a value too: write its name without parentheses.",
    example: {
      inputs: [{ name: "price", values: ["20", "12"] }],
      code: `let discount = 3
let reduce = fn(price) {
    ‹price - discount›
}
reduce(‹$price›)`,
    },
  },
  {
    form: "fn { body }",
    title: "Take no arguments",
    text: "With no parameters, leave out the parentheses as well: write `fn { body }`, not `fn() { body }`. Creating the function doesn’t run the body. It runs each time you call it with `()`, which makes this the way to save work for later.",
    example: {
      inputs: [{ name: "seats", values: ["6", "0"] }],
      code: `let seats = $seats
let label = fn {
    ‹"{seats} seats left"›
}
‹seats > 0› ? ‹label()› ?? ‹"sold out"›`,
    },
  },
  {
    form: "f(a, fn(x) { body })",
    title: "Pass a function to a function",
    text: "A function type lists the parameter types and the result: `fn(Int) -> Int` takes an `Int` and returns one. A type with no parameters keeps its parentheses, as in `fn() -> Int`. The function that receives the callback decides when to call it, and how often. This one calls it twice.",
    example: {
      inputs: [{ name: "start", values: ["5", "2"] }],
      code: `fn twice(n: Int, f: fn(Int) -> Int) -> Int {
    f(f(n))
}

twice($start, fn(x) {
    ‹x * 3›
})`,
    },
  },
  {
    form: "f(a) { body }",
    title: "Put a block after the call",
    text: "When the last argument is a function with no parameters, you can write its body after the call. This is a trailing closure. `attempt(ready) { body }` means `attempt(ready, fn { body })`. If the closure is the only argument, drop the empty parentheses too: `run { body }`. The opening brace must be on the same line as the call.",
    example: {
      inputs: [{ name: "ready", values: ["true", "false"] }],
      code: `fn attempt(ready: Bool, body: fn() -> String) -> String {
    ready ? body() ?? ‹"skipped"›
}

attempt($ready) {
    ‹"sent"›
}`,
    },
  },
  {
    form: "f(a) fn(x) { body }",
    title: "Give the trailing closure arguments",
    text: "To take arguments, put `fn(x)` before the brace. This is the earlier `twice` call with its callback moved outside the parentheses, and it does the same thing. A call can have one trailing closure. Pass any others inside the parentheses.",
    example: {
      inputs: [{ name: "start", values: ["5", "2"] }],
      code: `fn twice(n: Int, f: fn(Int) -> Int) -> Int {
    f(f(n))
}

twice($start) fn(x) {
    ‹x * 3›
}`,
    },
  },
  {
    form: "f(a, _)",
    title: "Fill in some of the arguments",
    text: "Put `_` in place of an argument to leave it open. The result is a function that takes the missing one. The arguments you do supply are evaluated once, straight away, and kept.",
    example: {
      inputs: [{ name: "price", values: ["4", "9"] }],
      code: `fn total(price: Int, count: Int) -> Int {
    ‹price * count›
}

let pair = total(_, ‹1 + 1›)
pair(‹$price›)`,
    },
  },
  {
    form: "value |> f(a)",
    title: "Pipe a value into a call",
    text: "A pipe evaluates the value on its left, then passes it to the call on its right. `|>` makes it the first argument and `<|` makes it the last. So `x |> f(a)` is `f(x, a)`, and `x <| f(a)` is `f(a, x)`.",
    example: {
      inputs: [{ name: "pipe", values: ["|>", "<|"] }],
      code: `fn minus(a: Int, b: Int) -> Int {
    ‹a - b›
}

‹5 * 2› $pipe minus(‹3›)`,
    },
  },
  {
    form: "body <- f(a)",
    title: "Pipe in work to do later, as the last argument",
    text: "A pipe drawn with a dash wraps its left side in a function instead of evaluating it. `body <- f(a)` means `f(a, fn { body })`, the same call as `f(a) { body }`. It reads well when the work matters more than what surrounds it. The body runs only if `f` calls it.",
    example: {
      inputs: [{ name: "ready", values: ["true", "false"] }],
      code: `fn attempt(ready: Bool, body: fn() -> String) -> String {
    ready ? body() ?? ‹"skipped"›
}

‹"sent"› <- attempt(‹$ready›)`,
    },
  },
  {
    form: "body -> f(a)",
    title: "Pipe in work to do later, as the first argument",
    text: "`->` also wraps its left side, but passes it first: `body -> f(a)` means `f(fn { body }, a)`. If `f` calls the body twice, the work happens twice. The generated function never takes arguments. In a signature, `->` still introduces the return type.",
    example: {
      inputs: [{ name: "extra", values: ["1", "10"] }],
      code: `fn both(body: fn() -> Int, extra: Int) -> Int {
    body() + body() + extra
}

‹7 * 3› -> both(‹$extra›)`,
    },
  },
  {
    form: "value |> f <- g",
    title: "Chain pipes",
    text: "Chains group from the left, and `<-` or `->` wraps everything before it. Here that is `twice(fn { double(n + 1) })`, so both steps on the left run again on each call. With only an input to pass, you can leave the parentheses off a stage.",
    example: {
      inputs: [{ name: "n", values: ["3", "8"] }],
      code: `fn double(n: Int) -> Int {
    ‹n * 2›
}

fn twice(body: fn() -> Int) -> Int {
    body() + body()
}

‹$n + 1› |> double <- twice`,
    },
  },
];
