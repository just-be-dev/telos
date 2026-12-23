# The conformance command: where Blood differs from Rust

`telos.conformance.main` (`cli/conformance`, `conformance/{options,extension_report}`), against conformance/src/{cli,main}.rs. Standard
output, standard error and exit status are the same, byte for byte, but for what follows (`tools/parity_conformance_command.py`).

## Differences by design

- **No reference mode.** It judged the core corpus by the TypeScript prototype's recorded expectations, which
  40 of its cases fail because the spec decides otherwise.
  - Without `--spec` or `--extensions`, Rust runs reference mode; here spec mode runs, as with `--spec`.
  - `--both` is refused with exit status 2: "--both is not supported: only spec mode exists here (--spec, the default)".
  - `--cases DIR` with neither `--spec` nor `--spec-dir` judges the cases of `DIR` as they are written, with Rust's output for the same
    command. The overrides name shipped cases, so spec mode would refuse every other corpus.
- The usage text leaves out `--both` and names `--artifacts`, which Rust's forgets; "--spec and --both apply to the core corpus only" is
  "--spec applies to the core corpus only".
- An argument that is not UTF-8 gets replacement characters. Rust panics with exit status 101.
- The words for a file refused for its shape, and where the shipped corpora are looked for: `conformance.md`. Overrides that Rust lets
  pass by mistake are refused, with exit status 2: `conformance-index.md`.

## Not there yet

- **Sized integers** are missing in `check/` and `runtime/` (`conformance-run.md`). 22 cases fail, all under the feature
  `sized-integers`, and `interpolation/not-displayable` has another verdict under `--informative`.
- **The host side**: the 33 scenarios of the 12 pending programs are pending (`HostChecks.None`). A layer that runs them replaces it in
  `main` of `cli/conformance.blood`.

Because of these two, `--extensions` exits with 1 when the sized integers are selected, and `--extensions --strict` also when a pending
program is. The script does not leave them out: it works out from Rust's report what the verdicts, tallies, program states and exit status
have to be, and compares that. When both parts arrive it demands Rust's output without a change to it. In `cli/conformance_tests.blood`,
the test "the extension corpus runs by feature" leaves the feature out by name.

## Rust tests without a counterpart

- `pending_durability_programs_run_as_host_checks` (tests/cli.rs) runs the programs on the journal. Its counterpart uses a made-up host and
  shows how the states decide the report and the exit status; whether the scenarios pass belongs to the layer that runs them.
- `every_extension_case_passes_against_its_oracle` and `every_planned_case_is_consistent` (tests/{extensions,planned}.rs) check cases
  against an oracle that answers from the case itself. There is none here (`conformance-run.md`), and there are no planned cases.

## Checks

    blood build telos.conformance.main -o out/telos-conformance
    cargo build --release -p telos-conformance
    python3 -I tools/parity_conformance_command.py [--mutants N] [--seed S] [spec | extensions | arguments | corpora | planted ...]
