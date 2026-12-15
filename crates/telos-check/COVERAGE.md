# telos-check: coverage

`telos-check` checks a parsed program without running it. It ports `src/check/`
(see `src/check/COVERAGE.md`) and follows the canonical spec where the prototype
differs. `check` returns a `CheckReport`; `load`/`admit` gate a program on it.

## Result

- `status`: `rejected` if any diagnostic is an error, else `incomplete` if any is
  incomplete, else `verified`. Warnings do not change it.
- `diagnostics`: `Phase::Check` diagnostics with byte spans, sorted by position.
  Codes are in `src/codes.rs`.
- `types`: the type of each top-level function, `impl` and machine. Requirement
  rows are not included (see below).
- `elaboration`: every Ok/Some insertion (§8.3.2) with its span, wrap and target.
  The runtime applies exactly these.

## Checked

| Area | Checked |
| --- | --- |
| Declarations | duplicates, unknown types and type arity, error names outside a `Result` error set, effect operation signatures, error payloads, `requires` naming non-effects |
| Scope | unknown names; assignment to immutable bindings and globals |
| Inference | Hindley–Milner with error rows; top-level functions, handlers and machines generalized per strongly connected group, in dependency order; local `let`s monomorphic; annotations |
| Calls | arity, argument types, `_` holes, pipes, non-callables, closures |
| Operators | `+ - *` and comparisons on Int, `&& ||` on Bool, unary `-`; `==`/`!=` on one type without functions, handlers or effects (also when that is learnt later in the group) |
| Control flow | `if` condition, branch agreement, `if` without `else` must be `()`; divergence (`Never`) |
| Errors (§8.1–8.2) | an error occurrence raises at the nearest function, closure or returning clause; `Err(e)` captures; `!` needs a `Result` (and still unwraps `Result<A, Never>`); undeclared errors; failing without an error layer; a discarded `Result` in statement position is an error (§8.2; the prototype warns) |
| Completion (§8.3.2–8.3.3) | each tail of a declared destination is checked as is, then with `Some`/`Ok`, then `Ok(Some(..))`; undeclared destinations infer the least outer shape from tails and failures. Tails pass through blocks and the arms of `if`/`match` |
| Patterns | types against the scrutinee, constructor arity, binders (duplicates, or-pattern agreement); usefulness and exhaustiveness (Maranget), with error sets closed when the scrutinee fixes one |
| Effects | `E.Op`, live references, effect-typed parameters; arguments and answers |
| Implementations | clause operations and arities, parameters, answers, failures against the answer's error set, coverage (literal-only coverage warns) |
| Machines | state constructors, `initial`, transitions (next state or `(state, reply)`), replies completed like returns (`Target::Reply`), coverage over state and arguments |
| `with` | a configured handler or a live reference; unconfigured handlers with parameters; `as` aliases |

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

## Not yet ported (follow-on work)

- Requirement (effect) rows: the prototype reuses `src/requirements.ts`; types
  here carry no effect rows and `types` omits `requires`.
- Impl completeness beyond clause coverage, typed coverage of records and user
  generics, answer contracts (§10.9).
- Generalization of local `let`s and closures.
- Reporting more than one missing case per match.
