# Telos language server

`telos-lsp` connects an editor to the parser, module linker and checker in `blood/`,
the ones behind Blood's `telos check`. It reads full documents over standard input and writes LSP
messages to standard output. It never runs the program.

## Try it in Neovim

Build it with Blood from the repository root and start Neovim 0.11 or newer with the example
[configuration](../../editors/neovim/README.md), which has a debugger too.

```sh
mise run editor:lsp
PATH="$PWD/blood/out:$PATH" nvim --cmd "luafile editors/neovim/telos.lua" examples/approval.telos
```

To keep the setup, put `telos-lsp` on your PATH and load the Lua file from
`init.lua` with `dofile("/absolute/path/to/telos/editors/neovim/telos.lua")`.
Other LSP clients can launch the same binary without arguments for `*.telos`.

In a new `.telos` buffer, enter this program.

```telos
effect Die =
    | Roll -> Int

fn roll() {
    Die.Roll
}

fn main() {
    roll()
}
```

Hover over the call in `main` with `K` to see `roll: fn() -> Int requires { Die }`.
Run `:lua vim.lsp.buf.definition()` there to jump to the declaration. Change the
call to `rol()` and the editor should flag the unknown name before you save.

## What works

- On open and each full-text change the server publishes versioned syntax,
  module and checker diagnostics. Errors, warnings and incomplete checks appear
  as errors, warnings and information. Locations use zero-based UTF-16 columns.
  Closing a buffer clears its diagnostics.
- Hover displays the checker's declaration type and inferred requirements for
  functions, named implementations and machines. The linker identifies uses,
  including qualified names and aliases. A local that shadows a declaration
  does not jump to it. Effect and error names also support navigation.
- The server uses bundled `std/` modules. It resolves other imports against the
  entry document's directory, as the CLI does, using **open documents in the
  same server session**. For `import math`, open the adjacent `math.telos`
  too. Opening, editing or closing that buffer rechecks dependents. Each open
  document publishes its own diagnostics. A definition must be in an open
  document to be a jump target.

## Boundaries and next steps

The server does no filesystem discovery. A missing buffer can cause an
unresolved import even when the CLI finds the file. Syntax or linking failures
clear navigation data until the graph links again. Checking is synchronous
and rebuilds each affected graph. Local variables, individual operation
definitions, completion and rename are future work. Formatting remains
available through [`telos fmt`](../../docs/cli.md).

The [Tree-sitter grammar](../../tree-sitter-telos), [Zed extension](../../editors/zed)
and [TextMate grammar](../../syntaxes) provide syntax support independently.
The Neovim configuration starts the server without installing a highlighter.

## Verify

```sh
(cd blood && blood test lsp)        # sessions on standard input and output
mise run editor:lsp:check           # also run a real headless Neovim client
```

The second command needs `nvim` 0.11+ on PATH. It opens a temporary buffer, observes
a diagnostic, edits the buffer, checks hover and definition, and stops the client.
