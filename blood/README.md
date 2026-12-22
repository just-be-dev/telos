# Telos in Blood: an experimental port

A trial of moving Telos from Rust to [Blood](https://github.com/anomalyco/blood). The Rust crates remain the
implementation; nothing in them changed. Ported from Telos `58c2e1f` with the Blood compiler 0.0.19 (std and docs read at `ffbc467`).

| Folder | Replaces | State |
|---|---|---|
| `core/`, `ir/` | telos-core without its one-shot token table, telos-ir without `constructor_path` | done |
| `syntax/` | telos-syntax | done |
| `runtime/`, `cli/run.blood` | telos-runtime's tree walker, scheduler and tasks; the part of telos-embed the protocol reaches | done, without the fast VM and `fallible.rs` |
| `modules/`, `cli/load.blood` | telos-modules, the module host and `check` of telos-cli | done (`NOTES-modules.md`) |
| `check/` | telos-check | about 58% by lines; reports `unported: ...` for the rest |
| `contract/`, `cli/inspect.blood` | telos-contract, `telos inspect` | done |
| `cli/compile.blood`, `cli/source.blood` | `telos compile`; running a source | what `check/` supports |
| `cli/wasm.blood` | a small WebAssembly module over the above | trial |

Not started: telos-journal, telos-contract, the bindgen crates, telos-lsp, most of telos-cli and
telos-embed, the JS ABI of telos-wasm. The checker does not yet produce the elaborated program, so a program still has to be
compiled by the Rust `telos compile` before the Blood runtime can run it.
Not started: telos-modules (imports), telos-journal, the bindgen crates, telos-lsp, most of telos-cli and
telos-embed, the JS ABI of telos-wasm. `telos-run` also takes a source and checks and
compiles it itself, as far as the checker is ported.

## Try it

    blood check && blood test
    blood build telos.dump.main -o out/dump          # parser        python3 -I tools/parity_syntax.py --mutants 5000
    blood build telos.artifact.main -o out/artifact  # artifacts     python3 -I tools/parity_artifact.py --mutations 3000
    blood build telos.link.main -o out/link          # modules       python3 -I tools/parity_link.py --mutations 3000
    blood build telos.check.main -o out/check        # checker       python3 tools/parity_check.py
    blood build telos.compile.main -o out/compile    # compiler      python3 tools/parity_compile.py
    blood build telos.run.main -o out/telos-run      # runtime       python3 -I tools/conformance.py --bin out/telos-run
    BLOOD_WASM_LD=<script> blood build telos.run.root --target wasm32-unknown-unknown --emit cdylib -o out/telos.wasm
                                                     # Wasm          python3 -I tools/conformance.py --bin tools/run-wasm.mjs

The scripts compare with release builds of the Rust side: `cargo build --release -p telos-cli`, `cargo build --release -p telos-syntax
--example dump`, and the small projects in `tools/reference/` (`cargo build --release` in each). WebAssembly needs Clang 19 or newer,
and a linker script that adds `-z stack-size=4194304`: with the default 1 MiB, source nested about 200 levels deep overflows the stack.

## Results on the merged tree (4-core Linux x86-64, 22 December 2026)

- `blood test`: 66 of 66.
- Parser: 12,891 sources, no output difference from Rust. An earlier run over 402,885 also had none.
- Artifacts: 232 of 232 programs round-trip byte for byte; 3,000 of 3,000 damaged ones get Rust's verdict.
- Runtime: 438 of 438 normative conformance runs and 20 of 20 signatures, natively and in WebAssembly; no event differs from Rust.
  214 programs from Rust's own tests under random host answers: 225 runs, no difference (3 of them hit the 10-second limit on both sides).
- Checker: of 340 conformance and example files, 233 identical, 107 unported, 0 wrong. Of 1,594 programs taken from the Rust tests and
  the docs, 1,220 identical, 374 unported, 0 wrong.
- Compiler: of 2,045 programs, 529 artifacts identical byte for byte, 957 refused with the same diagnostics, 559 unported, 0 wrong.

Speed, median of 5 runs in milliseconds:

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

WebAssembly, stripped (gzip): runtime 1.08 MB (398 KB) in Blood, 1.19 MB (399 KB) in Rust, which also holds the fast VM and the full JS ABI.
With the parser and checker: 2.28 MB (834 KB) and 3.10 MB (975 KB), where Blood's checker is the unfinished one.

What Blood itself got in the way of, with examples: `NOTES-syntax.md`, `NOTES-artifact.md`, `NOTES-runtime.md`, `NOTES-modules.md`, `NOTES-checker.md`, `check/PLAN.md`.
