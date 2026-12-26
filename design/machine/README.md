# `machine` as a library

A prototype, and nothing here is meant to be merged as it is. This branch lets a function stay generic when you pass it, and
writes `machine` (spec §6.5) as a library with that:

```telos nofmt (the whole library)
pub impl Machine<F, S, R>(first: S, step: fn<A>(S, Effect<F, A>) -> (S, A) requires R) for F requires R {
    mut state = first

    [k](args) => {
        let (next, answer) = step(state, Effect<F>.[k](args))
        state = next
        answer
    }
}
```

- [machine.telos](machine.telos): the library, with `or_stay` for a clause that can fail.
- [checkers.telos](checkers.telos): `examples/checkers` with it. Look at `checkers` and `turn`, the rest is the same.
- [atm.telos](atm.telos): `examples/atm.telos` with it.
- [machines.telos](machines.telos): tests, most of them those of `test/lang/machines.telos`. Two machines for one effect are at the
  end.
- [mistakes/](mistakes): the same mistake with the keyword (`m-`) and the library (`l-`). Those need the library beside them:
  `cp ../machine.telos . && telos check l-missing.telos`

```sh
(cd blood && blood build telos.main -o out/telos)
blood/out/telos test design/machine
blood/out/telos check design/machine/checkers.telos
```

## What it would say in the spec

**Generic function types.** `fn<A>(S, Effect<F, A>) -> (S, A)` is the type of a function that works for every `A`. The caller
picks `A` at each call, so one parameter can answer with an `Int` here and a `String` there. It's allowed wherever a type is: a
parameter, a field, a result, a `let`.

- It's only ever written. An unannotated parameter has one type, as before, so `fn apply(f) { (f(1), f("x")) }` is still an
  error.
- The name of a function, a closure, or a value that has such a type already fits it. The result of another call doesn't,
  since that call could have made something the types share.
- The function has to work for every `A`. One that needs `A` to be an `Int` is refused, and so is a closure that keeps an `A` in a
  cell outside it.
- Calling one costs nothing extra, and compiled JavaScript doesn't change: types are gone by then.
- What it requires can't mention `A`: `fn<A>(A) -> String requires Show<A>` is refused. That needs evidence passed at each call.

## Not done

The tree-sitter and TextMate grammars, the browser build, and the editor's completion for `fn<A>`.
