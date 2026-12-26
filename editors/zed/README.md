# Telos for Zed (local dev extension)

Syntax highlighting, bracket matching, auto-indentation, comment toggling
(`cmd-/`), outline and text objects for `.telos` files, backed by the
Tree-sitter grammar in [`../../tree-sitter-telos`](../../tree-sitter-telos).
The grammar follows the canonical Telos spec (`Notes/Projects/Telos/spec.md`):
direct calls, `requires` rows, delayed work with `fn { ... }`, partial
application holes, the four pipes `|>` `<|` `->` `<-`, scoped
`given ... as ...`, postfix `!` `?` `!?`, list indexing `xs[i]` and indexed or
field assignment `grid[r][c] = v` (spec 5.3.1), inclusive Int ranges `1..3`
in expressions, `for n in 1..3 { ... }` loops and `-9..-1` range patterns,
`match`, `error` declarations and
`machine` declarations (external or inline effect, `state`, `initial`, paired
`state, Operation` clause patterns; there is no `become`).
The frozen parser corpus provides a baseline for syntax coverage.
Some newer syntax is still being added.

Nothing here is published; it is installed as a Zed *dev extension* from this
checkout.

## Install

Requirements: `git`. Zed's docs ask for Rust via rustup before developing
extensions; this extension has no Rust code, so Zed only needs to compile the
grammar, for which it downloads its own wasi-sdk (or uses `WASI_SDK_PATH`).

