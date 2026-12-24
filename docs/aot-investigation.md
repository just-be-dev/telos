# Telos AOT: measured proof of concept

> **Historical investigation. Not shipped.** This report describes a throwaway
> prototype from commit `53878f7` (it lived under `proto/aot/`). The prototype
> code, scripts and result files are not in this repository, so the paths,
> commands and `results/` files named below no longer exist. Nothing here is
> implemented or planned work; the findings and caveats are kept as written.

Throwaway prototype (its own Cargo workspace, no new dependency).
It reads a checked `.telosc` artifact, lowers a subset to a small scalar IR
(`src/lower.rs`) and emits either C (`src/emit_c.rs`, built with the system `cc -O2`)
or a Wasm module directly as bytes (`src/emit_wasm.rs`, run by Node's V8). A program
outside the subset is refused as a whole, with the construct and byte span: the
host runs it in the interpreter instead.

## Answer

Yes, for the subset. On the four bench/vm workloads it compiles, AOT code runs
7–300× faster than stock Lua 5.4 and 230–1800× faster than the current Telos
tree walker, with Int overflow, fuel and a stack budget still enforced. The
subset is the catch: 4 of 10 bench/vm workloads compile. The other six need
heap data (Option/Result/List/closures), `resume`, or host effects. Those
features carry the real cost of the work: a value representation, a GC story,
and continuations.

## Subset

- `Int` (i64; overflow **traps**, it never wraps), `Bool`, `Unit`; a tuple of
  scalars as the entry's result only.
- Top-level functions, direct calls, self and mutual tail calls (C `musttail`,
  Wasm `return_call`), `let`/`mut`, assignment, `? :` / if, blocks, `while`,
  `loop`, `for i in a..b`, `break`, `continue`, `return`.
- **Tail-resumptive effect handlers**, compiled by evidence passing: `requires E`
  becomes a hidden frame-pointer argument, `body given H(args)` allocates the
  handler's state (parameters and `mut` setup bindings) in a frame, and `E.Op(x)`
  is a direct call of the clause. No continuation is captured. Conditions: a named
  `impl`, clauses without a `resume` binder, one impl per effect in the program,
  and no `return`/`break`/`continue` out of a `given` body.
- Refused, with the construct named: generics, every non-scalar type, closures,
  completion insertions (`?`-style Option/Result), `resume`, host effects,
  several handlers of one effect, `given` with `as`/`only`, Provision.

Fallback rate on bench/vm: **4/10 compile** (fib, arith_loop, tail_rec,
effects_state). The refusals are checkout, codec and lists (completion insertion),
closures (a non-scalar type), effects_resume (`resume`) and host_calls (a host effect).

## Correctness

The prototype's `check.sh` (output in `results/check.txt`, not kept) runs every bench/vm
workload and `tests/*.telos` through the interpreter, the native build and the
Wasm build and compares the printed results. **All supported programs match the
interpreter exactly**, including `tests/semantics.telos` (truncating division,
remainder sign, short-circuit, break/continue/return) and `tests/handlers.telos`
(handler parameters and state, Unit-answer operations, evidence through two
`requires` levels, a nested `given` that shadows the outer one, `break` inside a
`given` body).

The prototype refuses rather than diverges:

| test                                    | interpreter                    | native                           | Wasm                          |
| --------------------------------------- | ------------------------------ | -------------------------------- | ----------------------------- |
| overflow                                | `9223372036854775808` (bigint) | traps: overflow → fallback       | same                          |
| divzero                                 | division-by-zero error         | traps                            | traps                         |
| spin (`loop {}`)                        | runs until killed              | fuel exhausted                   | fuel exhausted                |
| deep (1e6 non-tail calls)               | `1000000`                      | `1000000` (256 MiB thread stack) | V8 stack exhausted → fallback |
| handler_escape (`break` out of `given`) | `2`                            | refused at lowering              | refused                       |

Telos `Int` is arbitrary precision; the AOT code is i64. On overflow the AOT
run fails and the host reruns the program in the interpreter. That rerun is
sound here only because the subset has no host effects, so nothing observable
has happened yet. Once host effects are in, the fallback needs a different
design (see risks).

## Performance

M1 Pro, macOS. CPU time (user+sys) per warm execution, median of 3 rounds of
medians (≥5 samples, up to 2 s or 200 runs per round). Compile and load are
excluded on every side. Literal inputs of the entry are hidden from clang
(`t_opaque`), otherwise it folds whole workloads into constants. **The machine
was heavily loaded (load average 80–290 on 10 cores)**: ratios are indicative,
absolute numbers are noisy.
Raw data (`results/bench-*.txt`, `results/*.json`) was not kept.

| workload       | tree walker | bytecode fast path¹ | Lua 5.4 | native | Wasm (V8) | Lua ÷ native | Lua ÷ Wasm |
| -------------- | ----------: | ------------------: | ------: | -----: | --------: | -----------: | ---------: |
| fuel off       |             |                     |         |        |           |              |            |
| fib            |       149.9 |                22.2 |    5.50 |  0.374 |     0.380 |        14.7× |      14.5× |
| arith_loop     |       721.3 |                49.2 |   19.45 |   1.43 |      2.65 |        13.6× |       7.4× |
| tail_rec       |       900.1 |                44.8 |   22.61 |  0.696 |      1.07 |        32.5× |      21.0× |
| effects_state² |       109.8 |                58.7 |   17.75 |  0.062 |     0.275 |         286× |      64.5× |
| fuel on        |             |                     |         |        |           |              |            |
| fib            |             |                     |    5.46 |  0.648 |     0.534 |         8.4× |      10.2× |
| arith_loop     |             |                     |   19.41 |   1.82 |      2.76 |        10.7× |       7.0× |
| tail_rec       |             |                     |   22.40 |  0.941 |      1.27 |        23.8× |      17.6× |
| effects_state² |             |                     |   18.03 |  0.103 |     0.271 |         175× |      66.5× |

ms. ¹ The register-bytecode fast path on branch
`helm/plato/implement-and-measure-an-aggressive-fast` (c17e382), timed with its
`telos-bench` on the same machine in the same hour. It is still 3–4× slower than Lua here.
² Lua's port of effects_state models the handler with a coroutine ("approx" in
the Lua harness), so this ratio compares different mechanisms. The native figure
is real work, not folding: clang inlined the clause, kept the handler state in a
register, and runs a 6-instruction loop 100 000 times.

