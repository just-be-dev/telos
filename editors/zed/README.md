# Telos for Zed (local dev extension)

Syntax highlighting, bracket matching, auto-indentation, comment toggling
(`cmd-/`), outline and text objects for `.telos` files, backed by the
Tree-sitter grammar in [`../../tree-sitter-telos`](../../tree-sitter-telos).
The grammar follows the subset the prototype interpreter parses (`src/lexer.ts`,
`src/parser.ts`), not the whole draft spec.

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
4. Open `examples/approval.telos`. The language picker in the status bar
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
npm run fixtures        # grammar vs. JS parser, query compilation, captures
cd .. && editors/zed/verify-build.sh
```

`npm run fixtures` (scripts/check-fixtures.mjs):

- records every Telos program the interpreter test suite parses (it runs
  `node --test` with a hook around `src/parser.ts`) and adds
  `examples/*.telos` and `tree-sitter-telos/test/fixtures/*.telos`;
- for every program the JS parser accepts, requires a Tree-sitter parse
  without ERROR/MISSING nodes, the same declarations, the same impl
  init/clauses, and the same statement count in every block;
- compiles every query in `languages/telos/`;
- checks the highlight assertions in `tree-sitter-telos/test/highlight/`
  with Zed's rule for overlapping captures (the later pattern wins), and
  the outline, bracket and indent captures on `examples/approval.telos`.

`editors/zed/verify-build.sh` repeats Zed's own build steps: it runs
`setup.sh`, checks the grammar out with the same git commands Zed uses
(`fetch --depth 1 origin <rev>` from the `file://` URL), compiles it with
wasi-sdk clang and Zed's flags, checks the module's imports, and runs the
fixture checks on a module built from that checkout.

## What is highlighted

| Construct | Capture |
| --- | --- |
| `effect`, `impl`, `for`, `fn`, `let`, `mut`, `with` | `@keyword` |
| `run`, `if`, `else` | `@keyword.control` |
| effect name in `effect Counter =` | `@type.definition` |
| operation in `\| Next -> Int`, in a clause `Next =>`, impl and fn names | `@function.definition` |
| `Counter.Next` | `@type` + `@function` |
| continuation in `Next with resume =>`, and `resume` | `@variable.special` / `@function.special` |
| parameters, closure parameters (`{ first =>`) | `@variable.parameter` |
| `Int`, `String`, `Bool`, `Unit`, `Option`, `Effect`, `Result`, `Never`, `_` in types | `@type.builtin` |
| other type names | `@type` |
| integers, strings, escapes, `true`/`false`, `()` | `@number`, `@string`, `@string.escape`, `@boolean`, `@constant.builtin` |
| `// comments` | `@comment` |

## Limits

- Grammar coverage is the prototype's subset. Spec syntax the prototype
  rejects (type declarations, generics on fn/effect, `|>`, `!`/`?` suffixes,
  `requires`, row spreads, `return`/`loop`) produces ERROR nodes and partial
  highlighting.
- The grammar is slightly more permissive than the prototype: it accepts `/`
  and `%`, and `run a + b` (as
  `(run a) + b`); it reports none of the prototype's semantic errors.
- Newlines: like the prototype, `(` and `-` at the start of a line begin a new
  statement (external scanner). A trailing-closure `{` on the line after a
  call is still read as a trailing closure, and `.` or a binary operator at
  the start of a line continues the previous expression; the prototype
  rejects or splits those.
- `if f(x) { a } { b }` is ambiguous without newline information; Tree-sitter
  picks one reading.
- No language server: no diagnostics, go-to-definition or completion.
