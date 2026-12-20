# VM benchmarks

`bench/vm/` holds the workloads for `telos-bench` (`crates/telos-bench`), which
measures how fast the native Telos VM executes scripts, apart from compiling and
loading them.

```sh
mise run bench:vm                                   # all workloads, table on stdout
mise run bench:vm -- --only fib --only lists        # a subset
mise run bench:vm -- --json target/bench/base.json  # keep the results elsewhere
mise run bench:vm -- --baseline target/bench/base.json  # compare with kept results
mise run bench:vm:profile lists 5                   # where one workload's time goes (macOS)
```

`target/release/telos-bench --help` lists every option.

## What is measured

For each workload `telos-bench`:

1. compiles it once with the release `telos compile` (column `comp ms`; includes
   process start-up, so treat it as a rough figure);
2. loads the artifact with the runtime alone, `telos_embed::Program::load`, over
   repeated loads (`load µs`);
3. runs it once and checks the result against the `// expect:` header, then once
   more one step at a time to count evaluation steps (`steps`, untimed);
4. times warm, repeated executions of the loaded program (`start` and stepping to
   the result, host requests answered in-process): at least `--min-runs` (5)
   samples, then until `--time` seconds (3) per workload or `--max-runs` (200).

The figure to compare is `cpu ms`, the median CPU time (user + system, from
`getrusage`) per execution; `±mad` is the median absolute deviation as a share of
it. Wall time and the fastest sample are shown too. `ns/step` is CPU time per
evaluation step, a rough cost of one VM step for that kind of code. `gcs` counts
runtime collections in one execution.

Only one `telos-bench` runs at a time per machine (a lock file in the temporary
directory), so two worktrees do not disturb each other's timings. The header
records the commit, a dirty-tree flag, CPU, core count and load average, and warns
when the load average exceeds the core count. CPU time is less sensitive to load
than wall time but not immune to it (cache sharing, efficiency cores on Apple
silicon): take a baseline on a quiet machine, and compare runs from the same machine.

Every run writes all samples and the machine metadata to
`target/bench/vm/latest.json` (or `--json FILE`). `--baseline FILE` adds a column
with the speedup of each CPU median over a saved run and a geometric-mean summary.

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
| `tail_rec`       | stress    | self tail calls with several arguments |
| `fib`            | stress    | non-tail recursion |
| `closures`       | stress    | creating and calling closures, higher-order helpers |
| `lists`          | stress    | `std/list` map, sort, partition and fold (sort and partition update `mut` lists inside `std`) |
| `effects_state`  | stress    | a state handler performing an effect per iteration |
| `effects_resume` | stress    | handlers that resume, abort and nest |
| `host_calls`     | stress    | small host requests answered in-process |
| `checkout`       | realistic | records, variants, matching and errors in a shopping-cart script |
| `codec`          | realistic | string building, parsing and `std` modules in an encoder/decoder |

Add a workload by dropping a `.telos` file with these headers into `bench/vm/`. Keep
a workload's work fixed once it has results to compare against: a change to the
script makes old numbers incomparable (rename it instead).

## Profiling

`mise run bench:vm:profile WORKLOAD [SECONDS]` (macOS with Xcode) builds a release
binary with line tables into `target/profiling`, records `telos-bench --profile`
(the workload's execution repeated for SECONDS, nothing else) with the Time Profiler,
and prints the time by cost bucket, subsystem, module, function and source line
(`scripts/bench-profile.ts`). The trace and the summary are kept in
`target/bench/profile/`; `open target/bench/profile/WORKLOAD.trace` shows the trace
in Instruments.

Elsewhere, run the same thing under your profiler, e.g.
`perf record -g target/release/telos-bench --profile 5 --only fib bench/vm`.
