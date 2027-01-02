# Telos in Blood

Telos, written in [Blood](https://github.com/anomalyco/blood) 0.0.20: the command, the language server, the conformance runner, the
journal and the WebAssembly module are all built from here.

It started as a port of a Rust implementation, whose last state is at `3b878ff` (`crates/`). `differences/` says how Telos behaves where it
isn't obvious, and names the tests.

| Folder | What it is |
|---|---|
| `core/`, `ir/` | sources, places, diagnostics and suggestions; the tree that the parser makes, the core that the checker makes of it, and its artifact |
| `syntax/` | the lexer, the parser and the tree as text |
| `modules/`, `cli/load.blood`, `cli/check.blood` | the module graph, the linker and the standard library's sources; `telos check` ([NOTES-modules.md](NOTES-modules.md)) |
| `check/`, `undo/` | the checker, and the table that takes back what a failed guess of it changed ([differences/checker.md](differences/checker.md)) |
| `runtime/` | one register engine, the scheduler and tasks ([NOTES-runtime.md](NOTES-runtime.md)) |
| `jit/`, `cli/native.blood`, `cli/jitcheck.blood` | machine code for x86-64 and arm64, made while a program runs ([jit/README.md](jit/README.md)) |
| `embed/` | load a program and run it from a host |
| `cli/main.blood` | the `telos` command (`blood build telos.main -o out/telos`), its commands below and in `cli/` |
| `cli/exec.blood`, `literal.blood`, `grants.blood` | `telos run`: literals, grants, requests answered on standard input |
| `cli/compile.blood`, `js/` | `telos compile`, to an artifact or to JavaScript |
| `contract/`, `cli/inspect.blood`, `cli/needs.blood` | `telos inspect` |
| `doc/`, `cli/doc.blood` | `telos doc`. What is built in is described in `doc/builtins.blood`, and `check/header.blood` fills in what a signature leaves out |
| `bind/`, `cli/bind.blood` | `telos bind` |
| `bound/` | loading a script for a host in Blood and going on with each change of it (`../docs/embedding.md`), what the Blood bindings run on, and those of the fixtures (`../docs/telos-bind.md`) |
| `columns/` | Telos functions over whole columns, for a host in Blood with many things (`../docs/columns.md`) |
| `fmt/`, `cli/fmt.blood` | `telos fmt` ([differences/fmt.md](differences/fmt.md)) |
| `lsp/`, `cli/lsp.blood` | the language server (`blood build telos.lsp.main -o out/telos-lsp`; [lsp/README.md](lsp/README.md)) |
| `journal/`, `cli/recover.blood`, `cli/release.blood` | runs that outlive a process, and two examples ([journal/README.md](journal/README.md)) |
| `conformance/`, `cli/conformance.blood` | the conformance runner, `telos-conformance` ([conformance/README.md](conformance/README.md)) |
| `wasm/`, `tools/build-wasm.sh` | the module that `src/wasm/*.ts` runs, whole, without the compiler, or only the compiler (to JavaScript) |
| `golden/`, `cli/run.blood`, `cli/source.blood` | what Telos says about some 6,000 programs, recorded, and the run protocol for their calls ([tools/RUN-PROTOCOL.md](tools/RUN-PROTOCOL.md)) |
| `programs/`, `cli/programs_tests.blood` | programs with derived codecs for `Result` ([differences/results.md](differences/results.md)), one implementation for any effect ([differences/any-effect.md](differences/any-effect.md)) and more |
| `matches/`, `tasks/`, `lifetimes/`, `errors/`, `keys/`, `every/` | searches for bugs in `match`, in `Task.scope`, for things that outlive their scope, in error parameters and for the wrong instance of a generic effect and for functions that aren't for every type, all part of `blood test`. [PROVEN.md](PROVEN.md) lists them and the others |

Some commands and what checks them:

| Command | What it does | Checked by |
|---|---|---|
| `telos check --watch FILE...`, `telos run --watch FILE` | checks a file, or runs it, again when it or a module it imports is saved (`watch/`, `cli/watch.blood`, `cli/exec_watch.blood`) | `tools/test_watch.py` |
| `telos compile --standalone FILE` | writes a program as one executable file (`cli/bundle.blood`, `cli/standalone.blood`; `differences/compile.md`) | `tools/check_standalone.py` |
| `telos compile --js FILE` | writes a program as a JavaScript module with its TypeScript types (`js/`, `../docs/compiled-js.md`) | `js/js_tests.blood`, `tools/check_js.py`, `tools/check_js_types.py`, `tools/check_size.py` |
| `telos inspect FILE` | says what a host has to implement (`contract/needs.blood`, `cli/needs.blood`; `../docs/cli.md`) | `cli/needs_tests.blood` |
| `telos inspect --host NAME=EFFECT,... FILE` | says which hosts can run each entry (`cli/hosts.blood`; `differences/inspect.md`) | `cli/hosts_tests.blood` |
| the cache of verified programs | `check`, `run`, `compile` and `test` answer from it while nothing they read has changed (`cli/cache.blood`; `../docs/cli.md`) | `cli/cache_tests.blood`, `tools/test_cache.py` |
| `telos test [PATH...]` | runs a project's test files, with expected errors and snapshots (`testing/`, `cli/test.blood`; `../lib/std/README.md`) | `testing/` tests |
| `telos workflow` | runs programs that last longer than a process, on the journal (`cli/workflow.blood`; `../docs/cli.md`) | `cli/workflow_tests.blood` |
| errors on a terminal | every command shows the source with the places of an error, as the Rust library miette does; elsewhere the lines are the same as ever (`draw/`, `cli/screen.blood`, `repl/relocated.blood`; `../docs/cli.md`) | `draw/draw_tests.blood`, `cli/screen_tests.blood`, `cli/command_tests.blood`, `tools/test_repl.py` |
| `telos debug FILE` | goes through a run, forward and back (`debug/`, `cli/debug.blood`, `runtime/debug.blood`; `../docs/debugging.md`) | `cli/debug_tests.blood` |
| `telos debug --replay RECORDING [FILE]` | the same for a run that another host recorded (`debug/recording.blood`; `../docs/devtools.md`) | `cli/replay_tests.blood`, `../test/devtools.test.ts` |
| `telos debug --dap` | the same for an editor, over the Debug Adapter Protocol (`dap/`, `cli/adapter.blood`) | `cli/adapter_tests.blood` |
| `telos doc [FILE] [NAME...]` | prints what a module, a name or a file offers, with whole types and comments (`doc/`, `cli/doc.blood`; `../docs/cli.md`) | `cli/doc_tests.blood` |
| `telos repl` | evaluates expressions and keeps definitions, in the terminal (`repl/`, `cli/repl.blood`) | `tools/test_repl.py` |

What the tests prove about all this, and what they only search, is in [PROVEN.md](PROVEN.md).

## Try it

    blood check && blood test
    blood build telos.dump.main -o out/dump          # the parser's trees, for the Tree-sitter grammar's check
    blood build telos.main -o out/telos              # repl, watch   python3 -I tools/test_repl.py; python3 -I tools/test_watch.py
    blood build telos.standalone.main -o out/telos-standalone
                                                     # one file      python3 -I tools/check_standalone.py
                                                     # with telos    python3 -I tools/test_cache.py [--files '../**/*.telos']
    blood build telos.golden.main --dev -o out/golden # everything   python3 -I tools/golden.py
                                                     # as JavaScript  python3 -I tools/check_js.py; node tools/bench-js.mjs
    blood build telos.journal_session.main -o out/journal-session
                                                     # its journal   python3 -I tools/check_js_journal.py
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

How fast programs run is in [NOTES-runtime.md](NOTES-runtime.md#how-fast-it-runs). `mise run bench:vm` measures it.

The WebAssembly modules that `tools/build-wasm.sh` makes, with LLVM 20 (`mise run wasm:size` measures them):

| Module | Raw | gzip -9 | brotli -11 |
|---|---|---|---|
| everything | 2,887 KB | 1,137 KB | 782 KB |
| runtime only | 978 KB | 387 KB | 291 KB |

What Blood itself got in the way of, with examples: `NOTES-syntax.md`, `NOTES-artifact.md`, `NOTES-runtime.md`, `NOTES-modules.md`, `NOTES-checker.md`.
