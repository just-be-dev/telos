# Telos in Blood: an experimental port

A trial of moving Telos from Rust to [Blood](https://github.com/anomalyco/blood). The Rust crates remain the
implementation; nothing in them changed. Ported from Telos `58c2e1f` with the Blood compiler 0.0.19 (std and docs read at `ffbc467`);
it is level with `d0c11c9`, whose Rust is that of `1d77ff5`: fixed-width integers and artifact format 4 included.

| Folder | Replaces | State |
|---|---|---|
| `core/`, `ir/` | telos-core without its one-shot token table, telos-ir without `constructor_path` | done |
| `syntax/` | telos-syntax | done |
| `runtime/` | telos-runtime's tree walker, scheduler and tasks; the part of telos-embed the protocol reaches | done, without the fast VM and `fallible.rs` |
| `cli/main.blood` | telos-cli: the `telos` command (`blood build telos.main -o out/telos`), its commands below and in `cli/` | done (`differences/cli.md`; `tools/parity_cli.py`) |
| `cli/exec.blood`, `literal.blood`, `grants.blood` | `telos run`: literals, grants, requests answered on standard input | done |
| `modules/`, `cli/load.blood`, `cli/check.blood` | telos-modules, the module host of telos-cli, `telos check` | done (`NOTES-modules.md`) |
| `check/` | telos-check | done |
| `contract/`, `cli/inspect.blood` | telos-contract, `telos inspect` | done |
| `cli/compile.blood` | `telos compile` | done |
| `cli/run.blood`, `cli/source.blood` | `telos-run`, the runner the conformance tools drive | done |
| `fmt/`, `cli/fmt.blood` | tools/formatter.telos, `telos fmt` (`tools/parity_fmt.py`) | done, with fixes (`differences/fmt.md`) |
| `lsp/`, `cli/lsp.blood` | telos-lsp, which is removed: the language server (`blood build telos.lsp.main -o out/telos-lsp`) | done ([lsp/README.md](lsp/README.md), `differences/lsp.md`) |
| `journal/`, `cli/recover.blood`, `cli/release.blood` | telos-journal and its examples | done ([journal/README.md](journal/README.md)) |
| `conformance/`, `cli/conformance.blood` | the conformance runner, `telos-conformance` | done but for reference mode ([conformance/README.md](conformance/README.md)) |
| `programs/`, `cli/programs_tests.blood` | nothing: programs with features built here first, such as derived codecs for `Result` (`differences/results.md`) | |
| `embed/` | telos-embed and the `telos` facade: load a program and run it from a host | done |
| `wasm/`, `tools/build-wasm.sh` | telos-wasm: the module that `src/wasm/*.ts` runs, whole or without the compiler | done |

Rust's command has none of these:

| Command | What it does | Checked by |
|---|---|---|
| `telos check --watch FILE...` | checks a file again when it, or a module it imports, is saved (`watch/`, `cli/watch.blood`) | `tools/test_watch.py` |
| `telos compile --standalone FILE` | writes a program as one executable file (`cli/bundle.blood`, `cli/standalone.blood`; `differences/compile.md`) | `tools/check_standalone.py` |
| `telos inspect --host NAME=EFFECT,... FILE` | says which hosts can run each entry (`cli/hosts.blood`; `differences/inspect.md`) | `cli/hosts_tests.blood` |
| `telos test [PATH...]` | runs a project's test files, with expected errors and snapshots (`testing/`, `cli/test.blood`; `../std/README.md`) | `testing/` tests |
| `telos repl` | evaluates expressions and keeps definitions, in the terminal (`repl/`, `cli/repl.blood`) | `tools/test_repl.py` |

A program goes from source to running without Rust: `out/telos run FILE.telos` loads its modules, checks, compiles and runs it.

What the table does not list is not ported yet.

## Try it

    blood check && blood test
    blood build telos.dump.main -o out/dump          # parser        python3 -I tools/parity_syntax.py --mutants 5000
    blood build telos.artifact.main -o out/artifact  # artifacts     python3 -I tools/parity_artifact.py --mutations 3000
    blood build telos.link.main -o out/link          # modules       python3 -I tools/parity_link.py --mutations 3000
    blood build telos.main -o out/telos              # the command   python3 -I tools/parity_cli.py
                                                     # checker       python3 tools/parity_check.py
                                                     # compiler      python3 tools/parity_compile.py
                                                     # repl, watch   python3 -I tools/test_repl.py; python3 -I tools/test_watch.py
    blood build telos.standalone.main -o out/telos-standalone
                                                     # one file      python3 -I tools/check_standalone.py
    blood build telos.golden.main --dev -o out/golden # everything   python3 -I tools/golden.py      (needs no Rust; golden/COVERAGE.md)
    blood build telos.run.main -o out/telos-run      # runtime       python3 -I tools/conformance.py --bin out/telos-run
                                                     # from source   python3 -I tools/conformance.py --source --bin out/telos-run
                                                     # integers      python3 tools/fuzz_integers.py --limits
    blood build telos.recover.main -o out/telos-recover
    blood build telos.release.main -o out/telos-release  # journal   python3 -I tools/parity_journal_examples.py
    blood build telos.conformance.main -o out/telos-conformance
                                                     # conformance   out/telos-conformance --strict [--extensions]
                                                     #               python3 -I tools/parity_conformance_command.py
    blood build telos.session.main -o out/telos-session  # the messages of the module, natively
                                                     # python3 -I tools/fuzz_session.py --bin out/telos-session --against REF
    tools/build-wasm.sh full runtime                 # the module      ... --memory 0 --bin "tools/run-wasm.mjs out/telos.wasm"

The scripts compare with release builds of the Rust side: `cargo build --release -p telos-cli`, `cargo build --release -p telos-syntax
--example dump`, `cargo build --release -p telos-journal --examples`, and the small projects in `tools/reference/` (`cargo build --release` in each).
WebAssembly needs Clang and wasm-ld 19 or newer. The JavaScript suites run on the module with
`TELOS_WASM=$PWD/blood/out/telos.wasm` set, and `TELOS_RUNTIME_WASM` for the one without the compiler.

## Results (4-core Linux x86-64)

Checker, module linker and compiler, 23 December 2026, against the Rust at `1d77ff5`:

- `telos check --types` prints the same bytes and exits with the same status on every program compared: 363 conformance and example
  files, all 1,135 `.telos` files of the repository, among them the 598 of `check/corners`, written for the messages and branches no other
  program reaches, and 1,601 programs taken from the Rust tests and the docs. Nothing is unported.
- `telos compile`: of 2,736 programs, 897 artifacts are identical byte for byte and 1,839 are refused with the same diagnostics.
  Every signature and interface (`parity_compile.py --interfaces`) and the host contracts of `telos inspect` are identical too.
- From source, with no Rust and no artifact file: 543 of 543 normative conformance runs and 20 of 20 signatures; no event differs from Rust,
  also from Rust-made artifacts and with a collection after every step.
- Fixed-width integers (`tools/fuzz_integers.py`): 391,764 calls of every operation at its limits, without a difference; 52,000
  generated programs, 30,000 of them accepted and run, which differ only by the corrected list literals of `differences/integers.md`;
  and 13,336 existing programs rewritten to use the new types, without a difference.
- Where the port corrects Rust on purpose: `differences/`.
- Mutated and generated programs: more than 150,000 since the parts were merged, many of them past the parser, without a
  difference that is still open.
- A handful of messages no program can reach, and both checkers overflow the stack or run out of memory on the same few shapes
  (`NOTES-checker.md`).
- The `telos` command (`tools/parity_cli.py`): 5,727 runs over every entry of the repository's 498 programs under generated arguments, 1,417
  of them from artifacts and 482 with answers on standard input, 561 command lines, files and streams, 379 runs of the Rust tests'
  scenarios and of cleanup, 8,003 literals and 4,168 artifacts, most of them damaged: no difference but those of `differences/cli.md`.
  It starts in 1.0 ms (Rust 1.5) and is 5.1 MB (Rust 8.1 stripped).
- `blood test`: 686 of 686.

Earlier, 22 December 2026, at `58c2e1f`:

- Parser: 12,891 sources, no output difference from Rust. An earlier run over 402,885 also had none.
- Artifacts: 232 of 232 programs round-trip byte for byte; 3,000 of 3,000 damaged ones get Rust's verdict.
- Runtime: 438 of 438 normative conformance runs from Rust-made artifacts, natively and in WebAssembly. 214 programs from Rust's own tests
  under random host answers: 225 runs, no difference (3 of them hit the 10-second limit on both sides).

Checker speed, median milliseconds of one check inside a running process (`tools/bench_check.py`):

| Program | Rust | Blood | Blood / Rust |
|---|---|---|---|
| `bench/vm/dispatch.telos` | 0.62 | 0.50 | 0.82 |
| `examples/atm.telos` | 1.13 | 0.90 | 0.79 |
| `std/int.telos` | 1.00 | 0.93 | 0.93 |
| `examples/recovery.telos` | 0.96 | 0.83 | 0.87 |
| `std/iterate.telos` | 5.56 | 4.50 | 0.81 |

The whole command, process start and imports included: `test/std/property.telos` 399 ms in Rust and 222 ms in Blood, `std/cli.telos` 239 and 150,
`examples/checkers/checkers.telos` 14.1 and 12.7. Encoding the artifact afterwards is slower in Blood (1.1 to 2 times). Blood compiles for x86-64-v3,
the Rust build for the x86-64 baseline.

Runtime speed, median of 5 runs in milliseconds:

| Program | Rust tree walker | Rust default (fast VM) | Blood |
|---|---|---|---|
| fib | 194 | 17 | 27 |
| 5M tail calls | 4,866 | 171 | 629 |
| effect requests | 1,721 | 441 | 336 |
| list building | 424 | 108 | 67 |
| list passed to a helper between writes | 222 | 1.2 | 15 |
| arithmetic loop | 941 | 56 | 88 |
| closures | 217 | 36 | 29 |

The Blood runtime lays values out differently (words in one slab with a copying collector), so this compares two designs as well as two languages.

WebAssembly before the checker was finished, stripped (gzip): runtime 1.08 MB (398 KB) in Blood, 1.19 MB (399 KB) in Rust, which also holds the fast VM and the full JS ABI.
With the parser and checker: 2.28 MB (834 KB) and 3.10 MB (975 KB) in Rust. Not measured again.

What Blood itself got in the way of, with examples: `NOTES-syntax.md`, `NOTES-artifact.md`, `NOTES-runtime.md`, `NOTES-modules.md`, `NOTES-checker.md`, `check/PLAN.md`.
