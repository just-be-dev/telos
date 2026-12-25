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
mise run setup    # optional: install everything up front (toolchains and packages)
mise run check    # before you push
```

CI runs more than `check`: the same suites with machine code and on arm64, the standalone command, damaged journals, the site
build (`.github/workflows/blood.yml` and `wasm.yml`) and both grammars (`checks.yml`). It has no editor, so
`editor:lsp:check`, `editor:neovim:check` and `editor:github:check` only run on your computer.

Arguments after a task name go to the underlying command, so
`mise run conformance:cases --strict` and `mise run test:blood check` work
as written.

## Everyday

| Task                                 | What it does                                                                                               |
| ------------------------------------ | ---------------------------------------------------------------------------------------------------------- |
| `build`                              | The native CLI (`blood/out/telos`) and the static site (`dist/`)                                           |
| `test`                               | The Blood tests, then the JavaScript/Wasm suites                                                           |
| `check`                              | `check:js`, `check:blood`, `wasm:check`, `conformance`, `std:test` and `format:telos:check`, in that order |
| `dev` (alias of `repl`)              | Serve the site and REPL on http://127.0.0.1:4173/ (`PORT=...` to change)                                   |
| `format`, `format:check`             | oxfmt and `format:telos`                                                                                   |
| `format:telos`, `format:telos:check` | `telos fmt` over every Telos example (below)                                                               |
| `lint`                               | oxlint                                                                                                     |
| `typecheck`                          | The TypeScript sources                                                                                     |

## The `telos` CLI

```sh
mise run telos:run examples/approval.telos
mise run telos:check --types examples/atm.telos
mise run telos:fmt --check tools/formatter.telos
echo 'fn main() -> Int { 6 * 7 }' | mise run telos:run -
mise run telos help        # any subcommand
mise run build:telos       # blood/out/telos
```

Paths are relative to the directory you run mise from; standard input and the exit
status pass through. The [CLI guide](cli.md) has the full
interface. `mise run telos-check FILE...` runs the JavaScript `telos-check` command.

### Formatting the examples

`mise run format:telos` formats every Telos example with `telos fmt`, and
`format:telos:check` fails when one is not formatted or does not parse (`-- --list`
lists them all). Examples are the `.telos` files, the ` ```telos ` fences in Markdown
and the programs the site and REPL embed (`site/source.ts`, `site/tour/lessons.ts`,
`site/tour/choices.ts`, `functions.ts`, `mutability.ts`, `patterns.ts`, `generics.ts` and
`testing.ts` (checked, but not rewritten: they hold marks and inputs), `repl/examples.ts`), and the Telos test suites in `test/lang/` and `test/std/`. Test
fixtures are left alone: `conformance/`, the rest of `test/`,
`tree-sitter-telos/test/` and the recorded programs in `blood/`
([scripts/telos-examples.ts](../scripts/telos-examples.ts) has the list).

A fence may hold statements as well as declarations, as the REPL accepts. Telos that
the formatter cannot parse yet (elided `{ ... }` bodies, bare signatures, proposed
syntax) is fenced as ` ```telos nofmt (reason) `; text that is not Telos goes in
` ```text `.

## Examples

| Task                              | What it does                                                          |
| --------------------------------- | --------------------------------------------------------------------- |
| `examples`                        | Check every example with the CLI, then run the JavaScript examples    |
| `example`, `example:effect`       | `examples/approval.telos` through the plain JS and the Effect API     |
| `example:recovery`, `example:atm` | `examples/recovery.telos` and `examples/atm.telos` through the JS API |
| `example:journal DIR`             | The journal recovery worker ([journal](../blood/journal/README.md))   |
| `example:release DIR`             | Concurrent scan, approval and recovery with a durable deadline        |
| `checkers`                        | Two-player checkers in the terminal                                   |
| `example:tui`                     | A list of downloads on the whole terminal                             |

## Tests and checks

| Task                    | What it does                                                                          |
| ----------------------- | ------------------------------------------------------------------------------------- |
| `test:blood`            | `blood test`; pass what it takes, e.g. `check` or `-k guard`                          |
| `test:js`, `test:watch` | Vitest and the `node --test` suites (they build `target/wasm/telos.wasm` first)       |
| `check:js`              | Typecheck, lint, JS tests, formatting, `check:spec`, `conformance:format`, REPL build |
| `check:blood`           | Types and ownership, the tests, and the recorded outputs of every program             |
| `check:spec`            | `spec/` navigation, links, code fences and section order                              |

