# Spec mode

The core corpus (`conformance/cases`) records what the TypeScript reference
snapshot does. **Reference mode** (the default) judges an implementation
against exactly that. **Spec mode** judges it against the canonical spec where
the spec is known to differ from the reference:

```sh
cargo run -p telos-conformance -- --spec      # spec mode
cargo run -p telos-conformance -- --both      # reference mode, then spec mode
node conformance/run.ts --spec                 # verify the split fixtures against the reference
node conformance/run.ts --spec --capture ID    # (re)capture a split fixture
```

The case files are never edited for spec mode. It applies, at run time, the
reviewed overrides in `overrides.json` and adds the split fixtures in
`cases/`. The code is `src/spec.rs`; `tests/spec.rs` pins it.

## What an override may change

Only a case's `load` outcome and/or its `check` report. Never a signature or a
run: runtime semantics stay the reference's. Each override has a `basis`, and
the basis fixes its shape:

| basis | spec | reference | spec mode |
|---|---|---|---|
| `load-time-typing` (47) | §2, §10: a program is checked when it loads | loads ill-typed code, fails when it runs; checker opt-in | `load` becomes a located `runtime`-kind failure |
| `completion` (1) | §8.3.2: a tail completes a `Result` destination with `Ok` | inserts `Ok` only in bodies that can fail | `check` becomes `verified` (`checker/missing-ok`) |
| `discarded-result` (1) | §8.2: an implicitly discarded `Result` is rejected | warns | `check` rejects with the reference's own diagnostic, as an error; `load` fails there (`checker/unused-result-warning`) |

Every override cites spec sections (`§…`) and gives a reason for the reviewer.

## Split fixtures

A program that mixes well-typed and ill-typed functions is rejected as a whole
under the spec, which would hide every run of its well-typed part. Five cases do
(`calls/direct-calls`, `calls/pipes`, `effects/handlers`,
`failures/intrinsic-errors`, `machines/instances`). Each is split, line for line
(lines are only blanked, so locations do not move), into `cases/<case>/typed`
(the ill-typed functions blanked) and one fixture per ill-typed function. The
splits are ordinary corpus cases captured from the reference, so their runs and
signatures are reference observations too.

The override of a split case says where its runs go: `{"split": [ids]}` (moved
unchanged to the splits) or `"rejected-at-load"` (an ill-typed split's runs were
runtime failures of the ill-typed code; under the spec the program never loads,
and its `load` item checks that instead). The report ends with a ledger of the
overrides applied and every run moved or superseded.

## Guards against masking

`validate` (run whenever spec mode opens) refuses an override that:

- cites no `§` section or gives no reason;
- changes nothing (equals the reference expectation), or has a shape its basis
  does not allow;
- disagrees with the reference checker's own normative report: a static
  rejection sits at the reference check's first error, and a split case's at its
  first ill-typed split's. An override is therefore never derived from the Rust
  checker's output, and a case with no reference check report cannot be
  rejected (this is why `aliases/pattern-aliases`, a `telos-check` false
  positive, stays a visible failure);
- displaces runs or signatures without accounting for every one: each must
  appear, unchanged (name, tier, requests, outcome), in exactly the listed
  splits, or be superseded by a rejected split; splits must cover every line of
  the original and change none.

## Counts (`tests/spec.rs`)

Spec mode, 96 cases (83 core + 13 splits): items normative 145 pass / 22 fail /
93 pending, legacy 8 / 0 / 2; runs normative 0 / 6 / 65, legacy 0 / 0 / 2.
Runs moved to splits: 39 normative, 7 legacy; superseded by a static rejection:
2 normative, 20 legacy.

Reference mode for comparison: items normative 87 / 107 / 37, legacy 8 / 26 / 1;
runs normative 0 / 45 / 28, legacy 0 / 21 / 1.

The 22 normative failures left are `telos-check` discrepancies, not spec
differences; `tests/spec.rs` lists them:

- `aliases/pattern-aliases`: rejected for an `unreachable` arm after
  `Err(NotFound(id) as e)` (likely false positive); blocks its 6 normative runs.
- Columns differ from the reference: `checker/error-type-position`,
  `checker/if-branch-mismatch`, `checker/return-type-mismatch`,
  `checker/unknown-type` (load and check).
- `effects/row-violation`: requirement rows are not checked (verifies).
- `failures/intrinsic-errors` (and its two splits): the first check
  diagnostic is at 46:18; the reference's (`unchecked`, the generic `raise`
  tail) is at 44:13.
- `machines/door-alternatives-bind-different-names` (`pattern` for `machine`),
  `machines/door-unknown-state` (one extra `machine` diagnostic).
- `patterns/mixed-pattern-kinds`: a syntax error at the arm, not the `match`.
