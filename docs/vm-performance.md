# Optimized VM: measured against the previous VM and stock Lua

The register VM release (the fast-path work after 97f23e2: native records, fields,
`??`, `match` and lambdas; rotated loops; fewer allocations; the tail-resumption
shortcut; `!` in compiled clause bodies; the load-time bytecode optimizer), measured
on 2026-12-21 at f9de004 with the same harness against 97f23e2 and against stock
PUC Lua 5.4.8.

This page is history: it measures the Rust VM with the Rust `telos-bench`, which left
the repository after 86a017c. The engine in `blood/runtime` is measured in
[blood/NOTES-runtime.md](../blood/NOTES-runtime.md) and by [`bench/`](../bench/README.md).

## Summary

- Telos CPU time per execution: geometric mean **1.42× faster** than 97f23e2 over
  all 10 workloads (range 0.98× to 2.53×). 9 of 10 improved, by 1.11× to 2.53×;
  `host_calls` is unchanged (0.98×, within 2% of the baseline).
- Stock Lua 5.4.8 is still faster on every workload. Against Lua, by match class
  (never pooled): **same** 4.07× → **3.17×** slower, **ported** 18.69× → **10.13×**
  slower, **approx** 4.41× → **3.13×** slower.
- Load time (`Program::load` of an artifact) rose 9–60%, because the bytecode
  optimizer runs at load: about +0.3 to +0.8 ms on the larger programs.
- Wasm: the runtime-only module grew 10% (brotli 314.9 → 346.7 KiB; gzip 451 KiB,
  under the 500 KiB budget of `wasm:size`); the full module grew 4%.
- Correctness: every workload prints its checked `// expect:` result on both sides.
  The audit of this VM (telos-191) found one defect, a free-name cache that leaked
  between runs of one `Program`; it is fixed (the cache is removed) and covered by
  `crates/telos-runtime/tests/program_reuse.rs`.

## Method

- **Machine**: Apple M1 Pro (10 cores), macOS 27.0.1, rustc 1.90.0, Node 24. stock PUC
  Lua 5.4.8 pinned in `mise.toml` (an interpreter, no JIT).
- **Builds**: both sides `cargo build --release --locked -p telos-cli -p
  telos-bench`. The baseline is `git archive 97f23e2` with HEAD's `crates/telos-bench`
  dropped in, so both sides use the same timer, statistics and counting allocator
  (only HEAD's `--fallbacks` run counters, which 97f23e2's runtime lacks, were
  stubbed out in the baseline copy; they are off the timed path). The workloads
  (`bench/vm`), the Lua ports (`bench/lua`) and `scripts/bench-lua.ts` are identical
  at both commits.
- **Timing**: `node scripts/bench-lua.ts` (see [bench/lua/README.md](../bench/lua/README.md)):
  per workload, Telos then Lua, 0.5 s warm-up, then 5–200 samples for up to 3 s;
  process CPU time (user + system) per execution; median of each round's median over
  3 rounds. Compile and load are excluded on both sides.
- **Order**: base, HEAD, base, HEAD (four full runs, 09:28–09:40), so drift in the
  machine affects both sides alike. The tables use the median of the two passes per
  side (Lua: median of all four). The speedup of each pass is given; they agree
  within 0.03× on every workload.
- **Load, allocations, GC**: `telos-bench --no-steps --time 0.5` on each build
  (`load µs` is the median of repeated `Program::load` calls of the compiled
  artifact). **Coverage**: `telos-bench --fallbacks`. **Wasm**: `mise run wasm:size`
  on each tree, sizes re-measured with `gzip -9` and `brotli -q 11`.

## Execution time

CPU ms per execution (median). _speedup_ = 97f23e2 ÷ HEAD; _÷ Lua_ = Telos ÷ Lua,
above 1 means Lua is faster.