## Conformance

| Task                     | What it does                                                                  |
| ------------------------ | ----------------------------------------------------------------------------- |
| `conformance`            | The core corpus and the extension corpus, both `--strict` (must exit 0)       |
| `conformance:cases`      | The core corpus; `--strict`, `--quiet`, `--informative`, id prefixes...       |
| `conformance:extensions` | The extension corpus; `--feature ID`, `--list-features`, `--negative`...      |
| `conformance:format`     | Decode the case files without running them; `--schema` regenerates the schema |
| `conformance:index`      | The extension corpus's structure and `index.json`; `--readme`                 |

The runner is written in Blood and runs the cases on the implementation in `blood/`;
see the [conformance guide](../conformance/README.md).

## WebAssembly

The modules are built from `blood/`, with the Clang and wasm-ld of the wasi-sdk that mise
installs.

| Task                  | What it does                                                                                                                                |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `build:wasm`          | `target/wasm/telos.wasm`, with its size and SHA-256                                                                                         |
| `wasm:check`          | The modules in `artifacts/` match their manifests and the Blood sources; `--rebuild` compares a fresh build                                 |
| `wasm:artifact`       | Build the ignored `artifacts/telos.wasm` and `artifacts/telos-compiler.wasm` and their manifests locally                                    |
| `wasm:bless`          | Re-record the answers in `test/fixtures/wasm` after an intended change                                                                      |
| `build:wasm:runtime`  | `target/wasm/telos-runtime.wasm`, the runtime-only module for artifacts ([artifacts](artifacts.md))                                         |
| `build:wasm:compiler` | `target/wasm/telos-compiler.wasm`, which checks and compiles to JavaScript, for the site ([compiled programs](compiled-js.md#in-a-browser)) |
| `wasm:bench`          | Load and call cost of the same programs in both modules (source and artifact)                                                               |
| `wasm:size`           | Raw, gzip and brotli sizes of the modules; fails over 500 KiB compressed for the runtime-only one                                           |

## Site and REPL

| Task                 | What it does                                                            |
| -------------------- | ----------------------------------------------------------------------- |
| `repl`, `repl:build` | Serve, or only bundle, the REPL into `dist/repl`                        |
| `build:site`         | The static site in `dist/`, including a local Wasm build                |
| `site:preview`       | The deployed Worker locally (`alchemy dev`, local state)                |
| `site:plan`          | What a deploy would change (`alchemy plan`; needs a Cloudflare profile) |

Deploys happen on [projects.just-be.dev](https://projects.just-be.dev), which runs
`bun install` and `bun run build` and has no Blood; see the
[REPL guide](../repl/README.md#deployment).

## Editor support

| Task                    | What it does                                                                            |
| ----------------------- | --------------------------------------------------------------------------------------- |
| `editor:lsp`            | Build the language server with Blood (`blood/out/telos-lsp`)                            |
| `editor:lsp:check`      | The server's tests and a smoke test with Neovim                                         |
| `editor:neovim:check`   | A debugging session in a headless Neovim                                                |
| `grammar:generate`      | Regenerate `tree-sitter-telos/src/parser.c` (committed)                                 |
| `grammar:wasm`          | Build the grammar as Wasm                                                               |
| `grammar:check`         | Generate, corpus and highlight tests, Wasm build, fixture checks against Telos's parser |
| `editor:zed`            | Write `editors/zed/extension.toml` for this checkout                                    |
| `editor:vscode`         | Package the VS Code extension as `editors/vscode/telos.vsix`                            |
| `editor:verify`         | Build the grammar the way Zed does, without Zed                                         |
| `editor:github`         | Build the Telos for GitHub browser extension into `editors/github/dist`                 |
| `editor:github:check`   | Engine tests and the built extension in Chromium on captured GitHub pages               |
| `editor:github:package` | The checks, then the tested build zipped to `editors/github/telos-for-github.zip`       |

The browser checks, and `ui:e2e` of the [UI prototype](../lib/ui/README.md), run in the Chromium
that Playwright downloads. On a Linux without a desktop it also needs system libraries: run
`mise exec -- npx playwright-core install-deps chromium` in `editors/github/`.

See the [language server guide](../blood/lsp/README.md), the [Zed guide](../editors/zed/README.md), the
[VS Code guide](../editors/vscode/README.md) and the [GitHub extension guide](../editors/github/README.md).
