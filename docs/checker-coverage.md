# What the checker checks

The checker (`blood/check/`) checks a parsed program without running it.
`check` returns a `CheckReport`; `load`/`admit` gate a program on it.

## Result

- `status`: `rejected` if any diagnostic is an error, else `incomplete` if any is
  incomplete, else `verified`. Warnings do not change it.
- `diagnostics`: `Phase::Check` diagnostics with byte spans, sorted by position.
  Codes are in `blood/check/codes.blood`.
- `types`: the type of each top-level function, `impl` and machine, without its
  requirement row.
- `signatures`: the interface of each name in `types` for a native loader
  (`Signature`): kind, parameter and result types, handled effect, the inferred
  requirement row (`requires`), the written bound (`declared`), and the parameters
  whose callbacks' rows a call inherits (`callback_params`).
- `elaboration`: every Ok/Some insertion (§8.3.2) with its span, wrap and target.
  The runtime applies exactly these.

## Checked

| Area                                | Checked                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Declarations                        | duplicates, unknown types and type arity, error names outside a `Result` error set, effect operation signatures, error payloads, `requires` naming non-effects                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Scope                               | unknown names; assignment to immutable bindings and globals                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Inference                           | Hindley–Milner with error rows; top-level functions, handlers and machines generalized per strongly connected group, in dependency order; local `let`s monomorphic; annotations                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Calls                               | arity, argument types, `_` holes, pipes, non-callables, closures                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Operators                           | arithmetic and order on `Int`, `Float` and the fixed-width integers, order on `String`, `&&` and `\|\|` on `Bool`; `==`/`!=` on one type that has `Equal` (also when the type is learnt later in the group)                                                                                                                                                                                                                                                                                                                                                                                                              |
| Control flow                        | Boolean predicates, paired branch agreement, option construction, divergence (`Never`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Errors (§8.1–8.2)                   | an error occurrence raises at the nearest function, closure or returning clause; `Err(e)` captures; `!` needs a `Result` (and still unwraps `Result<A, Never>`); undeclared errors; failing without an error layer; a discarded `Result` in statement position is an error (§8.2)                                                                                                                                                                                                                                                                                                                                        |
| Completion (§8.3.2–8.3.3)           | each tail of a declared destination is checked as is, then with `Some`/`Ok`, then `Ok(Some(..))`; undeclared destinations infer the least outer shape from tails and failures. Tails pass through blocks and paired conditionals and `match` arms                                                                                                                                                                                                                                                                                                                                                                        |
| Patterns                            | types against the scrutinee, constructor arity, binders (duplicates, or-pattern agreement); usefulness and exhaustiveness (Maranget), with error sets closed when the scrutinee fixes one; guards are pure: they assign to nothing declared outside them and leave no loop or function                                                                                                                                                                                                                                                                                                                                   |
| Effects                             | `E.Op`, live references, effect-typed parameters; arguments and answers                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| Implementations                     | clause operations and arities, parameters, answers, failures against the answer's error set, coverage (literal-only coverage warns)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Machines                            | state constructors, `initial`, transitions (next state or `(state, reply)`), replies completed like returns (`Target::Reply`), coverage over state and arguments (literal-only coverage warns)                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Actors (§9.8)                       | messages, their clauses and answers as an implementation's; the state, the parameters, the messages and their answers are data; an actor that asks itself; what leaves the body of `given` for one                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `given`                             | a configured handler or a live reference; unconfigured handlers with parameters; `as` aliases                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Requirement rows (§5)               | inferred per declaration alongside its type: performing `E.Op` requires `E`; a call adds the callee's row; `given H` discharges `H`'s effect from its body and adds what `h`'s setup and clauses need at installation (configuring a handler runs nothing); partial application runs nothing until the full call. Function types carry a row variable, so rows are polymorphic in callbacks (`fn apply(f) { f() }` requires what `f` requires, per call) and a returned closure's row reaches whoever invokes it. Recursive groups reach a fixed point. A live reference (`c.Op`, `c: E`) is not an implicit requirement |
| Private cells (§5)                  | a `mut` binding captured by a closure is a private cell. While the closure stays in the creating frame nothing is required; when it may escape (through the result, an outer `mut` or an operation argument) the checker rejects it; a value whose type is owned data (`List<Int>`) never retains it. Reads of a cell's value (`let s = count`) do not capture it                                                                                                                                                                                                                                                        |
| Instance lifetimes (§6.3)           | a live reference `c` from `given H as c` must not outlive its `given`: a `capture` error where a value retaining it (through closures, records, tuples, variants, a callee's result or an argument a callee keeps, an operation argument, what text shows or `for` visits, an outer `mut`, or `return`) leaves the installation. Runs on ill-typed programs too. Private mutable bindings obey the same confinement principle                                                                                                                                                                                            |
| One-shot continuations (§7, §6.4.2) | `resume` is affine: an `affine` error where it may be used a second time on some path (aliases, closures over it, branches, loops), passed to a callee not known to use it once (by summary, including higher-order parameter results; `List.map` and other built-ins over lists), or retained by the clause's answer                                                                                                                                                                                                                                                                                                    |
| `requires` bounds                   | a written row on a function, closure, `impl` or machine bounds its inferred row (`requires {}` = none); an effect outside the bound is a `requirements` error naming it, and callers see the written row                                                                                                                                                                                                                                                                                                                                                                                                                 |

## Reported as incomplete (`unchecked`)

- A failure in an explicit continuation or completion clause: its destination is the
  installing function, known only at run time. A failure in `impl`/machine setup or
  `initial` is part of the implementation's type and goes to whoever installs it. It is
  reported only where the setup's errors are still being inferred.
- `actor` on an implementation of type `Impl<E>` when another implementation of `E` with an
  explicit continuation or completion clause is also given that type.
- An inferred return whose tail has a generic type while other tails need a
  wrapper: wrapping cannot be decided statically (§8.3.3 asks for an annotation).
- `==`/`!=` where nothing tells the type, as in `let f = fn(a, b) { a == b }`.
- `given` over a value of generic type.
- Error patterns on a value whose type only the operation matched beside it tells, as in
  `(Store.Get, Err(E))` on an `(Effect<Store, A>, A)`.
- A declaration whose type stays partly unknown without a reported error.

Error coverage closes an error family only when the scrutinee's error set is known
before its patterns are read (declared, or produced by the matched expression). A
generic scrutinee (`fn f(r) { match r { Err(A) => .. Err(e) => .. } }`) keeps its
errors open: the catch-all is reachable and naming some errors is not a missing case.

## Conformance

A program is refused whole, so an ill-typed function blocks every run of a case. See
[static rejection at load](../conformance/README.md#static-rejection-at-load).

The [extension cases](../conformance/extensions/README.md) cover additional
features, including [answer contracts](answer-contracts.md).

## Checker limits

- Local `let` bindings and closures are monomorphic, including their requirement rows.
- A function that captures nothing can still invoke an argument twice or return
  a borrowed argument. At a branch or mutable assignment, the capture checker
  relies on a callable summary only when every reaching value shares it. A
  nested closure reading a mutable cell cannot assume its initial summary.
  This can reject safe calls through distinct but equivalent functions or a
  captured cell that never changes. An immutable snapshot keeps its summary.
  The [search for escapes](../blood/lifetimes/README.md) tries the lifetime checks.
- Mutable capture escape is decided per frame, conservatively: any capture that may leave the
  frame counts, without alias analysis.
- `Impl<...>` with `requires` or several effects. What an implementation needs is inferred
  through its `Impl<E>` parameter.
- Impl completeness beyond clause coverage, and user generics.
- An alias of some cases of a union, as in `(Tap(n) | Move(n)) as c`, has the type of the whole
  union and not of those cases (§2.3.6). An alias of errors has just those errors.
- Reporting more than one missing case per match.
