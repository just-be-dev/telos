# Rust workspace

The Rust implementation of Telos lives here, one crate per directory. The TypeScript
reference in `src/` stays the behavioral baseline until the Rust crates reach parity;
both build from this repository and neither depends on the other. The crate plan and
the seams between crates are in [`docs/rust-design.md`](../docs/rust-design.md).

| Crate                     | What it holds                                                                     | Targets        |
| ------------------------- | --------------------------------------------------------------------------------- | -------------- |
| [`telos-core`](telos-core) | Source text, byte spans, UTF-8/UTF-16 positions, diagnostics, one-shot tokens | native, wasm32 |
| [`telos-syntax`](telos-syntax) | Lexer, spanned AST and parser at parity with `src/parser.ts`, checked against a shared corpus | native, wasm32 |
| [`telos-check`](telos-check) | Name resolution, inference with error rows, §8.3.2 completions and the load gate; see its `COVERAGE.md` | native, wasm32 |
| [`telos-cli`](telos-cli) | The `telos` binary: `telos check` (the format and exit statuses of `src/check/cli.ts`) and `telos run` for pure entries; see its `README.md` | native only |
| [`telos-journal`](telos-journal) | Durable host on the `telos` façade: append-only journals, `run/task/seq` operation IDs, strict replay, recovery and reconciliation (§10.1–10.5, audit P5); see its `README.md` | native, wasm32 (`FileStore` native only) |
| [`telos-conformance`](../conformance) | Runs the portable corpus (`conformance/cases`) against the Rust crates; lives in `conformance/`, a workspace member | native (lib also builds for wasm32) |

## Toolchain

`rust-toolchain.toml` pins Rust 1.90.0 with `rustfmt`, `clippy` and the
`wasm32-unknown-unknown` target. mise sets `RUSTUP_TOOLCHAIN`, which overrides that
file, so `scripts/check-rust.sh` exports the pinned channel itself and installs the
missing components and target with `rustup` the first time (this needs the network once).

## Commands

```sh
mise run check:rust          # everything CI should run; same as scripts/check-rust.sh
cargo test --workspace       # tests only
cargo build -p telos-core --target wasm32-unknown-unknown
```

`check:rust` runs, in order and with `--locked` so that `Cargo.lock` never changes
silently: `cargo fmt --check`, `cargo clippy --all-targets -D warnings`, `cargo test`,
`cargo doc` with warnings denied, and a `wasm32-unknown-unknown` build of every library
crate except those listed in `native_only` in the script. `mise run check` (the
TypeScript checks) is unchanged and does not need Rust; it does run
`test/rust-positions.test.ts` and `test/rust-syntax.test.ts`, which read fixtures from
this directory. After changing `src/parser.ts` or a Telos program, regenerate the syntax
corpus with `node scripts/syntax-corpus.ts`.

## Conventions

- **Layout.** A crate is `crates/<name>/` with `name = "telos-<name>"`. The workspace
  uses `members = ["crates/*"]`, so adding a crate does not touch the root `Cargo.toml`.
  Inherit `version`, `edition`, `rust-version`, `license` and `publish` from the
  workspace and set `[lints] workspace = true`.
- **Dependencies.** None so far. Add one only when writing it ourselves would be
  larger or riskier, say why in the commit, and keep portable crates free of anything
  that needs threads, the file system, a JS engine or WASI.
- **Portability.** Every crate except the native CLI must build for
  `wasm32-unknown-unknown`. A native-only crate goes into `native_only` in
  `scripts/check-rust.sh`.
- **No `unsafe`.** The workspace forbids it. A crate that needs it (a C ABI, the
  Wasm exports) must opt out in its own manifest and justify each block.
- **Positions.** Store byte `Span`s only. Derive lines and columns with
  `Source::position`: `utf16_column` is the column users and JS see (it equals the
  TypeScript lexer's `col`), `utf8_column` is for native tools, `utf16_offset` is for
  CodeMirror. Only `\n` ends a line; `\r` and tab are one column each.
- **Diagnostics.** Emit `telos_core::Diagnostic` with a `Phase`, a `Severity` and a
  kebab-case `Code` constant declared by the emitting crate. Reuse the TypeScript
  checker's codes (`src/check/diagnostics.ts`) for the same conditions. Codes are stable
  once released; messages are not. `Diagnostic::render` prints
  `file:line:col: severity[code]: message` exactly as `formatDiagnostic` does.
- **Stack safety.** Telos recursion must not become Rust recursion in the interpreter,
  and nesting depth in the parser must be bounded with a diagnostic, so deep programs
  fail with a `Diagnostic` instead of overflowing the native or Wasm stack.
- **Tests.** Unit tests next to the code, cross-crate and fixture tests in `tests/`.
  Behavior shared with the TypeScript reference is pinned by fixtures that a vitest
  file checks against `src/` and a Rust test checks against the crate, as
  `tests/fixtures/js-positions.txt` does for positions.
