# Generics, callable annotations and rows (Rust implementation)

Spec §2.3.3, §5.6, §5.7, §5.8 (with §8.3.1 for the projections `*` produces).
What the Rust crates accept, check and run, and what they still reject.

## Supported

### Generic functions and effects (§5.6)

```telos
effect Display<T> =
    | Show(value: T) -> String

impl hexadecimal() for Display<Int> {
    Show(value) => "hex"
}

fn show<T>(value: T) -> String requires Display<T> {
    Display.Show(value)
}
```

- `fn f<A, B>`, `effect E<T>`, `impl h<T>(...) for E<T?>` parse and check.
  Type parameters are upper-case names, rigid inside the declaration's body.
- A requirement names the effect with its arguments (`requires Display<Int>`).
  A request inside a declaration uses the arguments that declaration wrote, so
  `Display.Show(value)` checks `value: Int` under `requires Display<Int>`.
  Writing a generic effect without its arguments is rejected.
- An `impl` instantiates the effect with its written arguments; its clauses are
  checked against that instance (parameters and answers).
- Installation matches by effect name; the installer type is `Impl<A, E>`
  (§6.1.8), whatever the implementation's name.

### Callable type annotations (§2.3.3, §5.8)

```telos
fn twice(f: fn(Int) -> Int requires Logger) -> Int requires Logger { f(f(1)) }
```

- `fn(A, B) -> C`, with an optional `requires` row, is a type anywhere a type is.
- Callbacks are checked against it at the call site (arity, arguments, result,
  row inclusion).

### Requirement rows and spreads (§5.8)

```telos
fn with_log<R>(f: fn() -> Int requires Logger | ..R) -> Int requires R {
    f() with quiet
}
```

- `..R` in a `requires` row is a row variable; it is rigid in the declaring
  function and instantiated fresh at each call.
- Handling `Logger` around `f()` discharges it; the rest flows to the caller
  through `R`.
- A row spread alone as a type argument (`List<..R>`) or in an error set is
  rejected as unsupported.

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

## Not supported (rejected at load)

- A full-row function used as a first-class value (`let f = traverse`): the
  evidence is passed only to direct calls.
- Generic implementation selection (§5.6): canonical implementations
  (`impl Display<Int>` without a name), overlapping-instance checks, and
  "a concrete implementation cannot solve a generic requirement".
- Implementation expressions, forwarding, projections and interface inclusion
  (§6.1): `with h.only(...)`, `impl ... = other`, inline/anonymous implementations.
- Generic machines.
- A request through a live reference of a generic effect other than the alias
  a `with ... as` binds (a parameter, a `let` copy): a reference's type does
  not carry the instance's type arguments, so `fn f(r) { r.Show(1) }` is
  rejected as unchecked. Through the alias the request is checked against the
  installed instance (`d.Show("s")` under `with plus as d`, `plus` for
  `Display<Int>`, is a type error).

The extension cases under `conformance/extensions/cases/{callables,generics,rows}`
track this: run `telos-conformance --feature generics-rows-impls`.