| workload         | match  | 97f23e2 ms | HEAD ms | speedup (pass 1, 2) | Lua ms | 97f23e2 ÷ Lua | HEAD ÷ Lua |
| ---------------- | ------ | ---------: | ------: | ------------------: | -----: | ------------: | ---------: |
| `arith_loop`     | same   |      44.05 |   39.52 |  1.11× (1.11, 1.12) | 19.448 |         2.27× |      2.03× |
| `closures`       | same   |      28.91 |   24.11 |  1.20× (1.20, 1.20) |  6.496 |         4.45× |      3.71× |
| `fib`            | same   |      21.67 |   17.61 |  1.23× (1.23, 1.23) |  5.459 |         3.97× |      3.23× |
| `lists`          | same   |      67.53 |   39.57 |  1.71× (1.71, 1.70) |  4.615 |        14.63× |      8.57× |
| `tail_rec`       | same   |      42.72 |   34.34 |  1.24× (1.26, 1.23) | 22.356 |         1.91× |      1.54× |
| `checkout`       | ported |      12.87 |    7.04 |  1.83× (1.85, 1.80) |  0.648 |        19.86× |     10.87× |
| `codec`          | ported |      44.28 |   23.76 |  1.86× (1.88, 1.84) |  2.518 |        17.58× |      9.43× |
| `effects_resume` | approx |      72.86 |   28.74 |  2.53× (2.53, 2.54) |  8.686 |         8.39× |      3.31× |
| `effects_state`  | approx |      47.29 |   42.07 |  1.12× (1.11, 1.13) | 17.749 |         2.66× |      2.37× |
| `host_calls`     | approx |       9.75 |    9.99 |  0.98× (0.97, 0.98) |  2.549 |         3.83× |      3.92× |

Geometric means:

| class                     |   n | speedup | 97f23e2 ÷ Lua | HEAD ÷ Lua |
| ------------------------- | --: | ------: | ------------: | ---------: |
| same                      |   5 |   1.28× |         4.07× |      3.17× |
| ported                    |   2 |   1.84× |        18.69× |     10.13× |
| approx                    |   3 |   1.41× |         4.41× |      3.13× |
| all (Telos vs Telos only) |  10 |   1.42× |               |            |

Lua's medians varied by at most 4% between the four runs (`closures` 6.30–6.83 ms;
all others within 1.5%).

## Load, allocations and collections

Per execution; _load_ is `Program::load` of the compiled artifact.

| workload         | load µs 97f23e2 | load µs HEAD | load |      allocations | peak live KB | collections |
| ---------------- | --------------: | -----------: | ---: | ---------------: | -----------: | ----------: |
| `arith_loop`     |            68.3 |         75.3 | +10% |            5 → 5 |        1 → 1 |       0 → 0 |
| `checkout`       |          1009.1 |       1572.5 | +56% |   167907 → 68900 |  1124 → 1072 |       2 → 1 |
| `closures`       |            80.5 |         94.6 | +18% |    12037 → 12032 |    620 → 620 |       1 → 1 |
| `codec`          |          1875.8 |       2714.8 | +45% |  511131 → 219720 |  2269 → 2218 |      13 → 5 |
| `effects_resume` |            86.8 |        102.2 | +18% | 1071862 → 359139 | 17168 → 1522 |     12 → 12 |
| `effects_state`  |            69.8 |         79.6 | +14% |  400022 → 300022 |        2 → 2 |       0 → 0 |
| `fib`            |            61.1 |         67.8 | +11% |          36 → 36 |        6 → 6 |       0 → 0 |
| `host_calls`     |            62.0 |         70.0 | +13% |  230012 → 230012 |        2 → 2 |       0 → 0 |
| `lists`          |           532.2 |        850.1 | +60% | 1020258 → 382232 |  1907 → 1672 |       6 → 5 |
| `tail_rec`       |            71.2 |         77.9 |  +9% |          10 → 10 |        1 → 1 |       0 → 0 |

For a host that loads once and runs many times this is paid once; for one short
run of `checkout` it costs about 0.56 ms against 5.8 ms saved.

## Wasm size

