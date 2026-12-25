# Telos in Neovim

Diagnostics, hover and go to definition with the [language server](../../blood/lsp/README.md), and a debugger. It needs
Neovim 0.11 or newer and no plugins.

![A run in Neovim that stands at a breakpoint](../../docs/screenshots/neovim.png)

## Set it up

```sh
mise run build:telos
mise run editor:lsp
```

Put `blood/out` on your PATH, and this in your `init.lua`:

```lua
dofile("/path/to/telos/editors/neovim/telos.lua")
```

To try it without either:

```sh
PATH="$PWD/blood/out:$PATH" nvim --cmd "luafile editors/neovim/telos.lua" examples/std/leaderboard.telos
```

## Debug

In a Telos file, F9 sets a breakpoint on the line under the cursor and F5 starts. They are `:TelosBreak` and
`:TelosDebug` too, and a key that you use already stays yours.

A window opens beside the program with the values, the calls and what answers each effect. The keys work there:

|               |                                                             |
| ------------- | ----------------------------------------------------------- |
| `n` `s` `o`   | next statement, into a call, out of it                      |
| `c`           | go on to a breakpoint or the end                            |
| `N` `C`       | back one statement, back to a breakpoint or the start       |
| `Enter`       | open a value, or look at the call or the task on that line  |
| `e`           | ask: a value such as `cart.lines[0]`, or `why sum`, `help`  |
| `a`           | answer what the run asks, if you closed the prompt with Esc |
| `p` `r` `q`   | pause, start again, quit                                    |

When the run asks for something that its host would give, Neovim asks you. Going back and forward again uses the
answers you gave.

`:TelosDebug total-3.telos-run.json` goes through a run that the [devtools](../../docs/devtools.md) saved.

For another entry or arguments, set `vim.b.telos_debug` or `vim.g.telos_debug` to what
[the debugging guide](../../docs/debugging.md#in-your-editor) lists:

```lua
vim.g.telos_debug = { entry = "total", args = { '["desk", "lamp"]' } }
```

`vim.g.telos_command` is the command, if it isn't `telos`. If you have
[nvim-dap](https://github.com/mfussenegger/nvim-dap), Telos is there as well.

## Check it

```sh
mise run editor:lsp:check
mise run editor:neovim:check
```