Fuel (a decrement and test on each function entry and loop iteration) costs
1.3–1.7× on native code and little on Wasm, where V8 already spends that time.

### Build time, size, startup

|                                  |         fib | arith_loop | tail_rec | effects_state |
| -------------------------------- | ----------: | ---------: | -------: | ------------: |
| `telos compile` → `.telosc` (ms) | 50 / 7 warm |          7 |        8 |             7 |
| emit C (ms)                      |           8 |          8 |        7 |             8 |
| `cc -O2` C + harness (ms)        |         269 |        177 |      166 |           194 |
| emit Wasm (ms)                   |          12 |          7 |       10 |             6 |
| `.telosc` (bytes)                |        3057 |       3051 |     3475 |          3453 |
| program object `.o` (bytes)      |        1552 |       1416 |     1744 |          1472 |
| Wasm module (bytes)              |         387 |        400 |      484 |           508 |
| Wasm compile+instantiate (ms)    |        0.64 |       0.64 |     1.69 |          0.74 |

The C path's build is dominated by spawning clang (~170–270 ms). Emitting Wasm
takes under 12 ms, and the module is about 1/7 the size of the `.telosc`. For
comparison, the interpreter loads an artifact in ~60 µs (telos-bench "load µs").
Native startup inside a host is a `dlopen` or a static link, which I did not
measure. The 6–11 ms measured is process spawn of the test harness.

## The topics that decide the next step

- **Effects / continuations.** Tail-resumptive handlers (the common State /
  Reader / Counter shape) need no continuations. Evidence passing makes them
  direct calls that the C compiler inlines. `resume` (non-tail or multi-shot)
  needs captured continuations. Options: CPS or a state-machine transform of the
  functions between handler and perform (the Koka / OCaml 5 route), or stack
  switching (the Wasm stack-switching proposal, not yet shipped in browsers).
  The prototype refuses them. One handler per effect keeps evidence static; a
  second impl needs evidence to carry a clause table (an indirect call).