| module                              | 97f23e2 raw / gzip / brotli (KiB) | HEAD raw / gzip / brotli (KiB) | brotli |
| ----------------------------------- | --------------------------------- | ------------------------------ | -----: |
| `telos.wasm` (full)                 | 3589.1 / 1042.1 / 738.2           | 3735.9 / 1084.0 / 769.0        |    +4% |
| `telos-runtime.wasm` (runtime only) | 1288.5 / 410.3 / 314.9            | 1431.7 / 451.2 / 346.7         |   +10% |

## Coverage and remaining fallbacks

Functions the fast path compiles: 97f23e2 rejected 2 of 87 in `checkout` and 1 of 52
in `codec`; HEAD compiles every function of every workload. What still leaves the
fast path during one run (`telos-bench --fallbacks`, HEAD):

| workload         | machine calls               | delegated to the tree walker            |
| ---------------- | --------------------------- | --------------------------------------- |
| `checkout`       | 4397 handler                | 403 `given`, 400 recovery               |
| `codec`          | 11816 handler, 1500 closure | 906 `given`, 602 evidence, 600 incoming |
| `effects_resume` | 102100 handler              | 101 `given`                             |
| `effects_state`  |                             | 1 `given`                               |
| `host_calls`     | 10000 handler               |                                         |
| `lists`          | 22510 handler               | 5 `given`                               |
| others           | none                        | none                                    |

The remaining gaps are effect plumbing: handler clauses are entered through a
machine call, and `given`, evidence passing and incoming requests are
delegated to the tree walker, as is a `return` in a clause body that leaves
through its function. These dominate the `ported` and `approx` classes, where the gap
to Lua is largest.

## Caveats

- **Classes are not comparable to each other.** `approx` workloads compare Telos
  effect handlers with Lua coroutines (a different mechanism); `ported` ones use Lua
  idioms for Telos-only features. Read only `same` as like for like.
- **One machine, one hour.** The load average was 15.8 at the start of the first
  baseline run (other builds) and 3.3–5.1 afterwards. CPU time is less sensitive to
  load than wall time, and the two passes agree within 0.03×, but the absolute
  numbers belong to this machine.
- **The free-name cache is gone.** 54f051a (68a83b6~1) cached free-name lookups; the audit showed
  it read and wrote other runs' bindings on a reused `Program`, so it was removed
  rather than made per-run. Its removal measured 0.99× geometric mean (noise level)
  on `bench:vm`; the figures above are without it.
- **`host_calls` did not improve** (0.98×, consistently in both passes): the request
  round trip, not the bytecode, dominates it.
- Load time is a cost of the optimizer, not measured in the execution tables.

## Correctness checks behind these numbers

- Every timed run is checked against the workload's `// expect:` result (Telos and
  Lua).
- `CI=1 mise run check` on this branch rebased onto a68fd65: passed, 896 tests, 0
  failed.
- The telos-191 audit suite (tail-resume shapes under every policy, budget and
  cancellation point, `!` in clauses, optimizer edge cases, and the reuse repros):
  9 of 9 pass.
- `tests/program_reuse.rs`: one `Program` shared by sequential, interleaved and
  staggered runs and a clone, entries that allocate in different orders (closure and
  clause reads, clause and lambda writes, nested tail resumes, host requests,
  collecting loops), every collection policy, budgets 1, 3, 50 and unlimited,
  optimized and unoptimized. With the `fast.rs` of 54f051a restored all 5 of its tests fail
  (wrong sums, and a write landing on another run's immutable binding); they pass now.

## Reproduce

On a checkout of 86a017c or before, which still has the Rust `telos-bench`:

```sh
mise run bench:lua -- --json target/bench/lua/head.json   # this tree
mise run bench:vm                                          # load µs, allocations
target/release/telos-bench --fallbacks bench/vm            # coverage and fallbacks
mise run wasm:size
```

For the baseline, build 97f23e2 with that checkout's `crates/telos-bench` and run the
same commands there; alternate baseline and HEAD runs.
