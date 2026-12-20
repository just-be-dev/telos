# telos-formal: an SMT-backed bug finder for match coverage

Developer tooling. It looks for cases where the Telos checker and runtime disagree
with an independent, solver-checked statement of what a `match` means. It is a bounded
bug finder, not a proof about the language: a clean run says "no counterexample within
the bounds below", nothing more.

Nothing here is shipped or linked into Telos. Python 3.12 and Z3 (`z3-solver`, MIT,
runs locally) are installed by `uv` into `formal/.venv` from `uv.lock`.

## Run it

    mise run formal:quick         # ~2 minutes: at most 2 arms, 500 samples per scenario
    mise run formal:check         # the full bounds below, 4,000 samples per scenario (3 to 5 minutes on 10 cores)
    mise run formal:replay        # run the minimized findings in formal/findings again
    mise run formal:sensitivity   # seeded mutations and the pre-fix revision (slow: builds each)

`formal:check` exits 1 when it finds something that is not listed in
`known/main.json`. Directly (from `formal/`):

    uv run python -m telos_formal run --scenario open --samples 3000 --out out/x --telos PATH
    uv run python -m telos_formal minimize out/x/findings.jsonl --out findings
    uv run python -m telos_formal replay findings/*.telos --telos PATH

A run writes `summary.json` (bounds, counts per group, findings per kind, the cases it
could not compare) and `findings.jsonl` (one case per line with the checker's verdict,
the model's verdict and a replay program).

## The invariants

Spec §2.3.4: "Coverage is checked using the fully resolved type. […] Guarded arms do
not prove coverage" and "a generic match must also account for any unknown tail".
§2.3.7 gives ranges, §2.3.6 aliases, §8.2 results and error sets.

For a `match` over a scrutinee of type T, with the model's meaning of patterns:

1. **Soundness.** If the checker says `verified`, no value of T reaches the match that
   no arm matches. A violation is confirmed by running the solver's value through the
   real runtime and observing the `non-exhaustive` defect (exit 4).
2. **Coverage per spec.** `non-exhaustive` is reported exactly when the unguarded arms
   leave a value uncovered, and `unreachable` exactly for the first arm that earlier
   arms shadow (guarded arms shadow nothing).
3. **Runtime agreement.** For each arm the solver produces a value that reaches it
   first (and one no arm matches, if any). The real runtime must agree with the model
   on which patterns match each of these values, and on the arm the whole match selects.
4. **Open error sets** (scenario `open`). The scrutinee is a `Result` whose error set
   is inferred (`fn h(r) { match r { … } }`) and callers pass concrete error sets. The
   program must be rejected whenever a caller can pass an error no arm covers, and
   accepted when every caller value is covered, the match covers its own row and no
   arm is unreachable. The unknown tail of the row is modelled as one extra error
   `Other` that no pattern can name.

## How it works

    gen.py / open_errors.py      cases: (type, arms) and (shape, arms, callers)
    model.py                     the semantics as Z3 formulas; no code shared with Telos
    telos.py                     the real thing: `telos check` and `telos run` over stdin
    closed.py / open_errors.py   judge: compare, classify, build a replay program
    minimize.py                  shrink findings; write and replay `.telos` files

A type becomes a Z3 datatype (`Int` is mathematical integers, `String` an infinite set
of atoms). A pattern becomes a predicate. "Is the match exhaustive" is "is the
conjunction of the negated arms unsatisfiable"; "is arm i reachable" is "is arm i and
not any earlier unguarded arm satisfiable". Every satisfying assignment is printed as
a Telos expression and run. The checker itself uses a Maranget pattern matrix
(`crates/telos-check/src/checker/coverage.rs`) and the runtime a compiled matcher
(`crates/telos-runtime/src/patterns.rs`); the model shares neither code nor method.

## Bounds

Scenario `closed`, annotated scrutinee. Exhaustive groups enumerate every list of up
to K arms over the complete pool of patterns of depth at most D for the type:
wildcard, constructors, tuples, `true`/`false`, the `Int` patterns `0`, `1`, `0..1`,
`1..3`, `-2..0` and `9223372036854775808` (a reduced set inside compound types), the
strings `"a"`, `""`, `"é"`. The exhaustive groups have no or-patterns, aliases or
guards; those come from the sampler.

| type | D | K | | type | D | K |
|---|---|---|---|---|---|---|
| Bool | 1 | 4 | | Result<Bool, A> | 2 | 4 |
| Unit | 1 | 3 | | Result<Unit, A \| B> | 2 | 3 |
| Int | 1 | 4 | | Result<Bool, A \| B> | 3 | 3 |
| String | 1 | 4 | | Nat (recursive) | 2 | 4 |
| Color (3 cases) | 1 | 4 | | Nat | 3 | 3 |
| Bool? | 2 | 4 | | Shape (payloads) | 2 | 3 |
| (Bool, Bool) | 2 | 3 | | (Color, Bool) | 2 | 3 |
| Bool?? | 2 | 3 | | Int?, (Int, Bool) | 2 | 3 |

That is 18,985 cases (see `gen.EXHAUSTIVE_TYPES`; the pools are subsets, listed in
`gen.py`). The sampler (`--samples`, `--seed`) adds cases the enumeration cannot
reach: up to 8 arms, depth 4, nested results, or-patterns, `as`, the guards `if t`
(true), `if f` (false) and `if n > 0` on a bound `Int`, built by partitioning the type
and then editing arms (drop, duplicate, swap, guard, narrow).

Scenario `open`: errors `A`, `B(code: Int)`, `C(flag: Bool, why: String)`; arms from a
pool of 9 `Result` patterns; six shapes of how the value reaches the match (`direct`,
through a `wrapper` function, in a `tuple`, through a `lambda`, after a `join` with
`Err(A)`, `nested` in a second match); every non-empty subset of the errors as the one
caller's set. Exhaustive: 3 arms for `direct` (5,733 cases), 2 arms for the others
(630 each). The sampler adds two callers and up to 8 arms.

## Assumptions and limits of the model

- Only `match` on values of the types above: no records, lists, variants, GADT-style
  effect operations (§5.9.1), `where` refinements or user newtypes.
- Guards are opaque booleans or `n > 0` on a bound `Int`; guard expressions with
  effects are out of scope.
- `Int` literals are small; no check of literal overflow or bignum behaviour.
- A case the checker itself declares `incomplete[unchecked]` is counted under
  `not_compared` in the summary and not judged (see the note in the findings report).
- Agreement with the runtime is checked on the solver's values, one per question, not
  on all values.
- `spec:` and `precision:` findings compare the checker with this reading of the
  prose; when they fire, read the spec paragraph before blaming the checker.

## Finding kinds

`soundness:` and `runtime:` findings are implementation bugs once confirmed by the
replay (the finding carries `confirmed`). `precision:` is a valid program rejected.
`spec:` is a diagnostic that differs from the prose. `harness:` means the generated
program hit a diagnostic the model does not cover: fix the generator or the model.
`crash:` is a panic or unexpected exit.

## Sensitivity

`mutations/*.patch` are one-line bugs seeded into the checker or runtime;
`scripts/build-rev.sh REV [PATCH]` builds a patched copy under `target/formal/rev/`
without touching the working tree, and `scripts/sensitivity.sh` requires each to be
detected: a confirmed `soundness:` finding for m1, m2, m4, m5 and the pre-fix revision
`d7baa17` (before the open-error-set fix in `7ace049`, a real, non-seeded bug), a
`runtime:` finding for m6, and a `precision:` finding for m3, which cannot be made
unsound by its one line.

Revision builds share one cargo target directory and take a lock
(`target/formal/build.lock`): a second build at the same time fails at once with exit
75 instead of racing. Remove the lock directory if a build was killed. `BUILD_TIMEOUT`
(seconds, default 900) bounds each build where `timeout` is installed.

## Extending

- A new type or pattern form: add the AST node and printer in `lang.py`, its sort and
  predicate in `model.py` (`sort_of`, `matches`, `show_value`), then add it to the
  pools in `gen.py`. Run `formal:quick`; `harness:` findings show printer mistakes.
- A new scenario (for example operation patterns of §5.9.1, or records): a module with
  `judge(model, case)`, `groups(args)` and `shrink_candidates(case)` like
  `open_errors.py`, registered in `cli.cases` and `cli._judge`.
- A new mutation: `git diff > formal/mutations/mN-name.patch` of a one-line change,
  and its scenario in `scripts/sensitivity.sh`.
- After fixing a finding in Telos, rerun and rewrite the baseline with
  `--write-baseline known/main.json`; `formal:replay` then reports the fixed files as
  differing, and they can be deleted.