1. Commit any grammar changes (Zed builds the grammar from a git commit).
2. Generate the manifest for this checkout:

   ```sh
   mise run editor:zed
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

After changing the grammar: regenerate (`mise run grammar:generate`),
commit, rerun `mise run editor:zed`, then use
"Rebuild" on the Telos entry in Zed's extensions page. Query-only changes
(`languages/telos/*.scm`, `config.toml`) need only the rebuild, no commit.

If something fails, `zed: open log` shows the extension build output.

Zed writes its grammar checkout and `grammars/telos.wasm` into this directory;
both are ignored by git.

## Debug

Zed starts the debugger with an entry in its debug tasks, so this needs no code in the extension. Put `telos` on your
PATH, run `zed: open debug tasks`, and add this:

```json
[
  {
    "label": "Debug this Telos file",
    "adapter": "GDB",
    "request": "launch",
    "program": "$ZED_FILE",
    "gdb_path": "/bin/sh",
    "gdb_args": ["-c", "exec telos debug --dap", "-i=dap"]
  }
]
```

It says GDB because Zed takes only the adapters that it knows, and that one can start another command and passes on
the rest of the entry. GDB itself isn't used and doesn't have to be there. The entry can also hold what
[the debugging guide](../../docs/debugging.md#in-your-editor) lists, such as `entry` or `replay`.

Then click left of a line number for a breakpoint, press F4 and pick "Debug this Telos file". When the run asks for
something that its host would give, type the answer in the debugger's console. `back` there goes to the breakpoint
before this one. Zed can step back but has no button or key for it, so give it one in `zed: open keymap`:

```json
[{ "context": "Workspace && debugger_stopped", "bindings": { "shift-f7": "debugger::StepBack" } }]
```

## Verify without Zed

```sh
mise run grammar:generate   # src/parser.c from grammar.js (committed)
mise run grammar:wasm       # build/tree-sitter-telos.wasm
mise run grammar:check      # generate, corpus + highlight tests, Wasm build, then the fixture checks
mise run editor:verify      # Zed's own build steps, without Zed
```

The tasks install tree-sitter-cli and web-tree-sitter into `tree-sitter-telos/`.
The fixture checks (`tree-sitter-telos/scripts/check-fixtures.mjs`, the last step of
`grammar:check`):

- parses every `tree-sitter-telos/test/fixtures/*.telos` without ERROR/MISSING
  nodes. Fixtures whose first line is `// grammar-only` (`machines.telos`,
  `direct.telos`) are exempt from the parity check. `indexing.telos` is not:
  Telos accepts it, and its statement counts must match. Neither is
  `ranges.telos`: its statement counts must match too;
- parser parity: for the other fixtures and the programs of the
  frozen corpus (`tree-sitter-telos/test/programs.txt`),
  every program Telos accepts
  (through `blood/out/dump`, which the task builds) needs a clean
  Tree-sitter parse, the same declarations, the same impl init/clauses and the
  same statement count in every source block;
- grammar gaps: the current examples and conformance programs are parsed too,
  and those Telos accepts but Tree-sitter does not are counted (and
  listed with `VERBOSE=1`) without failing the check;
- compiles every query in `languages/telos/`;
- checks the highlight assertions in `tree-sitter-telos/test/highlight/`
  with Zed's rule for overlapping captures (the later pattern wins), and
  the outline, bracket and indent captures on the fixtures.

`mise run editor:verify` (`editors/zed/verify-build.sh`) repeats Zed's own build
steps: it runs `setup.sh`, checks the grammar out with the same git commands Zed uses
(`fetch --depth 1 origin <rev>` from the `file://` URL), compiles it with
wasi-sdk clang and Zed's flags, checks the module's imports, and runs the
fixture checks on a module built from that checkout.

## What is highlighted

| Construct | Capture |
| --- | --- |
| `effect`, `error`, `impl`, `machine`, `state`, `initial`, `for`, `fn`, `let`, `mut`, `requires`, `given`, `as`, `type`, `import`, `pub`, `opaque` | `@keyword` |
| `match`, a loop's `for` and `in` | `@keyword.control` |
| pipes `\|>` `<\|` `->` `<-`, postfix `!` `?` `!?`, `??`, `..` | `@operator` |
| `_` hole in an argument slot | `@variable.special` |
| `as name` alias, loop binder in `for n in` | `@variable.definition` |
| state constructors (`state_case`, patterns) | `@constructor` |
| machine and error names | `@function.definition` / `@type.definition` |
| effect name in `effect Counter =` | `@type.definition` |
| operation in `\| Next -> Int`, in a clause `Next =>`, impl and fn names | `@function.definition` |
| `Counter.Next` | `@type` + `@function` |
| the implementation in `given Atm`, `given { Atm, TestBank("1234") }` and `Logged<Visits>` | `@function` |
| continuation binder in `Next, k =>` | `@variable.special` |
| parameters | `@variable.parameter` |
| `Int`, `String`, `Bool`, `Unit`, `Option`, `Result`, `Never`, `List`, `_` in types | `@type.builtin` |
| other type names | `@type` |
| integers, strings, escapes, `true`/`false`, `()` | `@number`, `@string`, `@string.escape`, `@boolean`, `@constant.builtin` |
| `// comments` | `@comment` |

## Limits

- Checking is not the grammar's job: machine coverage and reachability,
  transition shapes, explicit continuation clauses in a machine, mixed inline and external
  effects beyond what the syntax rules out, and `become` (which is simply not
  syntax and parses as an ordinary call) are left to the compiler.
- Modules (spec §11.5) are covered: `import` with paths, `as` and member
  lists, `pub` and `pub opaque` before any item (a `visibility` node before
  the declaration), type declarations (aliases, `| Ctor(..)` alternatives,
  record types) and names qualified by a module (`counters.Counter`, also in
  constructor patterns).
- Not covered yet: `while`/`loop`/`break`/`continue`/`return`, string
  interpolation, record values and field update, canonical (unnamed) impls,
  compound assignment (`+=`), row/record spreads other than `| ..Interface`
  and `requires ..R`.
- Legacy forms are no longer syntax: `run x` reads as an identifier `run`
  followed by an expression.
- Trailing closures (spec §3.1.1) occupy the call's `closure` field. A bare block
  is a zero-argument `trailing_closure`. An explicit `fn(x) { ... }` is a
  `lambda_expression`. Either must start on the line of the closing `)`.
  In a `while`, `for` or `match` header the `{` after a call starts the body or
  the arms.
- Newlines: `(`, `-` and `[` at the start of a line begin a new statement
  (external scanner), so a `[` on the next line is a list literal, not an
  index. A same-line `[` after `e?` or `e!?` is a syntax error (no optional
  indexing; write `(xs?)[i]`), as are `grid[r, c]` and an assignment target
  that is not a name followed by `.field` and `[index]` selectors. `.`, a binary operator, a pipe or
  `given` at the start of a line continues the previous expression.
- Ranges: `a..b` is inclusive. Arithmetic binds tighter (`lo + 1..hi - 1` is
  `(lo + 1)..(hi - 1)`, `-3..-1` has negative bounds), comparison, `&&`, `||`,
  `??`, pipes and `given` looser (`x < 1..3` is `x < (1..3)`). Ranges do not
  chain: `1..2..3` is a syntax error, and so are `..=`, `1..` and `..3`. A range pattern takes integer literal bounds
  only (`1..9`, `-9..-1`, not `lo..9`). `..` as a binary operator never
  clashes with `x.field`, `| ..Interface` or `requires ..R`, and `1..3` lexes
  as two integers around `..`.
- `given` takes a primary operand (identifier, selection, call, parenthesized
  expression), or a braced provision list such as `given { Atm, FixedBank(1) }`. A second
  unparenthesized `given` is invalid; use explicit parentheses for nesting.
- The extension itself provides syntax support only. The separate
  [Telos language server](../../blood/lsp/README.md) has a Neovim setup.
  This extension does not launch it.
