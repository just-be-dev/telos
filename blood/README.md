# Telos in Blood: an experimental port

A trial of moving Telos from Rust to [Blood](https://github.com/anomalyco/blood). The Rust crates remain the
implementation; nothing in them changed. Ported from Telos `58c2e1f` with the Blood compiler 0.0.19 (std and docs read at `ffbc467`);
the checker and its comparisons are up to date with `e16bebd`.

| Folder | Replaces | State |
|---|---|---|
| `core/`, `ir/` | telos-core without its one-shot token table, telos-ir without `constructor_path` | done |
| `syntax/` | telos-syntax | done |
| `runtime/`, `cli/run.blood` | telos-runtime's tree walker, scheduler and tasks; the part of telos-embed the protocol reaches | done, without the fast VM and `fallible.rs` |
| `modules/`, `cli/load.blood` | telos-modules, the module host and `check` of telos-cli | done (`NOTES-modules.md`) |
| `check/` | telos-check | done |
| `contract/`, `cli/inspect.blood` | telos-contract, `telos inspect` | done |
| `cli/compile.blood`, `cli/source.blood` | `telos compile`; running a source | done |
| `fmt/`, `cli/fmt.blood` | tools/formatter.telos, `telos fmt` (`blood build telos.fmt.main -o out/fmt`, `tools/parity_fmt.py`) | done, with fixes (`differences/fmt.md`) |
| `cli/wasm.blood` | a small WebAssembly module over the above | trial |

A program goes from source to running without Rust: `out/telos-run FILE.telos` loads its modules, checks, compiles and runs it.

Not started: telos-journal, the bindgen crates, telos-lsp, the rest of telos-cli (`fmt`, `bind`, `run` with its options) and of
telos-embed, the JS ABI of telos-wasm, and the runtime's fast VM.

## Try it

    blood check && blood test
    blood build telos.dump.main -o out/dump          # parser        python3 -I tools/parity_syntax.py --mutants 5000
    blood build telos.artifact.main -o out/artifact  # artifacts     python3 -I tools/parity_artifact.py --mutations 3000
    blood build telos.link.main -o out/link          # modules       python3 -I tools/parity_link.py --mutations 3000
    blood build telos.check.main -o out/check        # checker       python3 tools/parity_check.py
    blood build telos.compile.main -o out/compile    # compiler      python3 tools/parity_compile.py
    blood build telos.run.main -o out/telos-run      # runtime       python3 -I tools/conformance.py --bin out/telos-run
                                                     # from source   python3 -I tools/conformance.py --source --bin out/telos-run
    BLOOD_WASM_LD=<script> blood build telos.run.root --target wasm32-unknown-unknown --emit cdylib -o out/telos.wasm
                                                     # Wasm          python3 -I tools/conformance.py --bin tools/run-wasm.mjs

The scripts compare with release builds of the Rust side: `cargo build --release -p telos-cli`, `cargo build --release -p telos-syntax
--example dump`, and the small projects in `tools/reference/` (`cargo build --release` in each). WebAssembly needs Clang 19 or newer,
and a linker script that adds `-z stack-size=4194304`: with the default 1 MiB, source nested about 200 levels deep overflows the stack.

## Results (4-core Linux x86-64)

Checker, module linker and compiler, 23 December 2026, against the Rust at `e16bebd`:

- `telos check --types` prints the same bytes and exits with the same status on every program compared: 341 conformance and example
  files, all 537 `.telos` files of the repository, 1,594 programs taken from the Rust tests and the docs, and the 598 of `check/corners`,
  written for the messages and branches no other program reaches. Nothing is unported.
- `telos compile`: of 2,074 programs, 790 artifacts are identical byte for byte and 1,284 are refused with the same diagnostics.
  Signatures and interfaces, and the host contracts of `telos inspect`, are identical on all of them.
- From source, with no Rust and no artifact file: 464 of 464 normative conformance runs and 20 of 20 signatures; no event differs from Rust.
- Mutated and generated programs: more than 150,000 since the parts were merged, many of them past the parser, without a
  difference that is still open.
- A handful of messages no program can reach, and both checkers overflow the stack or run out of memory on the same few shapes
  (`NOTES-checker.md`).
- `blood test`: 96 of 96.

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
