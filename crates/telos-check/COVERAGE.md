# telos-check: coverage

`telos-check` checks a parsed program without running it. It started as a port
of the TypeScript checker (`src/check/`, removed after commit 899777c) and follows the canonical spec where the prototype
differs. `check` returns a `CheckReport`; `load`/`admit` gate a program on it.

## Result

- `status`: `rejected` if any diagnostic is an error, else `incomplete` if any is
  incomplete, else `verified`. Warnings do not change it.
- `diagnostics`: `Phase::Check` diagnostics with byte spans, sorted by position.
  Codes are in `src/codes.rs`.
- `types`: the type of each top-level function, `impl` and machine, without its
  requirement row.
- `signatures`: the interface of each name in `types` for a native loader
  (`Signature`): kind, parameter and result types, handled effect, the inferred
  requirement row (`requires`), the written bound (`declared`), and the parameters
  whose callbacks' rows a call inherits (`callback_params`).
  `CheckReport::requirements(name)` reads the row.
- `elaboration`: every Ok/Some insertion (§8.3.2) with its span, wrap and target.
  The runtime applies exactly these.

## Checked

| Area                                | Checked                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| ----------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Declarations                        | duplicates, unknown types and type arity, error names outside a `Result` error set, effect operation signatures, error payloads, `requires` naming non-effects                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Scope                               | unknown names; assignment to immutable bindings and globals                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Inference                           | Hindley–Milner with error rows; top-level functions, handlers and machines generalized per strongly connected group, in dependency order; local `let`s monomorphic; annotations                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Calls                               | arity, argument types, `_` holes, pipes, non-callables, closures                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Operators                           | `+ - *` and comparisons on Int, `&&                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |     | `on Bool, unary`-`; `==`/`!=` on one type without functions, handlers or effects (also when that is learnt later in the group) |
| Control flow                        | `if` condition, branch agreement, `if` without `else` must be `()`; divergence (`Never`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Errors (§8.1–8.2)                   | an error occurrence raises at the nearest function, closure or returning clause; `Err(e)` captures; `!` needs a `Result` (and still unwraps `Result<A, Never>`); undeclared errors; failing without an error layer; a discarded `Result` in statement position is an error (§8.2; the prototype warns)                                                                                                                                                                                                                                                                                                                  |
| Completion (§8.3.2–8.3.3)           | each tail of a declared destination is checked as is, then with `Some`/`Ok`, then `Ok(Some(..))`; undeclared destinations infer the least outer shape from tails and failures. Tails pass through blocks and the arms of `if`/`match`                                                                                                                                                                                                                                                                                                                                                                                   |
| Patterns                            | types against the scrutinee, constructor arity, binders (duplicates, or-pattern agreement); usefulness and exhaustiveness (Maranget), with error sets closed when the scrutinee fixes one                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Effects                             | `E.Op`, live references, effect-typed parameters; arguments and answers                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| Implementations                     | clause operations and arities, parameters, answers, failures against the answer's error set, coverage (literal-only coverage warns)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Machines                            | state constructors, `initial`, transitions (next state or `(state, reply)`), replies completed like returns (`Target::Reply`), coverage over state and arguments                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `with`                              | a configured handler or a live reference; unconfigured handlers with parameters; `as` aliases                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Requirement rows (§5)               | inferred per declaration alongside its type: performing `E.Op` requires `E`; a call adds the callee's row; `with h` discharges `h`'s effect from its body and adds what `h`'s setup and clauses need at installation (configuring a handler runs nothing); partial application runs nothing until the full call. Function types carry a row variable, so rows are polymorphic in callbacks (`fn apply(f) { f() }` requires what `f` requires, per call) and a returned closure's row reaches whoever invokes it. Recursive groups reach a fixed point. A live reference (`c.Op`, `c: E`) is not an implicit requirement |
| Private cells (§5)                  | a `mut` binding captured by a closure is a private cell. While the closure stays in the creating frame nothing is required; when it may escape (through the result, an outer `mut` or an operation argument) the creator and the closure's invokers require `Heap`. Reads of a cell's value (`let s = count`) do not capture it                                                                                                                                                                                                                                                                                         |
| Instance lifetimes (§6.3)           | a live reference `c` from `with h as c` must not outlive its `with`: a `capture` error where a value retaining it (through closures, records, tuples, variants, a callee's result or an argument a callee keeps, an operation argument, an outer `mut`, or `return`) leaves the installation. Runs on ill-typed programs too, alongside type errors. Promoted `mut` cells are recorded in `CheckReport::promoted` (the `Heap` requirement itself is row inference's)                                                                                                                                                    |
| One-shot continuations (§7, §6.4.2) | `resume` is affine: an `affine` error where it may be used a second time on some path (aliases, closures over it, branches, loops), passed to a callee not known to use it once (by summary, including higher-order parameter results; `List.map` and other built-ins over lists), or retained by the clause's answer                                                                                                                                                                                                                                                                                                   |
| `requires` bounds                   | a written row on a function, closure, `impl` or machine bounds its inferred row (`requires {}` = none); an effect outside the bound is a `requirements` error naming it, and callers see the written row                                                                                                                                                                                                                                                                                                                                                                                                                |

## Reported as incomplete (`unchecked`)

- A failure in `impl`/machine setup, `initial` or a clause `with resume`: its
  destination is the installing function, known only at run time.
- An inferred return whose tail has a generic type while other tails need a
  wrapper: wrapping cannot be decided statically (§8.3.3 asks for an annotation).
- `==`/`!=` on a type that stays generic.
- `.Op` on a receiver of unknown type when several effects declare `Op`.
- `with` over a value of generic type.
- Error patterns mixing several error sets in one match.
- A declaration whose type stays partly unknown without a reported error.

Error coverage closes an error family only when the scrutinee's error set is known
before its patterns are read (declared, or produced by the matched expression). A
generic scrutinee (`fn f(r) { match r { Err(A) => .. Err(e) => .. } }`) keeps its
errors open: the catch-all is reachable and naming some errors is not a missing case.

## Conformance (`conformance/cases`, 83 fixtures)

Static rejection at load is the spec's behaviour; where the reference only fails a
call at run time (fixtures marked as quirks, and embedded negative functions such as
`wrong_arity` in `calls/direct-calls`), `check` rejects the whole program. On that
reading every core fixture agrees except these check-report differences (spans follow the
reference: annotation errors at the declaration, `let` or closure that writes the
annotation; a body whose value is its only tail, and an undecidable generic tail, at
the body; disagreeing tails at their `if` or match arm):

- `missing-ok`: the spec inserts `Ok` (§8.3.2); the prototype asks for it. Verified.
- `unused-result-warning`: §8.2 rejects a discarded `Result`; the prototype warns.

Extensions (`conformance/extensions`) are not supported: 69 of 100 fixtures stop at
the parser (contracts, concurrency, `break`/`return`, numerics); the concurrency
fixtures that parse fail on the unknown built-in `Task`.

## Not yet ported (follow-on work)

- Requirement rows of local `let`-bound closures are monomorphic like their types;
  a closure stored in a data structure keeps its row only as long as the structure's
  type does (rows are not tracked through records or user generics).
- `Heap` escape is decided per frame, conservatively: any capture that may leave the
  frame counts, without alias analysis.
- Impl completeness beyond clause coverage, typed coverage of records and user
  generics, answer contracts (§10.9).
- Generalization of local `let`s and closures.
- Reporting more than one missing case per match.
