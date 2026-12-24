# Machine code

`runtime/` interprets a program's register code. On Linux and Macs, `jit/` makes machine code of the functions that run often,
while the program runs, and the two take turns. Everywhere else, and in the WebAssembly module, which carries none of this, the
interpreter does everything.

A run gives the same result, the same errors at the same places, asks its host for the same things in the same order, and takes
the same number of steps either way. `cli/jitcheck.blood` compares the two after every few steps, by the whole state of the
machine.

## Turning it on and off

- `telos run`, `telos test`, standalone programs, `telos-run`, `telos-conformance` and `telos-bench` use it. `TELOS_JIT=off` turns
  it off. `TELOS_JIT=1` makes machine code of whatever runs once, for tests; the number is how many calls or turns of a loop it takes.
- A host asks for it with `Program.use_native`, then steps with `Execution.step_with` or calls with `Program.call_with`, which need
  the service `rt.Code`. `rt.Code.Real` is the only layer that touches the system. Under `rt.Code.None`, and with plain
  `step` and `call`, a program is interpreted.
- What has to see every request and every handler, like a tracer, can simply not ask for it.
- The code pages, 16 MB of address space for a run that gets that far, are never writable and executable at once (on a Mac, for one
  thread at a time, as its `MAP_JIT` works). Where the system
  refuses them the interpreter goes on. They go back when the run ends; a run that is dropped before its end keeps them.

## How it goes

| File | What it does |
|---|---|
| `build.blood` | register code to a low form (`low.blood`), with what is known of each register (`facts.blood`) |
| `live.blood`, `assign.blood` | which registers are still read, and which go in processor registers or on the stack |
| `target.blood`, `x64.blood`, `arm64.blood` | the low form to the code of this processor. Another one needs another such file |
| `native.blood` | when a function is made, where machine code takes over, and when that is not worth it |
| `leave.blood` | going in and coming out |
| `given.blood`, `installs.blood` | `given`s, evidence and requests: who answers, found without leaving |
| `requests.blood` | the requests that a clause answers, for the interpreter once it takes over |
| `records.blood` | matching, taking apart and extending records |
| `texts.blood` | short texts as numbers, so that comparing them is comparing words |
| `memory.blood` | pages for code: the service `rt.Code` |
| `compare.blood`, `dump.blood`, `disasm.blood` | for tests, and for whoever works on this (`cli/jd.blood` prints a program's code) |

Machine code keeps its frames on its own stack. It guesses that integers are small, that a list is a list, that nothing is an
`error`. Where a guess fails it leaves: every frame on that stack is written to the heap as the interpreter would have it, the interpreter
runs that instruction whole, and machine code is tried again further on. Nothing has been done twice, because it leaves before the instruction and not
in it. An instruction that only computes, such as making a record, needs no such move: `step_aside` runs it on a copy of the frame.

Most handlers answer a request by computing something, so machine code calls the handler's clause like a function. If anything in the clause has to
leave, the continuation that the interpreter would have made is made then.

A `given` works the same way. Its frames are written to the heap, since its body reads the variables around it there, but its body
is called like a function, and the frames are put on the interpreter's stack only if something leaves.

It does not have: implementations with a completion clause or a setup that calls something, state machines, a resumption used any other way than last, and
arithmetic on big integers. Programs that spend
their time there are no faster.

## Working on it

    blood build telos.jitcheck.main -o out/jitcheck
    out/jitcheck 60 200 1 FILE.telosc...            # slices of up to 60 steps, 200 of them, seed 1
    out/jitcheck 60 200 SEED FILE.telosc@FUNCTION   # what it said again
    blood build telos.jd.main -o out/jd
    out/jd FILE.telosc 12                           # the code of a program, and the low form of unit 12
