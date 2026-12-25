# Telos in Blood

Telos, written in [Blood](https://github.com/anomalyco/blood) 0.0.20: the command, the language server, the conformance runner, the
journal and the WebAssembly module are all built from here.

It started as a port of a Rust implementation, which is gone. Its last state is at `3b878ff` (`crates/`), with the scripts that
compared the two (`blood/tools/parity_*.py` and `blood/tools/reference/`; the ones that ran its command are at `d20b3f1`). The notes and
many comments here name its files, because they say what the code follows. `differences/` lists where Blood answers otherwise on purpose.

| Folder | Replaces | State |
|---|---|---|
| `core/`, `ir/` | telos-core without its one-shot token table, telos-ir without `constructor_path` | done |
| `syntax/` | telos-syntax | done |
| `runtime/` | telos-runtime's tree walker, fast VM, scheduler and tasks; the part of telos-embed the protocol reaches | done, as one register engine and without `fallible.rs` ([NOTES-runtime.md](NOTES-runtime.md)) |
| `cli/main.blood` | telos-cli, which is removed: the `telos` command (`blood build telos.main -o out/telos`), its commands below and in `cli/` | done (`differences/cli.md`) |
| `bind/`, `cli/bind.blood` | telos-bindgen and telos-bindgen-typescript, which are removed: `telos bind` | done (`differences/bind.md`) |
| `cli/exec.blood`, `literal.blood`, `grants.blood` | `telos run`: literals, grants, requests answered on standard input | done |
| `modules/`, `cli/load.blood`, `cli/check.blood` | telos-modules, the module host of telos-cli, `telos check` | done (`NOTES-modules.md`) |
| `check/` | telos-check | done |
| `undo/` | nothing: the table that takes back what a failed guess of the checker changed | done |
| `contract/`, `cli/inspect.blood` | telos-contract, `telos inspect` | done |
| `cli/compile.blood` | `telos compile` | done |
| `cli/run.blood`, `cli/source.blood` | `telos-run`, the runner the conformance tools drive | done |
| `fmt/`, `cli/fmt.blood` | tools/formatter.telos, `telos fmt` | done, with fixes (`differences/fmt.md`) |
| `matches/` | the Python and Z3 in `formal/`, which are removed: a search for bugs in `match`, part of `blood test` | done ([matches/README.md](matches/README.md)) |
| `tasks/` | nothing: a search for bugs in `Task.scope`, part of `blood test` | done ([tasks/README.md](tasks/README.md)) |
| `lifetimes/` | nothing: a search for things that outlive their scope, part of `blood test` | done ([lifetimes/README.md](lifetimes/README.md)) |
| `lsp/`, `cli/lsp.blood` | telos-lsp, which is removed: the language server (`blood build telos.lsp.main -o out/telos-lsp`) | done ([lsp/README.md](lsp/README.md), `differences/lsp.md`) |
| `journal/`, `cli/recover.blood`, `cli/release.blood` | telos-journal and its examples, which are removed | done ([journal/README.md](journal/README.md)) |
| `conformance/`, `cli/conformance.blood` | the conformance runner, `telos-conformance` | done ([conformance/README.md](conformance/README.md)) |
| `programs/`, `cli/programs_tests.blood` | nothing: programs with features built here first, such as derived codecs for `Result` (`differences/results.md`) and the implementation for any effect (`differences/any-effect.md`) | |
| `jit/`, `cli/native.blood`, `cli/jitcheck.blood` | nothing: machine code for x86-64 and arm64, made while a program runs | done ([jit/README.md](jit/README.md)) |
| `embed/` | telos-embed and the `telos` facade: load a program and run it from a host | done |
| `wasm/`, `tools/build-wasm.sh` | telos-wasm: the module that `src/wasm/*.ts` runs, whole, without the compiler, or only the compiler (to JavaScript) | done |

These were built here first:

| Command | What it does | Checked by |
|---|---|---|
| `telos check --watch FILE...`, `telos run --watch FILE` | checks a file, or runs it, again when it or a module it imports is saved (`watch/`, `cli/watch.blood`, `cli/exec_watch.blood`) | `tools/test_watch.py` |
| `telos compile --standalone FILE` | writes a program as one executable file (`cli/bundle.blood`, `cli/standalone.blood`; `differences/compile.md`) | `tools/check_standalone.py` |
| `telos compile --js FILE` | writes a program as a JavaScript module (`js/`, `../docs/compiled-js.md`) | `js/js_tests.blood`, `tools/check_js.py`, `tools/check_size.py` |
| `telos inspect --host NAME=EFFECT,... FILE` | says which hosts can run each entry (`cli/hosts.blood`; `differences/inspect.md`) | `cli/hosts_tests.blood` |
| the cache of verified programs | `check`, `run`, `compile` and `test` answer from it while nothing they read has changed (`cli/cache.blood`; `../docs/cli.md`) | `cli/cache_tests.blood`, `tools/test_cache.py` |
| `telos test [PATH...]` | runs a project's test files, with expected errors and snapshots (`testing/`, `cli/test.blood`; `../lib/std/README.md`) | `testing/` tests |
| `telos workflow` | runs programs that last longer than a process, on the journal (`cli/workflow.blood`; `../docs/cli.md`) | `cli/workflow_tests.blood` |
| errors on a terminal | every command shows the source with the places of an error, as the Rust library miette does; elsewhere the lines are the same as ever (`draw/`, `cli/screen.blood`, `repl/relocated.blood`; `../docs/cli.md`) | `draw/draw_tests.blood`, `cli/screen_tests.blood`, `cli/command_tests.blood`, `tools/test_repl.py` |
| `telos debug FILE` | goes through a run, forward and back (`debug/`, `cli/debug.blood`, `runtime/debug.blood`; `../docs/debugging.md`) | `cli/debug_tests.blood` |
| `telos debug --replay RECORDING [FILE]` | the same for a run that another host recorded (`debug/recording.blood`; `../docs/devtools.md`) | `cli/replay_tests.blood`, `../test/devtools.test.ts` |
| `telos debug --dap` | the same for an editor, over the Debug Adapter Protocol (`dap/`, `cli/adapter.blood`) | `cli/adapter_tests.blood` |
| `telos repl` | evaluates expressions and keeps definitions, in the terminal (`repl/`, `cli/repl.blood`) | `tools/test_repl.py` |

What the tests prove about all this, and what they only search, is in [PROVEN.md](PROVEN.md).

## Try it

    blood check && blood test
    blood build telos.dump.main -o out/dump          # the parser's trees, for the Tree-sitter grammar's check
    blood build telos.main -o out/telos              # repl, watch   python3 -I tools/test_repl.py; python3 -I tools/test_watch.py
    blood build telos.standalone.main -o out/telos-standalone
                                                     # one file      python3 -I tools/check_standalone.py
                                                     # with telos    python3 -I tools/test_cache.py [--files '../**/*.telos']
    blood build telos.golden.main --dev -o out/golden # everything   python3 -I tools/golden.py      (golden/COVERAGE.md)
                                                     # as JavaScript  python3 -I tools/check_js.py; node tools/bench-js.mjs
    blood build telos.journal_session.main -o out/journal-session
                                                     # its journal   python3 -I tools/check_js_journal.py
    blood build telos.run.main -o out/telos-run      # runtime       python3 -I tools/conformance.py --bin out/telos-run
                                                     # from source   python3 -I tools/conformance.py --source --bin out/telos-run
    blood build telos.recover.main -o out/telos-recover
    blood build telos.release.main -o out/telos-release  # journal
    blood build telos.conformance.main -o out/telos-conformance
                                                     # conformance   out/telos-conformance --strict [--extensions]
    blood build telos.session.main -o out/telos-session  # the messages of the module, natively
                                                     # python3 -I tools/fuzz_session.py --bin out/telos-session --against OTHER
    tools/build-wasm.sh full runtime compiler        # the modules     ... --memory 0 --bin "tools/run-wasm.mjs out/telos.wasm"

`OTHER` is another build of the same program, such as one from before a change.
`mise run build:wasm` runs `tools/build-wasm.sh` with the right Clang and wasm-ld. The JavaScript suites run on the module with
`TELOS_WASM=$PWD/blood/out/telos.wasm` set, `TELOS_RUNTIME_WASM` for the one without the compiler, and
`TELOS_COMPILER_WASM` for the one that is only the compiler.

## Results

Main at `4767e32`, built with Blood 0.0.20, on 23 December 2026. Times are from a shared cloud machine: 4 cores of a 2.1 GHz Xeon,
Linux x86-64.

- `blood test`: 744 of 744.
- `tools/golden.py`: 8,956 of 8,956 programs as recorded.
- `telos-conformance`: all 73 normative runs of the core and all 470 of the extensions, and 33 of 33 host checks.
- The `telos` command is 5.3 MB and starts in 1.3 ms.

The whole command from start to exit, median of 21 runs. `compile` does all that `check` does, then writes the artifact:

| Program | `telos check` ms | `telos compile` ms |
|---|---|---|
| `bench/vm/dispatch.telos` | 2.4 | 3.0 |
| `examples/atm.telos` | 3.1 | 3.6 |
| `lib/std/int.telos` | 3.1 | 3.6 |
| `lib/std/iterate.telos` | 5.7 | 6.7 |
| `examples/checkers/checkers.telos` | 10.2 | 12.2 |
| `lib/std/property.telos` | 27 | 31 |
| `lib/std/cli.telos` | 62 | 66 |
| `test/std/property.telos` | 41 | 53 |

How fast programs run is in one place, [NOTES-runtime.md](NOTES-runtime.md#how-fast-it-runs), next to what Rust took:
0.07 to 0.77 of its time. `mise run bench:vm` measures it.

The WebAssembly modules that `tools/build-wasm.sh` makes, with LLVM 20 (`mise run wasm:size` measures them):

| Module | Raw | gzip -9 | brotli -11 |
|---|---|---|---|
| everything | 2,887 KB | 1,137 KB | 782 KB |
| runtime only | 978 KB | 387 KB | 291 KB |

## Compared with Rust, before it was removed

These found only what `differences/` lists. The scripts are at `d20b3f1`, and nothing here can be measured again on main.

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

Earlier, 22 December 2026, at `58c2e1f`:

- Parser: 12,891 sources, no output difference from Rust. An earlier run over 402,885 also had none.
- Artifacts: 232 of 232 programs round-trip byte for byte; 3,000 of 3,000 damaged ones get Rust's verdict.
- Runtime: 438 of 438 normative conformance runs from Rust-made artifacts, natively and in WebAssembly. 214 programs from Rust's own tests
  under random host answers: 225 runs, no difference (3 of them hit the 10-second limit on both sides).

Checker speed on 22 December 2026, median milliseconds of one check inside a running process (`tools/bench_check.py`):

| Program | Rust | Blood | Blood / Rust |
|---|---|---|---|
| `bench/vm/dispatch.telos` | 0.62 | 0.50 | 0.82 |
| `examples/atm.telos` | 1.13 | 0.90 | 0.79 |
| `lib/std/int.telos` | 1.00 | 0.93 | 0.93 |
| `examples/recovery.telos` | 0.96 | 0.83 | 0.87 |
| `lib/std/iterate.telos` | 5.56 | 4.50 | 0.81 |

The whole command, process start and imports included: `test/std/property.telos` 399 ms in Rust and 222 ms in Blood, `lib/std/cli.telos` 239 and 150,
`examples/checkers/checkers.telos` 14.1 and 12.7. Blood compiled for x86-64-v3, the Rust build for the
x86-64 baseline. Reading and writing artifacts took about as long in both (`NOTES-artifact.md`).

What Blood itself got in the way of, with examples: `NOTES-syntax.md`, `NOTES-artifact.md`, `NOTES-runtime.md`, `NOTES-modules.md`, `NOTES-checker.md`, `check/PLAN.md`.
