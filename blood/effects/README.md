# The search for handler bugs

These tests write every small Telos program out of a few constructs, ask the checker about each one, run the verified ones, and
compare with what the spec says the program does. They run with the rest of `blood test`, or alone:

    blood test effects                       # about 24,000 programs, 35 seconds of processor time
    blood test effects -k routes --seeds 8:200   # the larger ones, see below
    python3 -I tools/seeded_bugs.py effects  # that it finds the bugs in seeded/, about a minute each

Blood's own [`verify`](https://github.com/anomalyco/blood/tree/v0.0.20/pkg/verify) package walks the programs, shortest first. A
clean run is a proof for exactly these programs, with these answers from the host, and for no others.

## What is checked

1. A verified program never goes wrong: it resumes no continuation twice, uses no installation that has ended, and its error, `return`
   or `break` always has a target. Every effect that reaches the host is in the row that the checker reports.
2. The runtime gives the same requests to the host, in the same order, and the same value (§§3.4, 6.1, 7, 12.4, 12.5). A quarter of
   the programs also run with a pause at every step, and with a collection at every step.
3. A refused program is refused for a reason: one of its runs goes wrong, or one would if its conditions went another way,
   or it is one of the kinds under "Known".
4. A row holds no effect that no run could perform. For a quarter of the programs, a `requires` clause with that row is accepted,
   and one that leaves an effect out is refused.

## How it decides

`meaning.blood` runs a program on a stack of frames written from the spec. An installation is a frame, and a continuation is the
frames above it, moved off the stack. It shares nothing with the checker or the runtime. The host answers each `Get` with 0 or 1, and
every order of answers is tried, up to 4 of them. A longer run is compared up to there.

The checker doesn't know values, so it has to allow for a path that they rule out. For a refused program the same machine runs again
with every condition going either way, whatever its value.

## What is tried

A program is one function without parameters. It has effects `A` and `B` with an operation each, answered by implementations or by the
host, and `H.Put`, which only the host answers and which shows when something runs. The size counts constructs (`Op` in
`language.blood`).

| Test | Programs | Size | How many | Larger | How many |
|---|---|---|---|---|---|
| `clauses` | what a clause does with its `k`: calls it, gives it to a function or operation, keeps it in a closure or a `mut`, in branches, loops, guards and `({ })` blocks | 4 | 5,349 | 5 | 133,151 |
| `helpers` | the same in a function that gets `k`, with `return` | 5 | 2,926 | 6 | 30,773 |
| `blocks` | ways out of a `({ })` block in a loop | 5 | 852 | 7 | 22,140 |
| `routes` | which implementation a request reaches: nested `given`, `as`, closures called inside and outside, callbacks | 5 | 5,349 | 7 | 449,043 |
| `installers` | parameters, state, an installer used twice, `given c` | 6 | 2,834 | 7 | 54,006 |
| `leaving` | brackets, errors, `return` and `break` out of a `given`, with clauses that resume, wait or drop | 5 | 4,949 | 6 | 42,136 |
| `dropped` | those inside a `given` whose clause never resumes | 4 | 616 | 6 | 42,136 |
| `awaited` | those inside a `given` whose clause waits for its body | 4 | 912 | 6 | 64,404 |

The seeds 0 to 7 cover the first size, and the seeds 8 to 207 the larger one, with a few more constructs in `clauses` and `helpers`. All
837,789 of those passed on 23 December 2026, in 35 minutes of processor time, 16 of them for `routes`.

Machines, tasks, actors, cancellation, `..forwarding`, canonical implementations, completion clauses, generic effects, more than one
operation in an effect, a cleanup that performs a handled operation, and values other than `Int` and closures aren't tried.

## Known

The checker refuses these though they go well, so they are left out of the comparison:

- calling a closure over a continuation that a function returned, as in `let w = wrap(k)` and `w(1)`, or a continuation held by a `mut`
- giving a continuation to an operation, or to a clause of an implementation, which may run any number of times
- a `({ })` block that neither ends nor fails counts as one that may fail
- `given c` in a clause of an implementation expression, for a `c` from around it: the checker says that it doesn't know the effect
- what one closure given to `R.Run` requires counts for every use of `R.Run`, so such a row can be too wide
- a part that no run comes to, when the checker finds something wrong in it. Only such a program without another reason counts here.

A closure that keeps `k` and is never called doesn't stop a later `k(1)`, although §3.1 says that it owns `k`. That does no harm.

## Seeded bugs

Each patch in `seeded/` puts one small bug into the checker or the runtime, and `tools/seeded_bugs.py` requires the tests to find it. `m1` to
`m4`, `m7` and `m8` were in Telos before this search.
