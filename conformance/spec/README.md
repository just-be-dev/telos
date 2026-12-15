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
| `load-time-typing` (48) | §2, §10: a program is checked when it loads | loads ill-typed code, fails when it runs, or rejects it outside its checker; checker opt-in | `load` becomes a located `runtime`-kind failure at the reference check's first error (`patterns/mixed-pattern-kinds` moves the reference loader's rejection at the `match` to the arm its check rejects) |
| `completion` (1) | §8.3.2: a tail completes a `Result` destination with `Ok` | inserts `Ok` only in bodies that can fail | `check` becomes `verified` (`checker/missing-ok`) |
| `discarded-result` (1) | §8.2: an implicitly discarded `Result` is rejected | warns | `check` rejects with the reference's own diagnostic, as an error; `load` fails there (`checker/unused-result-warning`) |
| `ambiguity` (1) | §5 "Inference and interfaces" 3: a genuinely ambiguous constraint is reported at its source | `incomplete` (`Cannot tell which effect's …`) | that report becomes an `ambiguous` error in place; `load` fails there (`checker/incomplete-ambiguous-operation`) |
| `installation-failure` (1) | §6.1.8, §6.2, §6.5: a setup or `initial` failure goes to the function that installs the implementation | `incomplete` (`… propagates to the function that installs it`) | that report is dropped; nothing else changes (`checker/incomplete-failing-setup`) |
| `generic-completion` (3) | §8.3.3: completion is decided at the generic definition with rigid parameters | `incomplete` (`… has a generic type here`) | that report is dropped; nothing else changes (`failures/intrinsic-errors` and its two splits) |
| `static-ownership` (3) | §6.3: an instance reference is valid only inside its installation; §7: a continuation is one-shot | tracks neither; fails at run time | a split whose runs all fail at run time: `load` fails at one place and `check` adds one `capture` or `affine` error there (`effects/handlers/resume-twice`, `effects/handlers/escaped-reference`); the core case keeps its load-time-typing load (rejected at the earliest error, ownership or type) and its `check` adds those errors where its splits are rejected (`effects/handlers`) |

`ambiguity`, `installation-failure` and `generic-completion` decide what the
reference leaves `incomplete`. They may only
change the reference's incomplete reports of their own kind, recognized by the
reference's message (the only place the reference names what it could not
establish), in place; every other report stays, and the status follows the
reports left. A case may have two overrides when they replace different parts:
`failures/intrinsic-errors` and its `err-of-string` split pair a
`load-time-typing` load with a `generic-completion` check.

Every override cites spec sections (`§…`) and gives a reason for the reviewer.

## Split fixtures

A program that mixes well-typed and ill-typed functions is rejected as a whole
under the spec, which would hide every run of its well-typed part. Five cases do
(`calls/direct-calls`, `calls/pipes`, `effects/handlers`,
`failures/intrinsic-errors`, `machines/instances`). Each is split, line for line
(lines are only blanked, so locations do not move), into `cases/<case>/typed`
(the ill-typed functions blanked) and one fixture per ill-typed function.
`effects/handlers` also splits out the two functions the spec rejects for
ownership (a second `resume`, an instance reference escaping its `with`). The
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

Spec mode, 96 cases (83 core + 13 splits), checker only (`tests/spec.rs`):
items normative 169 pass / 0 fail / 91 pending (nothing runs), legacy 8 / 0 / 2.
With the `telos` façade (`telos-conformance --spec`): items normative 260 / 0 / 0,
legacy 10 / 0 / 0; runs normative 71 / 0 / 0, legacy 2 / 0 / 0.
Runs moved to splits: 39 normative, 7 legacy; superseded by a static rejection:
2 normative, 20 legacy.

Reference mode for comparison (façade): items normative 135 / 96 / 0, legacy
9 / 26 / 0; runs normative 34 / 39 / 0, legacy 1 / 21 / 0.

No normative failure is left, and nothing is pending: `--spec --strict`
passes. `tests/spec.rs` pins the (empty) list of discrepancies, so a new one
shows up there.
