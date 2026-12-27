# Generics, callable annotations and rows

The checker uses the type arguments in a requirement to check calls
to that effect. For example, under `requires Display<Int>`, you can pass
an integer to `Display.Show` but not a string.

See spec §2.3.3 and §5.6–§5.8, plus §8.3.1 for the projections `*` produces.

## Supported

### Generic functions and effects (§5.6)

```telos
effect Display<T> =
    | Show(value: T) -> String

impl Hexadecimal for Display<Int> {
    Show(value) => "hex"
}

fn show<T>(value: T) -> String requires Display<T> {
    Display.Show(value)
}
```

- `fn f<A, B>`, `effect E<T>`, `impl H<T>(...) for E<T?>` parse and check.
  Type parameters are upper-case names, rigid inside the declaration's body.
- Supply the effect's type arguments in the requirement. The checker rejects
  a bare `Display`. In `show` above, `requires Display<T>` means the argument
  to `Display.Show` must have type `T`.
- The checker uses the type arguments in an `impl` to check each clause's
  parameters and answer against that instance of the effect.
- Installation matches by effect name; the installer type is `Impl<A, E>`
  (§6.1.8), whatever the implementation's name.

### Mutually recursive generic functions

```telos
fn pairs<T>(items: List<T>, out: List<(T, T)>) -> List<(T, T)> {
    match items {
        [] => out
        [first, ..rest] => second(rest, first, out)
    }
}

fn second<T>(items: List<T>, first: T, out: List<(T, T)>) -> List<(T, T)> {
    match items {
        [] => out
        [next, ..rest] => pairs(rest, [..out, (first, next)])
    }
}
```

Functions that call each other are checked together. When one writes its type parameters and the types of all its
parameters and its result, each call from another one chooses type arguments of its own.

- Without those annotations, calls within the group share one type, and a function that calls itself always keeps its own type
  arguments.
- What such a function requires can be inferred, unless it depends on a type parameter: write `requires View<T>` then.

### What an implementation needs (§5.6.1, §6.1)

```telos
effect Place<S> =
    | Get -> S
    | Put(value: S) -> Unit

effect Actor<M> =
    | Send(message: M) -> Unit

impl At<S, M>(step: fn(S, M) -> S) for Actor<M> requires Place<S> {
    Send(message) => Place.Put(step(Place<S>.Get, message))
}
```

A named implementation and an `impl` expression can need a generic effect. Where a `given` or an `actor` installs one,
the checker picks what answers each instance, as it does at a call: an installation around it with the same type arguments, then
what the function requires, then a canonical implementation. So `At(add)` can keep its `Int` in one place while another `At`
keeps a `List<String>` in the next one, whichever is nearer.

- Without a `requires` clause the needs are inferred. An implementation that installs itself, or that a function it calls installs,
  has to write them.
- `Impl<Actor<Int>>` doesn't say what an implementation needs, so one with needs of a generic effect doesn't fit it.
- A callback that an implementation or a closure keeps gets its instances where the implementation is installed or the closure is
  called, or from a nearer installation for the same type around the place that calls it. Two callbacks that need the same effect
  for different types are refused, and so is one that's called under an installation for another type.

[Executable example](../conformance/extensions/cases/implementations/keyed-needs.telos)

### Effect parameters (§5.6.7)

A function can require the effect named by the request it receives.

```telos
fn execute<F, A>(request: Effect<F, A>) -> A requires F {
    Effect.perform(request)
}
```

In `execute(Effect<Workspace>.Read("notes"))`, the description fixes
`F` to `Workspace`. Only the invocation needs an implementation. The same
function accepts a request for `Reader<String>` and another for
`Reader<Int>` in one scope. Each call selects its own key.

The [executable example](../conformance/extensions/cases/generics/effect-parameters.telos)
also shows how `Job<F>` and `Model<F>` carry an effect argument. Run
`telos run --entry composed conformance/extensions/cases/generics/effect-parameters.telos`
from the repository root to try it.

