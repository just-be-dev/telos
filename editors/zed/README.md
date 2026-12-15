# Telos for Zed (local dev extension)

Syntax highlighting, bracket matching, auto-indentation, comment toggling
(`cmd-/`), outline and text objects for `.telos` files, backed by the
Tree-sitter grammar in [`../../tree-sitter-telos`](../../tree-sitter-telos).
The grammar follows the canonical Telos spec (`Notes/Projects/Telos/spec.md`):
direct calls, `requires` rows, delayed work with `fn() { ... }`, partial
application holes, the four pipes `|>` `<|` `->` `<-`, scoped
`with ... as ...`, postfix `!` `?` `!?`, `match`, `error` declarations and
`machine` declarations (external or inline effect, `state`, `initial`, paired
`state, Operation` clause patterns; there is no `become`). It covers what the TypeScript prototype parsed (its parse trees are kept in the
Rust parser's frozen corpus); newer syntax is still being added.

Nothing here is published; it is installed as a Zed *dev extension* from this
checkout.

## Install

Requirements: `git`. Zed's docs ask for Rust via rustup before developing
extensions; this extension has no Rust code, so Zed only needs to compile the
grammar, for which it downloads its own wasi-sdk (or uses `WASI_SDK_PATH`).

1. Commit any grammar changes (Zed builds the grammar from a git commit).
2. Generate the manifest for this checkout:

   ```sh
   editors/zed/setup.sh
   ```

   It writes `editors/zed/extension.toml` (ignored by git) with
   `repository = "file://<this checkout>"`, `path = "tree-sitter-telos"` and
   `rev` = the last commit that changed the grammar. Zed requires an absolute
   `file://` URL and a commit, which is why the manifest is generated rather
   than committed.
3. In Zed: command palette → `zed: install dev extension` → select the
   `editors/zed` directory.
4. Open `examples/approval.telos` (or `tree-sitter-telos/test/fixtures/machines.telos`). The language picker in the status bar
   should say "Telos".

After changing the grammar: regenerate (`npm run generate` in
`tree-sitter-telos`), commit, rerun `editors/zed/setup.sh`, then use
"Rebuild" on the Telos entry in Zed's extensions page. Query-only changes
(`languages/telos/*.scm`, `config.toml`) need only the rebuild, no commit.

If something fails, `zed: open log` shows the extension build output.

Zed writes its grammar checkout and `grammars/telos.wasm` into this directory;
both are ignored by git.

## Verify without Zed

```sh
cd tree-sitter-telos
npm ci                  # tree-sitter-cli + web-tree-sitter, local to this folder
npm run generate        # src/parser.c from grammar.js (committed)
npm test                # corpus trees + highlight assertions (tree-sitter test)
npm run wasm            # build/tree-sitter-telos.wasm (downloads wasi-sdk into ~/.cache/tree-sitter once)
npm run fixtures        # grammar vs. Rust parser, query compilation, captures (needs cargo)
cd .. && editors/zed/verify-build.sh
```

`npm run fixtures` (scripts/check-fixtures.mjs):

- parses every `tree-sitter-telos/test/fixtures/*.telos` without ERROR/MISSING
  nodes. Fixtures whose first line is `// grammar-only` (`machines.telos`,
  `direct.telos`) are exempt from the parity check;
- parser parity: for the other fixtures and the programs of the Rust parser's
  frozen corpus (`crates/telos-syntax/tests/fixtures/corpus.txt`, which the
  TypeScript prototype accepted), every program the Rust parser accepts
  (through `cargo run -p telos-syntax --example dump`) needs a clean
  Tree-sitter parse, the same declarations, the same impl init/clauses and the
  same statement count in every source block;
- grammar gaps: the current examples and conformance programs are parsed too,
  and those the Rust parser accepts but Tree-sitter does not are counted (and
  listed with `VERBOSE=1`) without failing the check;
- compiles every query in `languages/telos/`;
- checks the highlight assertions in `tree-sitter-telos/test/highlight/`
  with Zed's rule for overlapping captures (the later pattern wins), and
  the outline, bracket and indent captures on the fixtures.

`editors/zed/verify-build.sh` repeats Zed's own build steps: it runs
`setup.sh`, checks the grammar out with the same git commands Zed uses
(`fetch --depth 1 origin <rev>` from the `file://` URL), compiles it with
wasi-sdk clang and Zed's flags, checks the module's imports, and runs the
fixture checks on a module built from that checkout.

## What is highlighted

| Construct | Capture |
| --- | --- |
| `effect`, `error`, `impl`, `machine`, `state`, `initial`, `for`, `fn`, `let`, `mut`, `requires`, `with`, `as` | `@keyword` |
| `if`, `else`, `match` | `@keyword.control` |
| pipes `\|>` `<\|` `->` `<-`, postfix `!` `?` `!?`, `??`, `..` | `@operator` |
| `_` hole in an argument slot | `@variable.special` |
| `as name` alias | `@variable.definition` |
| state constructors (`state_case`, patterns) | `@constructor` |
| machine and error names | `@function.definition` / `@type.definition` |
| effect name in `effect Counter =` | `@type.definition` |
| operation in `\| Next -> Int`, in a clause `Next =>`, impl and fn names | `@function.definition` |
| `Counter.Next` | `@type` + `@function` |
| continuation in `Next with resume =>`, and `resume` | `@variable.special` / `@function.special` |
| parameters | `@variable.parameter` |
| `Int`, `String`, `Bool`, `Unit`, `Option`, `Result`, `Never`, `List`, `_` in types | `@type.builtin` |
| other type names | `@type` |
| integers, strings, escapes, `true`/`false`, `()` | `@number`, `@string`, `@string.escape`, `@boolean`, `@constant.builtin` |
| `// comments` | `@comment` |

## Limits

- Checking is not the grammar's job: machine coverage and reachability,
  transition shapes, `with resume` in a machine, mixed inline and external
  effects beyond what the syntax rules out, and `become` (which is simply not
  syntax and parses as an ordinary call) are left to the compiler.
- Not covered yet: `catch`, `return`/`loop`, string interpolation, records and
  type declarations, row/record spreads other than `| ..Interface` and
  `requires ..R`.
- Legacy forms are no longer syntax: `run x` reads as an identifier `run`
  followed by an expression, and a block after a call is a separate block
  statement, never a trailing argument. The prototype rejects them too.
- Newlines: `(` and `-` at the start of a line begin a new statement
  (external scanner), as in the prototype. `.`, a binary operator, a pipe or
  `with` at the start of a line continues the previous expression.
- `with` takes a primary operand (identifier, selection, call, parenthesized
  expression); the prototype also parses, then rejects, a lambda there, so the
  grammar accepts one.
- No language server: no diagnostics, go-to-definition or completion.
