# Notes on the runtime port (crates/telos-runtime to blood/runtime)

Blood 0.0.19.
Everything the Rust runtime does for a checked artifact is ported, tasks and actors included, on one engine.

## The engine

    lower.blood     checked program to flat node records (code.blood)
    scope.blood     which names closures capture, which variables need a box or an edit token
    compile.blood   nodes to register code, one unit per function, lambda, setup, clause or `given` body
    bytecode.blood  the instructions
    fast.blood      the dispatch loop: what needs only registers and the heap
    step.blood      every instruction, whole; `fast` stops before one that it cannot finish
    machine.blood   transitions: run a unit, deliver a value, unwind an error or a transfer
    delegate.blood  tasks without a body, and who can still resolve them (it asks jit/live.blood what a frame may still read)
    trace.blood     what a tracing host is told (../docs/tracing.md)
    debug.blood     what a debugger asks of the engine: marks to stop at, the variables in view, what answers each effect
    where.blood     the calls that led to a defect, and what each stuck task waits for; only read once a run has failed

- A frame is a heap object: `[below, pc, registers...]`. The collector traces it like any other, and a continuation
  is still two ends of a list of frames.
- `fast` takes the heap and the tables as slices. Through `mut m` every register access would load the `Vec`'s
  address and length again. It writes nothing before it knows it can finish an instruction.
- Defects are raised only in `step`, with the node of `bc_node[pc]` for their span.
- The body of a `given` runs above the installation's frames, so it is a unit of its own. It reaches the variables
  of its function through a pointer to that frame.
- A `(...)` block is a region of instructions, looked up only when an error unwinds.
- Anything that performs an operation, answers one or drops a continuation has to tell `trace.blood` when `Trace.on` is set,
  or leave the run to code that does.
- Steps of a budget are calls and backward jumps, not nodes, so a run pauses elsewhere than in Rust.

## The design problem: no unsynchronised Rc

The Rust shares values, scopes, frames, installations and continuations through about 100 uses
of `Rc`. Blood's only reference count, `std.sync.Shared`, is no substitute:

- it is linear: every holder must be released by hand on every path (repro 1), and a structure
  that holds one can only be released with a callback that takes it apart (repro 2);
- it is atomic: 100 million share/release pairs took 2.0 s, against 0.09 s for `Rc` clone/drop in Rust
  (repro 3).

So everything a run makes is an object in one `Vec<u64>`, named by a tagged 64-bit word, and
collected by copying (heap.blood). Consequences:

- **Values.** 61-bit integers, booleans, unit, functions and builtins are in the word. Strings
  and big integers live in two side tables, swept after each collection.
- **Scopes** do not exist at run time: a variable is a register, or a box if a closure can see it change.
- **Frames** are linked heap objects. Capturing or resuming a continuation relinks its two ends;
  popping the newest frame gives its words back, so ordinary evaluation runs like a stack.
- **Collection** runs only between transitions, when no Blood local holds a word. The compiler
  does not check that rule. `Program.collect_always` collects after every transition and is how
  it is tested. Programs of 10,000 frames and more don't end that way, as each collection copies the whole stack.
- **A memory limit** (limit.blood) counts words above the program's own, and the bytes of texts, integers and tables. Whatever can make
  something large asks with `fit` before it changes anything: the instruction or builtin then traps, and `make_way` collects and does it
  again. A new instruction or builtin that makes more than a few words has to ask too. [memory/README.md](memory/README.md) has the tests.
- **`Rc::make_mut`** (in-place `xs[i] = v`) becomes a token shared by a `mut` variable and the list it last wrote.
  Reading the variable as a value ends the loan, so the next write copies. A function that only reads from a
  parameter does not end it (scope.blood, `is_lent`).
  `xs = [..xs, x]` uses the same tokens to put the new items after the old ones, in room that a list gets when it moves
  (data.blood, "Growing").

## How fast it runs

`mise run bench:vm` times the programs in bench/vm, and `node scripts/bench-vm.ts --dir blood/tools/runtime/bench/fixed` those with
fixed-width integers.

On Linux and Macs functions that run often become machine code ([jit/README.md](jit/README.md)). Milliseconds of `main`, the lowest
median of the rounds on 23 December 2026, on a shared cloud machine (4 cores of a 2.1 GHz Xeon). _Before_ is main at `94d7cfa`:

