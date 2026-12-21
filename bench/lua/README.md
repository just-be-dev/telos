# Telos against stock Lua

Each file here is a Lua port of the `bench/vm` workload with the same name, timed
against the Telos original under the same rules. The target is stock PUC Lua, the
interpreter Telos means to beat: version 5.4.8, pinned in `mise.toml`, built by mise
from the lua.org source tarball with Lua's own makefile (`make macosx` / `make linux`,
`-O2`; no JIT: the harness refuses LuaJIT).

```sh
mise run bench:lua                          # every workload with a port: table + JSON
mise run bench:lua -- --only fib --only lists
mise run bench:lua -- --time 5 --max-runs 400
mise run bench:lua:check                    # each port's result, once, untimed
mise run bench:lua -- --reference           # time Telos's reference tree walker instead
node scripts/bench-lua.ts --help            # every option
```

`mise run bench:lua` builds the release `telos` and `telos-bench`, then runs
`scripts/bench-lua.ts`. It needs the pinned `lua` on `PATH`, which mise provides and
the script checks (`lua -v` must print `Lua 5.4.8`).

## What is measured

For each workload, Telos then Lua, one after the other:

- **Telos**: `telos-bench --only NAME --no-steps` (see `bench/README.md`): compile and
  load once, check the result, warm up, then time `start` plus stepping to the result
  of the loaded program.
- **Lua**: `bench/lua/harness.lua`: `loadfile` and run the chunk once (compiling and
  loading, untimed), run `main` once and check its printed result, warm up, then time
  calls of `main`.

Both sides use the same settings (`--warmup` 0.5 s, then at least `--min-runs` 5
samples and up to `--time` 3 s or `--max-runs` 200), the same figure, process CPU time
(user + system) per execution (`getrusage` in telos-bench, `os.clock()` in Lua, which
is `clock(3)`, user + system time of the process), and the same statistics: the median
and the median absolute deviation (MAD) as a share of the median. Lua's garbage
collector stays in its default (incremental) mode and is never forced; Telos frees an
execution's heap when the run ends, inside the sample.

The pass over the workloads (Telos then Lua for each) repeats `--rounds` times
(default 3). Each side reports the median of its round medians and of its round MADs,
so a burst of other work during one round does not decide a ratio; `range` is then the
lowest and highest ratio of a single round, whose two sides ran back to back. The JSON
keeps every round.

The comparison column is **telos÷lua = Telos CPU median ÷ Lua CPU median. Above 1
means Telos is slower** (2.00× = Telos takes twice Lua's time); the verdict column
spells it out. With `--rounds 1`, `range` is the ratio with each median moved by its
MAD toward, then away from, the other (a rough spread, not a confidence interval). The summary gives a geometric mean per
match class; the classes are never pooled. No threshold is applied: the numbers
belong to the machine they ran on, which the header records (CPU, cores, OS, load
average before and after, commit).

Every result is checked: telos-bench against the `// expect:` header of the `.telos`
file, and the Lua harness against the same header (the script checks the harness's
answer again). A port that computes anything else fails the run; `bench:lua:check`
also checks that a wrong expectation is rejected. Results print as `telos run` prints
them, so an Int that became a Lua float fails too.

Runs never overlap another benchmark: telos-bench takes the machine-wide lock file
(`$TMPDIR/telos-bench.lock`) and `bench-lua.ts` holds the same lock while Lua runs,
waiting up to `--wait` seconds for another holder. Results go to
`target/bench/lua/latest.json` (or `--json FILE`).

## Ports and how close they are

Each port says how it matches in its `-- match:` header, and its first comments say
what differs.

| workload         | match    | notes |
|------------------|----------|-------|
| `arith_loop`     | same     | |
| `calls`          | same     | ordinary integer increment calls |
| `fib`            | same     | |
| `tail_rec`       | same     | Lua's `return f(x)` is a proper tail call, as in Telos |
| `closures`       | same     | |
| `lists`          | same     | std's algorithms: bottom-up stable merge sort with a `less` closure, two-pass partition, closure folds; tables grow natively |
| `checkout`       | ported   | the Catalog handler becomes a function; errors are `nil, err` returns |
| `codec`          | ported   | std/codec's algorithms (field order, prepend, `take_field` scans and tails, tag tests) on tagged tables |
| `effects_state`  | approx   | the handler drives a coroutine |
| `effects_resume` | approx   | one coroutine per `given`; aborting abandons it |
| `host_calls`     | approx   | the harness answers yields from a coroutine |

- **same**: the same algorithm on the same inputs, written with features both
  languages have.
- **ported**: realistic tasks. The algorithms, inputs and results are the same,
  including those of the std functions the Telos script calls; Telos-only features
  (effect handlers that only answer, `Result` and `catch`, variants, records) use the
  nearest Lua idiom. Container plumbing (growing or copying an array) uses Lua's
  native table operations rather than a transliteration of std's buffer code.
- **approx**: Lua has no effect handlers, so these use coroutines, the closest general
  mechanism (a one-shot resumable continuation). They do the same operations with the
  same counts and results, but by a different mechanism; read their ratios as "how
  Telos effects compare with Lua coroutines", not as like for like. A Lua programmer
  would write the tail-resumptive `effects_state` handler as a plain closure call,
  which `closures` measures.

The paired `dispatch`, `install` and `resume` workloads distinguish Telos
handler operations with no direct Lua counterpart. `fork_join` uses structured
task scopes. These four workloads are skipped. If a new workload cannot be
ported honestly, leave out its `.lua` file:
the script then lists it as skipped with the reason.

Integers: Telos `Int` is arbitrary precision and its `%` takes the dividend's sign;
Lua integers are 64-bit and wrap, and its `%` floors. No workload leaves the 64-bit
range or takes `%` of a negative number, and the checked results would catch a port
that did.

## Rerunning against a faster VM

`mise run bench:lua` always builds and times the VM of the working tree, in release
mode. To measure an optimized VM, run it in a checkout with the optimization, and keep
the JSON of each run:

```sh
mise run bench:lua -- --json target/bench/lua/before.json   # on the old commit
mise run bench:lua -- --json target/bench/lua/after.json    # on the optimized one
```

The Lua side of the two files should agree within its MAD on a quiet machine; if it
does not, the machine changed between the runs, and the Telos ratios are not
comparable either. For Telos alone, `mise run bench:vm -- --baseline FILE` compares
two VM runs directly. [docs/vm-performance.md](../../docs/vm-performance.md) records
such a comparison: the register VM release against 97f23e2 and Lua 5.4.8.

## Adding a workload

Write `bench/lua/NAME.lua` for a `bench/vm/NAME.telos`: comments first, including
`-- match: same|ported|approx`, then a chunk that returns the `main` function, whose
results (one, or several for a tuple) must print as the `// expect:` header. A
workload with `// grant: Host` runs in a coroutine whose `coroutine.yield("Host", OP,
n)` the harness answers with `n + 1`.
