# Rust workspace

Each directory contains one Rust crate. Together they are the Telos implementation:
natively, and in JavaScript through the `telos-wasm` module and the adapter in
`src/wasm/`. See [`docs/rust-design.md`](../docs/rust-design.md) for how the crates fit
together.

Regression tests use frozen fixtures for the syntax corpus
(`telos-syntax/tests/fixtures/corpus.txt`), the evaluation corpus
(`telos-runtime/tests/fixtures/eval.txt`), the token positions
(`telos-core/tests/fixtures/js-positions.txt`) and the conformance corpus's `legacy`
expectations. Nothing regenerates them.

| Crate                     | What it holds                                                                     | Targets        |
| ------------------------- | --------------------------------------------------------------------------------- | -------------- |
| [`telos-core`](telos-core) | Source text, byte spans, UTF-8/UTF-16 positions, diagnostics, one-shot tokens | native, wasm32 |
| [`telos-ir`](telos-ir) | The executable checked IR: the spanned AST, the checker's completion and row decisions, and `CheckedProgram`, the runtime's input | native, wasm32 |
| [`telos-syntax`](telos-syntax) | Lexer and parser (the AST is `telos-ir`'s, re-exported), checked against the frozen syntax corpus | native, wasm32 |
| [`telos-check`](telos-check) | Name resolution, inference with error rows, §8.3.2 completions, the load gate and compiling to a `CheckedProgram`; see its `COVERAGE.md` | native, wasm32 |
| [`telos-modules`](telos-modules) | Static module graphs (§11.5): resolving and loading imports through a host, the bundled `std/` library, and linking the modules into one program for the checker | native, wasm32 |
| [`telos-runtime`](telos-runtime) | Explicit-frame interpreter, handlers, continuations and scheduler over a `CheckedProgram`; depends on neither parser nor checker | native, wasm32 |
| [`telos-embed`](telos-embed) | Runtime-only host API: load a checked artifact (`docs/artifacts.md`) or `CheckedProgram` and run its entries (signatures, `call`, `start`, executions, host values, capabilities); depends on neither parser nor checker | native, wasm32 |
| [`telos`](telos) | Host API for loading programs from source (parser and checker gate) and compiling them to artifacts; runs them through `telos-embed` | native, wasm32 |
| [`telos-contract`](telos-contract) | Versioned host contracts: entries, effects and types of a checked program as JSON (`docs/host-contract.md`) | native, wasm32 |
| [`telos-bindgen`](telos-bindgen) | The generator interface behind `telos bind`: the host contract as typed data, the `Generator` trait and registry, naming policy, manifest and safe writes, the `outline` target (`docs/telos-bind.md`) | native |
| [`telos-bindgen-rust`](telos-bindgen-rust) | The `rust` target of `telos bind`: a typed module per program (entry methods, effect traits, types, codecs, dispatch) over `telos-host`; its tests compile and run the recorded output | native |
| [`telos-host`](telos-host) | Runtime support for generated Rust bindings: codecs, `load` with the contract check, `call`/`run` with request dispatch, cancellation and cleanup | native |
| [`telos-bindgen-typescript`](telos-bindgen-typescript) | The `typescript` and `effect-ts` targets of `telos bind`: one `index.ts` per program on telos-js (`telos-js/bind`, `telos-js/bind/effect`) with codecs and the contract check | native |
| [`telos-wasm`](telos-wasm) | WebAssembly module and host protocol | wasm32 |
| [`telos-lsp`](telos-lsp) | Stdio language server with diagnostics, hover and go-to-definition | native only |
| [`telos-cli`](telos-cli) | The `telos` binary: `telos check`, `telos run`, `telos compile`, `telos inspect` and `telos bind` for pure entries and host requests; see its `README.md` | native only |
| [`telos-journal`](telos-journal) | Durable host on the `telos` façade: append-only journals, `run/task/seq` operation IDs, strict replay, recovery and reconciliation (§10.1–10.5, P5); see its `README.md` | native, wasm32 (`FileStore` native only) |
| [`telos-conformance`](../conformance) | Runs the portable corpus (`conformance/cases`) against the Rust crates; lives in `conformance/`, a workspace member | native (lib also builds for wasm32) |

## Toolchain

mise installs the pinned Rust (1.90.0, from `mise.toml`, with `rustfmt`, `clippy` and the
`wasm32-unknown-unknown` target) the first time a task needs it. `rust-toolchain.toml`
pins the same release for editors; keep the two in step.

## Commands

```sh
mise run check:rust                      # everything CI should run for the crates
mise run test:rust                       # tests and doctests
mise run test:rust -p telos-journal      # one crate; other cargo test arguments work too
mise run docs:rust --open                # API docs
```

`check:rust` runs, in order and with `--locked` so that `Cargo.lock` never changes
silently: rustfmt, clippy with warnings denied, the tests, rustdoc with warnings
denied, and a `wasm32-unknown-unknown` build of every library crate except those
listed in `native_only` in `scripts/check-rust.sh`. `mise run test:js` and
`mise run check` build the Wasm module from these crates as well.

## Conventions

- **Layout.** A crate is `crates/<name>/` with `name = "telos-<name>"`. The workspace
  uses `members = ["crates/*"]`, so adding a crate does not touch the root `Cargo.toml`.
  Inherit `version`, `edition`, `rust-version`, `license` and `publish` from the
  workspace and set `[lints] workspace = true`.
- **Dependencies.** Prefer a dependency when writing the code ourselves would be
  larger or riskier. Keep portable crates free of anything
  that needs threads, the file system, a JS engine or WASI.
- **Portability.** Every library crate must build for
  `wasm32-unknown-unknown`. A native-only crate goes into `native_only` in
  `scripts/check-rust.sh`.
- **No `unsafe`.** The workspace forbids it. A crate that needs it (a C ABI, the
  Wasm exports) must opt out in its own manifest and justify each block.
- **Positions.** Store byte `Span`s only. Derive lines and columns with
  `Source::position`: `utf16_column` is the column users and JS see (it equals the
  `col` of a JS `Loc`), `utf8_column` is for native tools, `utf16_offset` is for
  CodeMirror. Only `\n` ends a line; `\r` and tab are one column each.
- **Diagnostics.** Emit `telos_core::Diagnostic` with a `Phase`, a `Severity` and a
  kebab-case `Code` constant declared by the emitting crate. Reuse an existing code
  for the same condition. Codes are stable
  once released; messages are not. `Diagnostic::render` prints
  `file:line:col: severity[code]: message` exactly as `formatDiagnostic` does.
- **Stack safety.** Telos recursion must not become Rust recursion in the interpreter,
  and nesting depth in the parser must be bounded with a diagnostic, so deep programs
  fail with a `Diagnostic` instead of overflowing the native or Wasm stack.
- **Tests.** Unit tests next to the code, cross-crate and fixture tests in `tests/`.
  Behavior the JS adapter relies on is pinned by fixtures that a Rust test records and
  a vitest file replays against the Wasm module, as
  `telos-wasm/tests/fixtures/protocol.jsonl` does for the protocol.