| Program        | Before | Machine code | Times faster |
| -------------- | ------ | ------------ | ------------ |
| arith_loop     | 14.61  | 1.07         | 13.7         |
| calls          | 0.21   | 0.021        | 10.0         |
| checkout       | 1.51   | 0.24         | 6.3          |
| closures       | 4.80   | 0.99         | 4.8          |
| codec          | 6.60   | 1.53         | 4.3          |
| dispatch       | 0.90   | 0.032        | 28.1         |
| effects_resume | 6.12   | 0.23         | 26.6         |
| effects_state  | 8.24   | 0.30         | 27.5         |
| fib            | 4.52   | 0.43         | 10.5         |
| fixed_hash     | 17.10  | 1.40         | 12.2         |
| fixed_list     | 11.40  | 1.08         | 10.6         |
| fixed_loop     | 31.96  | 2.07         | 15.4         |
| fork_join      | 0.75   | 0.81         | 0.9          |
| host_calls     | 0.43   | 0.57         | 0.8          |
| install        | 2.20   | 0.16         | 13.8         |
| lists          | 8.73   | 1.02         | 8.6          |
| resume         | 2.89   | 3.90         | 0.7          |
| tail_rec       | 14.61  | 1.08         | 13.5         |

The programs that gain nothing spend their time resuming in the middle of a clause, switching tasks or asking the host, which the
interpreter still does.

## Other redesigns

- Fixed-width integers (§2.3.9) are `Int`s at run time. An operator with such a result is followed by `I_FIT`, which checks the
  exact result, and a function of an integer type is one instruction, `I_FIXED`. `fast` does both for small words
  (`small_fits`, `small_fixed`); big integers and defects go through fixed.blood.
- Code is flat records of `u32` in one vector, names are interned symbols.
- The scheduler is not generic over fibers and values; its `Transition` is a value the caller
  commits rather than a borrow of the scheduler.
- Rust ends an installation when its owner is dropped; here each path that drops frames says so.
  A recursive (weak) reference counts as gone once its installation is inactive.
- The loader doesn't check patterns again: the checker has. An artifact made by hand can have a match that misses a case, and
  then the run ends with a defect when the case comes.
- Blood's std prints the shortest digits of a float with ties to even, Rust with ties up (repro 4);
  `show_float` corrects it.

## Known differences

- differences/engine.md: how `?` and a failed child end a scope, and where `max_frames` or `max_scopes` stops a run.
- Reading JSON input, printing opaque values in `Debug` form, and lowering recurse on the
  native stack with the nesting of the input. Evaluation, printing and equality do not.
- A program is limited to 2^24 code words (refused loudly).

## Compiler limits met, each run with `blood run a.main`

1. `Shared` is linear.

       let a = std.sync.Shared.new(Env { value: 0 })
       let b = std.sync.Shared.share(a)

   `[access] rejected linear_not_consumed: linear value `a` must be consumed before scope exit`

2. A linked structure of `Shared` has no plain release.

       struct Env { value: u64, parent: Option<Shared<Env>> }
       std.sync.Shared.release(move b)

   `[check] rejected type_argument: std.sync.Shared.release requires Discard on type argument 1, but found field parent: field Some.value: a linear type; use Shared.release_with(...)`

3. The cost loop: `for i in 0..100000000 { let b = std.sync.Shared.share(a); ...; std.sync.Shared.release(move b) }`,
   1.99 and 2.27 s; Rust, the same with `Rc` and `black_box`, 0.088 s.

4. `std.text.push_f64_shortest(mut s, 999999999999997.25)` gives `999999999999997.2`, Rust's `{:?}` gives `999999999999997.3`.
   Both are correct shortest forms.

5. A closure cannot be stored: `struct H { f: fn(u64) -> u64 }`, `H { f: { x => x + k } }`.
   `[check] unsupported closure: a closure is second-class: pass a closure literal directly as a call argument`

6. A `Vec` behind a view cannot be iterated: `if m.get_view(1) is .Some(v) { for x in v { n += x } }`.
   `[check] rejected type_mismatch: found view std.Vec<u64>; a for walks an array, a slice, a Vec or an Iter`

7. `b.view().clone()` of a `Box<T>` is still a view: `expected a.T, found view a.T; ... (a view's .clone() is the same borrow)`. Use `b.get()`.

8. `@cold @inline(never)`: `[load] rejected duplicate_definition: @inline(never) is redundant beside @cold`.
