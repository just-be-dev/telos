# Static checker: coverage

`src/check/` checks a parsed script without running it: no Telos code,
handler setup or host function executes. It is opt-in; `load`, `call`, `run`
and the REPL behave as before. The one change outside `src/check/` is that
the parser now keeps the annotation of `let x: T = ...` in the AST (the
interpreter still ignores it).

## Result

`checkProgram(ast)` returns a `CheckReport`:

- `status`: `rejected` if any diagnostic is an `error`; otherwise
  `incomplete` if any is `incomplete`; otherwise `verified`. Warnings do not
  change the status.
- `diagnostics`: `{ code, severity, message, loc }`, sorted by position.
  Codes are listed in `diagnostics.ts`.
- `types`: the type of each top-level function, `impl` and machine, with the
  requirement row from `src/requirements.ts`.

`verified` means every construct below was checked. Whenever the checker
cannot establish something, it emits an `incomplete` diagnostic
(`unchecked`) instead of assuming it; a type left partly unknown without a
reported error is also reported as incomplete.

## What is checked

| Area                    | Checked                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Declarations            | duplicates (also inline machine effects), unknown types, type arity, error names used outside a `Result` error set, effect operation signatures, error payload types                                                                                                                                                                                                                                                                                    |
| Scope                   | unknown names, assignment to immutable bindings and to globals                                                                                                                                                                                                                                                                                                                                                                                          |
| Inference               | Hindley–Milner with let-generalization of top-level functions, handlers and machines, checked in dependency order (mutually recursive groups together); local `let`s are monomorphic; annotations on parameters, returns and `let` are checked                                                                                                                                                                                                          |
| Calls                   | arity, argument types, partial application with `_` holes, pipes (as the parser desugars them), calling a non-function, closures                                                                                                                                                                                                                                                                                                                        |
| Operators               | `+ - *` and comparisons on Int, `&& \|\|` on Bool, unary `-`; `==`/`!=` operands must have one type and must not contain functions, handlers or effects                                                                                                                                                                                                                                                                                                 |
| Control flow            | `if` condition Bool, branches agree, `if` without `else` must be `()`; blocks; `Never` from bare errors and `!` flows into any type                                                                                                                                                                                                                                                                                                                     |
| Errors and results (§8) | a bare error raises at the nearest function, closure or returning clause; `!` needs a `Result`; inferred error rows; failures against declared `Result` error sets (`undeclared-error`) and against returns without error layer (`no-error-layer`); `Err(...)` operand rules; a body that cannot fail but is declared `Result<…>` must write `Ok` (`missing-ok`, as the runtime only inserts `Ok` in failing bodies); a discarded `Result` is a warning |
| Patterns                | pattern types against the scrutinee, constructor arity, binders (via `checkBinders`), or-pattern bindings agree; usefulness and exhaustiveness via `analyzeCoverage` from `src/patterns.ts`, with error constructors of a known error set treated as a closed family so a missing `Err(X)` is reported                                                                                                                                                  |
| Effects                 | operation selection (`E.Op`, live references `a.Op`, parameters annotated with an effect), operation arguments and answers                                                                                                                                                                                                                                                                                                                              |
| Implementations         | clause operations exist and arities match, patterns typed against parameters, answers against the operation's answer (implicit `Ok` as at run time), failures against the answer's error set, `with resume` continuation types, the answer type of non-resuming clauses joined with the handled body, missing clauses (error), unreachable clauses, coverage of clause patterns (literal-only gaps that the runtime leaves to dispatch are a warning)   |
| Machines                | state constructors and field types, `initial` state, transition values (next state, or `(state, reply)` for operations with a payload; reply type; no `Result` reply), failures against the operation's error set; coverage, shadowing and the rest via `checkMachine` from `src/machine.ts`                                                                                                                                                            |
| `with`                  | the implementation is a configured handler (or a live reference); handlers with parameters must be configured; aliases `with h() as a`                                                                                                                                                                                                                                                                                                                  |
| Requirements            | reused unchanged from `src/requirements.ts`; its errors become `requirements` diagnostics                                                                                                                                                                                                                                                                                                                                                               |

## Reported as incomplete

- A failure inside `impl`/machine setup, a machine's `initial`, or a clause
  `with resume`: it propagates to whichever function installs the handler,
  which is only known at run time.
- A failing body whose value has a generic type: whether the runtime wraps it
  in `Ok` depends on the value.
- `==`/`!=` on a value whose type stays generic.
- `.Op` on a receiver of unknown type when several effects declare `Op`.
- `with` over a value of generic type.
- Error patterns that mix several error sets in one match.
- A function used before its type is known (not reachable with dependency
  ordering, kept as a guard).

## Not checked (outside what `verified` claims)

- Requirement rows are exactly the load-time analysis of
  `src/requirements.ts`, with its documented limits (unknown callbacks,
  values through mutable cells or answers may hide dependencies). The
  checker's types do not carry effect rows.
- Host answers are trusted to match the operation's declared answer type;
  at run time `checkValue` checks only base types.
- No row polymorphism, records, user generics or `Option` constructors (the
  prototype has none); `Option<T>` is accepted in annotations only.
- Local `let` bindings are not generalized, so a local polymorphic closure
  used at two types is rejected although it would run.

## Remaining work

- Generalize local `let`s (value restriction) and closures.
- Carry requirement rows in function types instead of reusing the separate
  analysis, so higher-order code gets precise rows.
- Type failures of setup, `initial` and resuming clauses against the
  installing function once the spec fixes that destination.
- Report several missing cases per match (the coverage analysis returns the
  first witness).
- Spans (end positions) in diagnostics; the AST only records starts.
