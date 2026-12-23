# Notes on the runtime port (crates/telos-runtime to blood/runtime)

Entry `telos.run.main` in cli/run.blood; protocol tools/RUN-PROTOCOL.md. Blood 0.0.19.
Everything the Rust tree walker does for a checked artifact is ported, tasks and actors included.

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
- **Scopes.** A scope is a linked list of one-binding cells, not a vector and a length.
- **Frames** are linked heap objects. Capturing or resuming a continuation relinks its two ends;
  popping the newest frame gives its words back, so ordinary evaluation runs like a stack.
- **Collection** runs only between transitions, when no Blood local holds a word. The compiler
  does not check that rule. `TELOS_COLLECT=always` collects after every transition and is how
  it was tested.
- **`Rc::make_mut`** (in-place `xs[i] = v`) becomes a token shared by a `mut` cell and the list it
  last wrote. Reading the variable as a value ends the loan, so the next write copies.

What it costs, `out/telos-bench FILE 5` against the same with `TELOS_COLLECT=never` (ms, one of the
later runs): fib 26.4 / 33.7, closures 28.7 / 29.4, list_build 58.5 / 61.1, effect_loop 338.8 / 337.8,
deep recursion 44.7 / 40.6. Collecting costs nothing measurable except for deep stacks (10%), where
it also doubles peak memory (90 MB, against 46 MB for the Rust tree walker and 61 MB for its VM).
The token's cost: `list_helper` passes the list to a function between writes and is quadratic,
12 to 16 ms for 4000 elements against 1 ms in Rust's VM. Rust's tree walker is quadratic there too (200 ms).

## Other redesigns

- A call of an integer function (§2.3.9) on simple operands is evaluated in place, like an operator. Without that `xs[Int.from(i)]`
  would end the loan of `xs`, and a loop that also writes `xs` would be quadratic.
- Code is flat records of `u32` in one vector, names are interned symbols.
- `quick` evaluates an operand that needs no frame in place. It changes the number of steps, so
  a step budget stops elsewhere than in Rust; results do not change.
- The scheduler is not generic over fibers and values; its `Transition` is a value the caller
  commits rather than a borrow of the scheduler.
- Rust ends an installation when its owner is dropped; here each path that drops frames says so.
  A recursive (weak) reference counts as gone once its installation is inactive.
- The usefulness search of patterns recurses once per column (the Rust uses an explicit stack).
  It is the checker port's code, copied, as the two Rust crates also each have a copy.
- Blood's std prints the shortest digits of a float with ties to even, Rust with ties up (repro 4);
  `show_float` corrects it.

## Known differences

- Installations inside an explicit resumption that is dropped unresumed stay active, unless its
  clause ends, which discards it. No compared program shows this.
- `max_scopes` counts approximately when a body is wrapped in a completion.
- Reading JSON input, printing opaque values in `Debug` form, lowering, and checking patterns recurse on the
  native stack with the nesting of the input. Evaluation, printing and equality do not.
- A program is limited to 2^24 code words (refused loudly).

## Unported

- `fallible.rs`: programs without the checker's completions. Refused at load:
  "unported: a program without checked completions (fallible.rs)". No artifact is one.
- `fast.rs`, `fast/opt.rs`: the register VM (out of scope).
- Of `lib.rs` and telos-embed, what the protocol does not reach: reporting several outstanding
  requests at once (only the oldest is reported, as the protocol says), answering a batch,
  the lists of issued and withdrawn requests for durable hosts, `abandon`, and the exit report's
  secondary causes (kept in `Machine.causes`, not reported).

## Checks

All against telos-run-ref (Rust), comparing code, message, span and displayed value.
REF=~/work/tools/run-ref/target/release/telos-run-ref

| command | result |
|---|---|
| `python3 -I ~/work/conformance.py --bin out/telos-run --against $REF` | runs 438/438, signatures 20/20, 0 events differ |
| the same with `--sweep` | 255/255 entries of 80 programs |
| `python3 ~/work/tools/fuzz-run.py out/telos-run 6` | the programs in telos-runtime's Rust tests that compile (214): 400 runs, 0 differ |
| `gen-tasks.py /tmp/gt2 900 2`, then `fuzz-run.py out/telos-run 8 /tmp/gt2/*.telos` | random concurrent programs, answers and cancellations: 7004 runs, 24036 host steps, 0 differ |
| `gen-ints.py /tmp/gi 7 900`, then `fuzz-run.py out/telos-run 1 /tmp/gi/*.telos` | integers around 2^30, 2^60, 2^63 and floats: 27900 runs, 0 differ |
| `load-errors.py out/telos-run` | programs that skipped the checker: Rust's loader refuses 74 of 264, ours the same 74 in the same words |
| `blood test` | 20 pass, 5 of them the runtime's |

With `TELOS_COLLECT=always` the first, the sweep of test/, std/ and examples/ (241/241) and the 900
random programs give the same. One of the tests' programs (recursion to the frame limit) does not
finish in that mode: collecting two million frames after each step is quadratic.

`tools/fuzz_integers.py` (fixed-width integers, §2.3.9) found one more, in plain `Int` too: -2^30 times itself is 2^60, which no small
word holds, and the fast multiplication took it for one that does.

The comparisons with random programs found two bugs the conformance suite had not: a masked cancellation
did not report its pending request again, and floats from 1e-5 to 1e-4 were printed without an exponent.

fuzz-run.py, gen-tasks.py, gen-ints.py, load-errors.py, the benchmark programs and the two small Rust
tools are copied in tools/runtime/.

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