- **GC / heap values.** None in the subset. Every refused workload past the
  effects case needs heap values: lists, variants, Option/Result, closures.
  The next milestone must pick a value representation and decide how compiled
  code and the runtime's heap share it (the embedding API's
  `Value` already crosses that boundary).
- **Overflow.** i64 with trap, then fall back to the bigint interpreter. That is
  cheap (one `adds` + `b.vs`) and exact, but only while a rerun is
  unobservable.
- **Tail calls.** Proper: clang `musttail` with padded signatures (every function
  takes `max_arity` i64 arguments) and Wasm `return_call` (Node 20+, Safari 18.2+).
  `tests/tail_rec` runs 1e6 deep in constant stack on both.
- **Fuel / stack / isolation.** Fuel is a global counter on every entry and loop
  back-edge. The stack is a frame-address check against a host-set limit on a
  256 MiB thread in C. In Wasm it is the engine's own limit, so `t_deep` falls back
  there, and handler frames use a 64 KiB linear-memory page. Native C has
  no memory isolation: it must be trusted code built by us. Wasm is
  sandboxed by construction, so it is the only option for untrusted or browser hosts.
- **Debug info.** None. Lowering keeps spans and refusals name byte ranges, but
  failures in compiled code report a code (overflow, div0, fuel, stack) with no
  location. A span table keyed by trap site is straightforward for Wasm (custom
  section) and C (`#line`).
- **Portability.** C needs a C compiler at build time (clang/gcc for statement
  expressions and `musttail`), so it cannot run in the browser. Wasm needs
  nothing beyond the engine that the JS embedding already has, and the emitter is
  ~600 lines of dependency-free Rust.
- **Fallback boundary.** Whole-program fallback is crude. 6 of 10 workloads go
  fully to the interpreter. A per-function boundary (compiled functions callable
  from the interpreter and back) would raise coverage. It needs the shared
  value representation above.

## Recommendation

1. **Target Wasm first, not C.** It runs within 1–2.5× of native, beats Lua by
   7–65× on this subset, builds in milliseconds with no toolchain, sandboxes,
   and runs where the JS embedding already runs. C stays as the "fast native
   host" option once a trusted-host story exists.
2. **Next milestone: heap values in Wasm.** Pick one representation (WasmGC
   structs/arrays, which V8, SpiderMonkey and JSC ship, or a linear-memory heap
   with the runtime's GC), then compile variants, `match`, Option/Result
   completion, and Lists. Success: lists, codec and checkout compile and match the
   interpreter. Same harness, same tables.
3. In parallel, the bytecode fast path stays worth landing: it is the fallback for
   everything AOT refuses, and even it is still 3–4× slower than Lua.

## Risks

- **Two semantics to keep equal.** Every AOT feature is a second implementation of
  the language. `check.sh` style differential tests against the interpreter
  (already the reference for the fast path) must gate it.
- **Overflow fallback with effects.** Once host effects compile, a rerun can
  repeat them. Alternatives: a checked bigint slow path in compiled code, or
  re-entering the interpreter mid-run (hard).
- **`resume` may dominate real programs** (generators, async, search). If so,
  the continuation transform is the main project, not an add-on.
- **The measurements ran on a saturated machine.** Rerun `bench.ts` and
  the benchmarks on a quiet one before quoting numbers.

## Reproduce (historical)

The prototype is not in this repository, so these steps cannot be run from
`main`. They are kept to show how the numbers were produced; check out
`53878f7` to run them.

```sh
cargo build --release -p telos-cli                      # repo root: the interpreter
(cd proto/aot && cargo build --release)
proto/aot/check.sh                                      # correctness matrix
node scripts/bench-lua.ts --json proto/aot/target/lua-baseline.json   # interpreter vs Lua (telos-173)
node proto/aot/bench.ts --interp proto/aot/target/lua-baseline.json \
  --only fib --only arith_loop --only tail_rec --only effects_state [--fuel]
proto/aot/build.sh target/telosc/fib.telosc target/out/fib   # one program, both back ends
```