### Implementations for an effect parameter (§5.6.8)

An implementation can answer every operation of whichever effect it is given.
`k` is the name of the operation and `args` holds its arguments. Each use names
the effect.

```telos
effect Log = say(text: String) -> Unit

impl Logged<F> for F requires { Log, F } {
    [k](args) => {
        Log.say(k)
        Effect.perform(Effect<F>.[k](args))
    }
}

fn counted() -> Int requires { Visits, Log } {
    Visits.Count given Logged<Visits>
}
```

`std/cache` is written this way. See
[how it works and what it doesn't cover](../blood/differences/any-effect.md) and
[an executable example](../blood/programs/every-effect.telos).

### Callable type annotations (§2.3.3, §5.8)

```telos
fn twice(f: fn(Int) -> Int requires Logger) -> Int requires Logger {
    f(f(1))
}
```

- `fn(A, B) -> C`, with an optional `requires` row, is a type anywhere a type is.
- Callbacks are checked against it at the call site (arity, arguments, result,
  row inclusion).

### Generic function types (§5.10)

```telos
fn both(f: fn<A>(A) -> A) {
    (f(1), f("x"))
}

fn main() {
    both(fn(x) { x })
}
```

- `fn<A>(A) -> A` is a function for every `A`, and `both` uses it at two types.
- You write these types, they're never inferred: without the annotation, `f` has one type.
- A function's name, a closure or a value that has such a type already fits. What another call returns doesn't, so
  `both(make())` is rejected unless `make` says that it returns one.
- What it requires can't depend on `A`: `fn<A>(A) -> String requires Show<A>` is rejected.
- `x |> f` decides the type of `x` first, so pass a generic function in the parentheses.

### Requirement rows and spreads (§5.8)

```telos
fn with_log<R>(f: fn() -> Int requires { Logger, ..R }) -> Int requires R {
    f() given Quiet
}
```

- `..R` in a `requires` row is a row variable; it is rigid in the declaring
  function and instantiated fresh at each call.
- Handling `Logger` around `f()` discharges it; the rest flows to the caller
  through `R`.
- A row spread alone as a type argument (`List<..R>`) is rejected as unsupported.

### Error parameters (§5, §8.1)

```telos
error Slow

fn or_slow<A, E>(body: fn() -> Result<A, E>, late: Bool) -> Result<A, Slow | E> {
    late ? {
        Slow
    }
    body()
}
```

- A type parameter of a function that is used in the error set of a `Result` stands for a
  set of errors, `Never` included. In `Slow | ..E`, `..E` means the same as `E`. Used as a value type or a
  requirement as well, it is an error.
- The body can pass its errors on, but can't name one of them: a `match` needs an arm for
  whatever `E` has.
- At a call, what the caller passes for `Slow | E` and isn't `Slow` is one of `E`.
- `==` and text on a `Result<A, E>` ask the caller for `Equal` and `Display`, as they do
  for a type parameter.
- `telos check --types` prints the name of the parameter: `Result<'a, Slow | E>`.
- Without an annotation, an error set that callers add errors to has a variable like an inferred type does.
  `fn f(r) { r! + 1 }` is `fn(Result<Int, 'a>) -> Result<Int, 'a>`, and `Slow | 'a` is `Slow` and whatever else a
  caller has. `telos doc` writes the same header with a parameter, `<E>(r: Result<Int, E>)`. `Never` is a set that
  nobody adds to.
- The parameters of types, effects and implementations can't stand for errors yet.

### Full computation rows and `*` (§5.8.2)

```telos
fn traverse<A, B, R>(items: List<A>, f: fn(A) -> B ..R) -> List<B> ..R {
    mut results = []
    for item in items {
        let value = f(item)*
        results = [value]
    }
    results
}
```

- `-> B ..R` binds `R` to the callback's whole outcome: requirements, expected
  errors and absence. At a call, `R` is solved from the argument; the result is
  `B` projected through `R` (`Result<List<Int>, Zero>`, `List<Int>?` or plain
  `List<Int>` in the example above).
- `e*` forwards `e`'s row: it unwraps the success value and returns early with
  the same failure or absence. It is accepted only where the enclosing
  function's return spreads the same row variable; `*` on a concrete
  `Result`/`Option` is rejected with a pointer to `!`, `?` and `!?`.
- At run time a full-row function receives a hidden evidence parameter naming
  the projection (none, `Result`, `Option`, both) the caller solved; `*` and
  the function's tails read it, so the same compiled body serves every
  instantiation.

## Implementation selection

A call can resolve a generic requirement to a canonical implementation
such as `impl Display<Int>` (§5.6). The checker also supports implementation
expressions, forwarding, projections and interface inclusion (§6.1).

A function or closure that requires an interface can also ask the interfaces that
it includes (§5.6.5): what answers the larger one answers them. The clause has to list
an included interface itself when two listed ones include it, beside a row variable,
when a forked task asks it, when it has type parameters, and on an `impl`.

A declaration can require several instances of one generic effect. For example,
`requires { Display<A>, Display<B> }` gives the body two slots. The checker resolves
the slots at the call and uses scoped bindings to pass the selected handlers.
If both keys become `Int`, the slots share one handler. The runtime does no type
lookup. When the host answers, the slot of the entry says which instance asks, and the
request carries its [type arguments](host-contract.md#entry). See `lib/std/iterate.telos` for the two prerequisites of `Zipped`.

## Typed callback and member requirements

Try `telos run --entry callbacks examples/conditional-rows.telos`. The example
passes a polymorphic function to `List.map` and displays two unrelated unions
in a single call.

A requirement row stores the ordinary effect names used by the inclusion graph
and a typed contract for evidence. A contract holds instance arguments, the
instances declared by callable parameters and any deferred member folds.
`Store::instantiate` uses one substitution for the function type and the
contract, including any types used inside keys. Member payloads and answers
remain rigid within their arms.

For `apply(render, 1)`, the argument `1` fixes the input of `render` before
evidence selection. The checker routes `Show<Int>` at the call. A callback
adapter maps private slots to the names expected by the callback. Two callbacks
can use the same effect with different keys, and the enclosing function can
have its own requirements. Where a callback's row lists instances beside a row variable, as in
`requires { Reads<T>, R }`, the variable takes all the others, also those of the same effect
with another key. When the function has a `requires` clause of its own, the clause bounds what the callback needs too, so
`requires Setting<String>` refuses a callback that needs `Setting<Int>`: list that instance as well, or use a row variable.
A typed request that would cross a matching local
installation or fork needs an explicit instance on the callback parameter.

For `List.map(events, display)`, the element type fixes the family. An open
family stays on the caller's row. A closed family allows the checker to lower
the arms and resolve the concrete keys. Functions and structural implementations
share residual slot assignment and key improvement. Structural headers are
materialized for the existing coverage, overlap and decrease checks.

See the [code sharing investigation](member-code-sharing.md) for the remaining
specialization costs.

## Not supported (rejected at load)

- A full-row function used as a first-class value (`let f = traverse`): the
  evidence is passed only to direct calls.
- Calls through a parameter or a `let` copy of a generic effect reference.
  The reference type loses the instance's type arguments, so the checker
  can't verify `fn f(r) { r.Show(1) }` and rejects it, and
  `fn f(r: Display<Int>)` has no meaning yet. Write
  `fn f() requires { r: Display<Int> }`, or call through the alias bound by
  `given ... as`. For example, if `Plus` implements `Display<Int>`, the checker
  knows enough in `{ ... } given Plus as d` to reject `d.Show("s")`.

The extension cases under `conformance/extensions/cases/{callables,generics,rows}`
track this: run `mise run conformance:extensions --feature generics-rows-impls`.
