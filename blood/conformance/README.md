# The conformance runner in Blood

Runs the corpora of `../../conformance` against the parser, linker, checker, compiler and runtime of this package.
The case format and the authoring rules are in `../../conformance/README.md`.

    blood build telos.conformance.main -o out/telos-conformance
    out/telos-conformance --strict --quiet               # the core corpus in spec mode
    out/telos-conformance --extensions --strict --quiet  # the extension corpus

The corpora are found from the working directory upwards (`conformance/cases` and the folders beside it).

| Option | Meaning |
|---|---|
| `ID-PREFIX ...` | only cases whose id starts so; with `--extensions` also pending programs, and `<program>#<scenario>` for host scenarios |
| `--spec` | spec mode, the default: the reviewed overrides applied, the split fixtures added, a ledger at the end |
| `--spec-dir DIR` | another `conformance/spec` |
| `--cases DIR` | another corpus. Without `--spec` or `--spec-dir` its cases are judged as they are written, since the overrides are about the shipped cases. With `--extensions`, another extension root |
| `--extensions` | the extension corpus, its pending programs and their host scenarios |
| `--feature ID`, `--positive`, `--negative` | part of the extension corpus (each implies `--extensions`) |
| `--list-features` | the features with their counts, and nothing run |
| `--json` | the extension report as JSON |
| `--strict` | fail also when a normative item or a selected pending program is pending, or nothing was selected |
| `--informative` | compare messages, displays and types too |
| `--artifacts` | run every program from its compiled artifact |
| `--quiet` | only failures, divergences and counts |

Exit status: 0 when the run passes, 1 when it does not, 2 for bad arguments or a malformed corpus.

## Files

| File | |
|---|---|
| `format`, `corpus`, `loc` | the case format, reading a corpus, locations |
| `load`, `runtime`, `runner`, `compare` | loading and running a case, judging each expectation |
| `spec`, `extensions`, `host` | the overrides, the extension index, the host scenarios |
| `options`, `report`, `extension_report`, `../cli/conformance` | the command |

`blood test conformance telos.conformance` runs the tests.

The host side of the pending programs is a layer of the service `HostChecks` (`host.blood`). The command provides
`JournalHost` (`durable*.blood`, `files.blood`), which runs their scenarios on the journal.

A scenario that traps ends the whole run, since a trap can't be caught: it has to fail with `Observed.fail_with`.
`embed` and `journal` don't say how often a run collected. The evidence counts on the machine below `embed`, so nothing
here would notice if `DurableProgram.collect_always` did nothing.
