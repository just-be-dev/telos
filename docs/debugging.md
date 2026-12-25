# Debugging a program

`telos debug` runs a program, stops before its first statement and lets you go through the run,
forward and back.

```sh
telos debug fees.telos
telos debug --grant Prices shop.telos
telos debug --entry total --grant Prices shop.telos '["desk", "lamp"]'
```

It takes what [`telos run`](cli.md) takes. The program needs no change, and there is nothing in a normal
run or build that is only there for the debugger.

## Going through a run

```
#1 shop.telos:13:29 in main
  13 | fn main() requires Prices { total(["desk", "lamp"]) }
debug> continue
#4 shop.telos:9:9 in total
  9 |         sum = discount(sum + Prices.Of(name))
? Prices.Of("desk")
answer> 80
    sum = 80
    name = "lamp"
#7 shop.telos:9:9 in total
  9 |         sum = discount(sum + Prices.Of(name))
? Prices.Of("lamp")
```

Each stop has a number, and shows what the step changed. The same number is the same place each time, so
`go 4` goes back to it. A run stops before each statement, before the value of a block and before the body
of a `match` case. It passes the statements of `std` without a stop.

| Forward         |                            | Back                  |                              |
| --------------- | -------------------------- | --------------------- | ---------------------------- |
| `step`, `s`     | the next stop              | `back step`, `bs`     | the one before               |
| `next`, `n`     | over calls                 | `back`, `bn`          | over calls                   |
| `out`, `o`      | to the caller              | `back out`, `bo`      | to where this was called     |
| `continue`, `c` | to a breakpoint or the end | `back continue`, `bc` | to a breakpoint or the start |

An empty line does the last of these again, and Ctrl-C stops a run that goes on and on. `break 12` stops at a
line, `break lib/fees.telos:12` at one of another file, `break Prices.Of` before an operation and `break Prices`
before any of that effect. `break` lists them and `clear 1` removes one.

`next` stays in the task it is in, and other tasks run meanwhile. `step` goes to whatever runs next, in any
task.

## In your editor

`telos debug --dap` speaks the
[Debug Adapter Protocol](https://microsoft.github.io/debug-adapter-protocol/), so an editor with a debugger can
drive it: breakpoints in the margin, the buttons for stepping, also back, and values beside the source or under
the pointer. [`editors/`](../editors) has what each one needs.

The editor starts the program with these, in a file such as `.vscode/launch.json`:

```json
{ "type": "telos", "request": "launch", "name": "Shop", "program": "${file}" }
```

|               |                                                                                                                   |
| ------------- | ----------------------------------------------------------------------------------------------------------------- |
| `program`     | the file to run                                                                                                   |
| `entry`       | the function to call, `main` if it isn't there                                                                    |
| `args`        | its arguments, each a Telos literal in a string: `["[\"desk\", \"lamp\"]"]`                                       |
| `grant`       | the effects that you answer for. Without it, all that the entry needs                                             |
| `replay`      | a [recording](#a-run-from-your-app) to go through instead. With a `program`, that one runs with the answers in it |
| `stopOnEntry` | `true` stops before the first statement                                                                           |
| `stopAtEnd`   | `false` ends with the run. Otherwise it stops there first, so that you can go back                                |

A stop where the run asks for something waits for you: type the answer in the debug console. A name there shows
its value, and `why sum`, `handlers`, `effects`, `tasks`, `go 4` and `forget` do what they do
[here](#finding-out-why). `back` goes to the breakpoint before this one, for an editor without a button for that. A breakpoint can also be the name of an operation, an effect or a function, where the
editor has such breakpoints.

Each task is a thread, and the scope "Handlers" says what answers each effect.

A recording holds its program. If a file in your folder says the same, the editor shows that file, and your
breakpoints in it count. Otherwise it shows the program from the recording.

## Finding out why

- `vars` shows what is in view, and `print cart.lines[0].price` a part of it.
- `why sum` goes back to the statement that gave `sum` the value it has.
- `calls` lists the calls that led here. `up` and `down` choose which of them `vars`, `print` and `why` look at.
- `handlers` says what answers each effect here: which `impl`, and the `given` that installed it, or the host.
- `effects` lists the last operations with their arguments, what answered each and what it gave. Its numbers
  are stops, for `go`.
- `tasks` says what each task does or waits for, and `task 0.1` looks at another one.
- `list` shows the source around here.

A run that fails stops where the defect is raised, before anything is released, with all its calls and
variables there. Going on from there runs the cleanup. One where every task waits for another stops too, and
says which waits for which.

## What the host answers

When the run asks for a granted effect, type the answer, a Telos literal, as for `telos run --grant`. Going back
and forward again uses the answers you gave, so nothing is asked twice. `forget` drops those after the current
stop, to try others.

Commands come from standard input, one on a line, so a script or an agent can use it too:

```sh
printf 'continue\nvars\nwhy count\n' | telos debug report.telos
```

## A run from your app

`telos debug --replay RECORDING` goes through a run that happened in another host, with the answers that the host
gave. The [devtools](devtools.md) make the recordings, in a server, a script or a page. With a FILE after it,
an edited program runs with the same answers.

## How it goes back

With the same answers a Telos run does the same thing each time, tasks included. So `telos debug`
keeps the answers and, every so often, a copy of the run. To go back it takes the last copy before that
stop and runs on from it. Nothing is asked of the host again.

A program loaded for the debugger has a mark before each statement (`blood/runtime/debug.blood`), and a call
that is the last thing a function does keeps its caller on the stack, unless it could be a loop.
Everything else is the same, so it gives the same results. It runs in the interpreter, without machine code,
so a long computation is slower than with `telos run`.

It needs the source, so it can't debug a compiled artifact or a `--js` module.
