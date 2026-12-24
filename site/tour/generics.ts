// The Generics lesson's examples: type parameters on functions, callbacks, types and
// effects (spec §2.3.3, §5.6).
import type { Section } from "./Explorer.ts";

export const generics: ReadonlyArray<Section> = [
  {
    form: "fn name<T>(param: T) -> T",
    title: "Accept any type",
    text: 'List the type parameters after the name. They start with a capital letter, and `T` is the usual choice when there is only one. Wherever the same letter appears it means the same type, so both parts of this pair must match. `last((1, "b"))` is an error.',
    example: {
      inputs: [{ name: "pair", values: ["(1, 2)", '("a", "b")'] }],
      code: `fn last<T>(pair: (T, T)) -> T {
    let (_, item) = pair
    ‹item›
}

last($pair)`,
    },
  },
  {
    form: "fn name<A, B>(a: A, b: B)",
    title: "Accept several types",
    text: "Use one parameter for each type that can differ. `A` and `B` may turn out to be the same type, but they don’t have to be. The return type records which is which: whatever went in second comes out first.",
    example: {
      inputs: [
        { name: "a", values: ['"tea"', "true"] },
        { name: "b", values: ["3", "4"] },
      ],
      code: `fn swap<A, B>(a: A, b: B) -> (B, A) {
    (‹b›, ‹a›)
}

swap($a, $b)`,
    },
  },
  {
    form: "fn name<A, B>(item: A, f: fn(A) -> B) -> B",
    title: "Match a function to its argument",
    text: "Type parameters can appear inside other types. Here the callback has to accept whatever `item` is, and `change` returns whatever the callback does. The built-in `List.map` works this way: give it a list of `A` and a function from `A` to `B`, and you get a list of `B`.",
    example: {
      inputs: [{ name: "item", values: ["3", '"tea"'] }],
      code: `fn change<A, B>(item: A, f: fn(A) -> B) -> B {
    f(‹item›)
}

change($item) fn(x) {
    ‹(x, "ready")›
}`,
    },
  },
  {
    form: "type Name<T> = ...",
    title: "Give a type a parameter",
    text: "A type can leave part of itself open too. `Slot<String>` is taken by a `String`, and `Slot<Int>` by an `Int`. Both work with this one `holder` function. You have already used a type like this: `Int?` is short for `Option<Int>`, with the variants `Some` and `None`.",
    example: {
      inputs: [{ name: "slot", values: ['Taken("Ada")', "Free"] }],
      code: `type Slot<T> =
    | Free
    | Taken(by: T)

fn holder<T>(slot: Slot<T>, fallback: T) -> T {
    match slot {
        ‹Free => fallback›
        ‹Taken(by) => by›
    }
}

holder($slot, "nobody")`,
    },
  },
  {
    form: "fn name<T>(param: T) requires Effect<T>",
    title: "Ask for what a type can do",
    text: "A generic function can store a `T`, pass it on and return it, but not every type allows more than that. `==` needs `requires Equal<T>`, and showing one in text needs `Display<T>`, both from the standard library. For anything else, declare an effect with a type parameter and ask for it the same way. Write an `impl` for each type you support, and Telos picks one by the type of the argument. The next lessons cover effects and `impl`.",
    example: {
      inputs: [{ name: "item", values: ["7", "true"] }],
      code: `effect Label<T> =
    | Of(item: T) -> String

impl Label<Int> {
    Of(n) => "number {n}"
}

impl Label<Bool> {
    Of(on) => on ? "on" ?? "off"
}

fn tag<T>(item: T) -> String requires Label<T> {
    let text = Label.Of(item)
    "[{text}]"
}

tag(‹$item›)`,
    },
  },
];
