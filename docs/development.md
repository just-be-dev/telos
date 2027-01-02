# Development

Every workflow runs through a [mise](https://mise.jdx.dev) task. mise installs the
tools pinned in [`mise.toml`](../mise.toml) the first time a task needs them, and the
tasks install the JavaScript packages they use. You don't need Blood, Bun
or npm commands of your own. `mise tasks` lists every task with a description.

The one thing to install yourself is the system's C compiler, with Clang 16 or newer. It
comes with the system's own headers and libraries, which mise can't pin:

```sh
sudo apt install build-essential clang   # Debian and Ubuntu
xcode-select --install                   # a Mac with Apple silicon
```

Then:

```sh
mise run setup    # optional: install the toolchains and most packages up front
mise run check    # before you push
```

CI runs more than `check`: the same suites with machine code and on arm64, the standalone command, damaged journals, the site
build (`.github/workflows/blood.yml` and `wasm.yml`) and both grammars (`checks.yml`). It has no editor, so
`editor:lsp:check`, `editor:neovim:check` and `editor:github:check` only run on your computer.

Arguments after a task name go to the underlying command, so
`mise run conformance:cases --strict` and `mise run test:blood check` work
as written.

## Tasks

- **Everyday**: `build`, `test`, `check`, `dev` (the site and REPL), `format`, `lint`, `typecheck`.
- **The `telos` command**: `telos`, `telos:run`, `telos:check`, `telos:fmt` and the other `telos:*`.
  See the [CLI guide](cli.md). `telos-check` is the JavaScript command.
- **Examples**: `examples` checks them all and runs those that need no terminal. `example:*` and `checkers` run one.
- **Tests**: `test:blood`, `test:js`, `std:test`, `check:js`, `check:blood`, `check:js-types`, `check:spec`, `test:seeded`.
- **Conformance**: `conformance` and `conformance:*`. See the [conformance guide](../conformance/README.md).
- **WebAssembly and benchmarks**: `build:wasm*`, `wasm:*`, `bench:*`.
- **Site, REPL and UI**: `repl:build`, `build:site`, `site:*`, `ui:*`.
- **Editors**: `editor:*`, `grammar:*`, `syntax:*`.

## Formatting the examples

`mise run format:telos` formats every Telos example with `telos fmt`, and
`format:telos:check` fails when one is not formatted or does not parse (`-- --list`
lists them all). Examples are the `.telos` files, the ` ```telos ` fences in Markdown
and the programs the site and REPL embed (`site/source.ts`, `site/tour/lessons.ts`,
`site/tour/ui.ts`, `site/tour/choices.ts`, `functions.ts`, `mutability.ts`, `patterns.ts`, `generics.ts`,
`recovery.ts` and `testing.ts` (checked, but not rewritten: they hold marks and inputs), `repl/examples.ts`), and the Telos test suites in `test/lang/` and `test/std/`. Test
fixtures are left alone: `conformance/`, the rest of `test/`,
`tree-sitter-telos/test/` and the recorded programs in `blood/`
([scripts/telos-examples.ts](../scripts/telos-examples.ts) has the list).

A fence may hold statements as well as declarations, as the REPL accepts. Telos that
the formatter cannot parse yet (elided `{ ... }` bodies, bare signatures, proposed
syntax) is fenced as ` ```telos nofmt (reason) `; text that is not Telos goes in
` ```text `.

## WebAssembly

The modules are built from `blood/`, with the Clang and wasm-ld of the wasi-sdk that mise
installs.

## Site and REPL

Deploys happen on [projects.just-be.dev](https://projects.just-be.dev), which runs
`bun install` and `bun run build` and has no Blood; see the
[REPL guide](../repl/README.md#deployment).

## Editor support

The browser checks, and `ui:e2e` of the [UI prototype](../lib/ui/README.md), run in the Chromium
that Playwright downloads. On a Linux without a desktop it also needs system libraries: run
`mise exec -- npx playwright-core install-deps chromium` in `editors/github/`.

See the [language server guide](../blood/lsp/README.md), the [Zed guide](../editors/zed/README.md), the
[VS Code guide](../editors/vscode/README.md) and the [GitHub extension guide](../editors/github/README.md).
