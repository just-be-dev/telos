# VM benchmarks

`bench/vm/` holds the workloads that measure how fast the native Telos engine
(`blood/runtime`) executes scripts, apart from compiling and loading them.
`scripts/bench-vm.ts` compiles each one and has `telos-bench` (`blood/cli/bench.blood`)
time it. The tasks build both with Blood ([development guide](../docs/development.md)).

```sh
mise run bench:vm                                   # all workloads, table on stdout
mise run bench:vm -- --only fib --only lists        # a subset
mise run bench:vm -- --json target/bench/base.json  # keep the results elsewhere
mise run bench:vm -- --baseline target/bench/base.json  # compare with kept results
mise run bench:wasm                                 # same artifact, native then Node/Wasm
mise run bench:wasm -- --only calls --only dispatch
mise run bench:lua -- --only calls --only tail_rec  # matched stock Lua ports
```

`node scripts/bench-vm.ts --help` lists every option.

## What is measured

For each workload:

1. `telos compile` compiles it once (column `comp ms`; includes process start-up, so
   treat it as a rough figure);
2. `telos-bench` loads the artifact into the runtime alone (`load µs`, one load);
3. it runs the program once, whose result is checked against the `// expect:` header;
4. it warms up for `--warmup` seconds (0.5), then times repeated executions of the
   loaded program (host requests answered in-process): at least `--min-runs` (5)
   samples, then until `--time` seconds (3) or `--max-runs` (200).

The figure to compare is `cpu ms`, the median CPU time (user + system, from C's
`clock()`) per execution; `±mad` is the median absolute deviation as a share of it.
Wall time and the fastest sample are shown too. `gcs` counts the collections of one
execution, and `peak MB` is the most memory the process held.

On Linux on x86-64 `telos-bench` runs machine code, as `telos run` does. `TELOS_JIT=off` times the
interpreter ([blood/jit](../blood/jit/README.md)).

Only one benchmark runs at a time per machine (a lock file in the temporary
directory), so two worktrees do not disturb each other's timings. The header
records the commit, a dirty-tree flag, CPU, core count and load average, and warns
when the load average exceeds half the core count. CPU time is less sensitive to load
than wall time but not immune to it (cache sharing, efficiency cores on Apple
silicon): take a baseline on a quiet machine, and compare runs from the same machine.

Every run writes timing summaries and machine metadata to
`target/bench/vm/latest.json` (or `--json FILE`). `--baseline FILE` adds a column
with the speedup of each CPU median over a saved run and a geometric-mean summary.

## Comparing native and Wasm

`mise run bench:wasm` also builds the runtime-only Wasm module, and runs each
workload natively followed by a fresh Node
process under the same benchmark lock. Each pair uses **one compiled artifact**.
Both hosts open the same entry with the same grants, step in slices of 1,048,576
and answer each host request with its first integer plus one. The Wasm driver
checks every result against the header and the request count against native.
It also checks for live handles after disposal.

`Wasm/native` divides the Wasm median by the native **wall** median. A ratio of
2 means twice the elapsed time in Wasm. Both sides apply the same warm-up, time
budget and sample bounds independently. `W runs` and the second `±mad` describe the
Wasm samples. Execution includes JS adapter and JSON traffic on the Wasm side,
especially visible in `host_calls`. It excludes Node startup, module compilation,
instantiation and artifact loading. The `comp ms` and `load µs` columns remain
native. Use `mise run wasm:bench` for separate module and load timings.

In `target/bench/wasm/latest.json`, each workload's `wasm` object records Node
and V8 versions, module size, individual wall samples in nanoseconds, their
summary and linear memory capacity in bytes at instantiation, after loading,
after verification and after disposal. Capacity grows in pages and includes
allocator free space. It cannot tell you live heap usage or bytes per fiber.
`--baseline` continues to compare native medians only.

For a quick correctness check, run
`mise run bench:wasm -- --warmup 0 --time 0 --min-runs 1`.
Use the normal sampling defaults on an idle machine before comparing revisions.
Keep CPU, Node, compilers and build settings fixed.

## Workloads

Each file starts with comments:

```telos
// kind: stress            (stress or realistic)
// entry: main             (the function to run; default main)
// grant: Host             (an effect the host answers; repeatable)
// expect: (5000, 2500, …) (the printed result the run must produce)
```

| workload         | kind      | exercises |
|------------------|-----------|-----------|
| `arith_loop`     | stress    | `mut` loop with Int arithmetic and comparisons |
| `calls`          | stress    | 10,000 ordinary integer increment calls |
| `dispatch`       | stress    | 10,000 increments under one handler installation |
| `install`        | stress    | one ordinary handler installation per increment |
| `resume`         | stress    | one installation per increment, explicitly resuming and adding one to the returned answer |
| `fork_join`      | stress    | 1,000 task scopes, each forking and joining two siblings |
| `tail_rec`       | stress    | self and mutual tail calls |
| `fib`            | stress    | non-tail recursion |
| `closures`       | stress    | creating and calling closures, higher-order helpers |
| `lists`          | stress    | `std/list` map, sort, partition and fold (sort and partition update `mut` lists inside `std`) |
| `effects_state`  | stress    | a state handler performing an effect per iteration |
| `effects_resume` | stress    | handlers that resume, abort and nest |
| `host_calls`     | stress    | small host requests answered in-process |
| `checkout`       | realistic | records, variants, matching and errors in a shopping-cart script |
| `codec`          | realistic | string building, parsing and `std` modules in an encoder/decoder |

`calls`, `dispatch`, `install`, `resume` and `host_calls` all sum the same
10,000 increments. Compare whole loops. Subtracting two medians does not isolate
the cost of one VM instruction. See [Lua methodology](lua/README.md) for the
separate CPU comparison and which ports use equivalent algorithms.

Add a workload by dropping a `.telos` file with these headers into `bench/vm/`. Keep
a workload's work fixed once it has results to compare against: a change to the
script makes old numbers incomparable (rename it instead).

## Profiling

Run `blood/out/telos-bench` under a sampling profiler. This keeps it on one workload
for five seconds:

```sh
blood/out/telos-bench target/bench/vm/fib.telosc main 0 5000 1 1000000
```
