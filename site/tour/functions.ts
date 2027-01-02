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
    form: "f(a) |x| { body }",
    title: "Give the trailing closure arguments",
    text: "To take arguments, put `|x|` before the brace. The bars are only for a closure that follows a call, and everywhere else you write `fn(x)`. This is the earlier `twice` call with its callback moved outside the parentheses, and it does the same thing. A call can have one trailing closure. Pass any others inside the parentheses.",
    example: {
      inputs: [{ name: "start", values: ["5", "2"] }],
      code: `fn twice(n: Int, f: fn(Int) -> Int) -> Int {
    f(f(n))
}

twice($start) |x| {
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
    text: "The arrow points at the call it feeds. The value is evaluated first and becomes the first argument, so `x |> f(a)` is `f(x, a)`, and so is `f(a) <| x`. A `_` puts it somewhere else: `x |> f(a, _)` is `f(a, x)`.",
    example: {
      inputs: [{ name: "call", values: ["minus(3)", "minus(3, _)"] }],
      code: `fn minus(a: Int, b: Int) -> Int {
    ‹a - b›
}

‹5 * 2› |> $call`,
    },
  },
  {
    form: "f(a) <- body",
    title: "Pass in work to do later",
    text: "A pipe drawn with a dash wraps what it passes in a function instead of evaluating it, and makes it the last argument. `f(a) <- body` means `f(a, fn { body })`, the same call as `f(a) { body }`. The body runs only if `f` calls it.",
    example: {
      inputs: [{ name: "ready", values: ["true", "false"] }],
      code: `fn attempt(ready: Bool, body: fn() -> String) -> String {
    ready ? body() ?? ‹"skipped"›
}

attempt(‹$ready›) <- ‹"sent"›`,
    },
  },
  {
    form: "body -> f(a)",
    title: "Write the work first",
    text: "`body -> f(a)` is the same call from the other side, for when the work matters more than what surrounds it. If `f` calls the body twice, the work happens twice. The generated function never takes arguments. In a signature, `->` still introduces the return type.",
    example: {
      inputs: [{ name: "extra", values: ["1", "10"] }],
      code: `fn both(extra: Int, body: fn() -> Int) -> Int {
    body() + body() + extra
}

‹7 * 3› -> both(‹$extra›)`,
    },
  },
  {
    form: "f <- (value |> g)",
    title: "Chain pipes",
    text: "A chain of `<-` reads from the outside in: `a <- b <- c` is `a(fn { b(fn { c }) })`. `|>` and `->` read from the left and bind tighter, so here `twice` gets `fn { double(n + 1) }`, and both steps run again on each call. You can leave the parentheses out, and `telos fmt` adds them. With only an input to pass, a call needs none of its own.",
    example: {
      inputs: [{ name: "n", values: ["3", "8"] }],
      code: `fn double(n: Int) -> Int {
    ‹n * 2›
}

fn twice(body: fn() -> Int) -> Int {
    body() + body()
}

twice <- (‹$n + 1› |> double)`,
    },
  },
];
