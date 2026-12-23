# The host scenarios on the journal: where Blood differs from Rust

`conformance/{durable*,files}.blood` against `conformance/src/{durable,files}.rs`. On the shipped programs all 33 scenarios pass
on both sides with the same evidence, but for the texts below. On edited programs the states are the same, but for the stricter
checks below; `tools/parity_conformance_durable.py` counts each time one of them decides.

## Checks the Rust leaves out

The catalogue's text asks for these, and only Blood looks. The edits and faults of the script show most of them.

- **Which value a run returned.** Rust searches the debug form for a name, so `FirstOfAll` is taken for `First`, `Boomerang` for
  `Boom`, `[TimedOut]` for `TimedOut` and any value holding an `Ok` for `Ok(..)`. Blood compares the value: `Err(First)` with the one
  secondary cause `Second`, `Err(Boom)`, `Received("hi")`, `TimedOut`, `Err(FileNotFound("dashboard.log"))`, `Err(PermissionDenied(path))`.
- **`concurrency/selective-waiting#ready-together`**: the two requests must be the receive and the timer.
- **What the journal holds, in order.** Rust counts records. Blood reads them: the cancel before the release's request
  (`cancel-while-suspended#journaled`); the request, its withdrawal, the outcome (`fail-fast#journaled`); a batch that names the receive as
  its winner, then the timer's withdrawal, then the outcome (`selective-waiting#journaled`); header and outcome only
  (`state-counter-aliases#collected-and-journaled`).
- **`durability/replay#command-in-doubt`**: exactly one outcome of the command is committed.
- **Every recovery appends nothing, and every refused late answer appends nothing**, in each scenario that has one.
- **`control/recursion-limit`**: the lowered limit is the one that ended the run, in memory and journaled, by its message.
- **`cleanup/file-open#outside-grant`**: nothing appears in the granted folder.
- **`durability/collection-independence#forced-collection`**: a journal written under one collection policy verifies under the other.
- **A program that never stops asking fails** after 64 requests in every scenario; some of Rust's loops never end. Test: "a program
  that never stops asking fails".

## `NativeFiles`

- **A link does not lead out of the grant.** Rust checks the path's text only, so a link inside the granted folder opens the file
  it points to anywhere. Here such a path is `PermissionDenied`. Test: "only files below the grant open, and opening makes none".
- **A `.` inside a path** (`sub/./a`) is refused, as the Rust's documentation says; its code refuses only a leading one.

## Texts

- Values are Telos text, not debug forms: `main ended Ok(())` for `main ended Done(Variant { family: Result, tag: "Ok", fields: [Unit] })`,
  `failed (defect frame-limit): Recursion too deep: ..` for `Failed { kind: "defect", .. }`. The reasons of failures are worded anew.
- The folder in the evidence of `outside-grant` has the name `std.test.TempDir` gives it.

## Collection counts

`embed` and `journal` can force collection and do not say how often a run collected. So `forced-collection` and
`collected-and-journaled` count on the machine below `embed`, which runs the same program under the same policy, and give that number.
It is not Rust's (18 and 30, for 4 and 40), because the two runtimes take different steps.

**A gap:** Rust also counts the collections of the journaled runs. Nothing here would notice if `DurableProgram.collect_always` did
nothing, and the evidence does not claim a count for them. That needs `collections()` on `embed.Execution` and `journal.DurableRun`.
Rust's journaled comparison run never collects; Blood's collects by the default policy, which a program this small never reaches.

## Tests of the Rust that could not fail

Two cases of `scenarios_reject_mutated_programs` in `conformance/tests/host.rs` replace `fn { Boom }` by `fn { 1 }`. That program does not
load (`a.Join!` then has nothing to propagate), so its scenarios fail before they check anything. The port keeps `Boom` in a branch that
is not taken, and its test refuses an edit that does not load.

## Checks

    blood build telos.conformance_durable.main -o out/conformance-durable
    (cd tools/reference/conformance-ref && cargo build --release)
    python3 -I tools/parity_conformance_durable.py [--per-program N] [--seed S]   # edited programs, both sides
    python3 -I tools/parity_conformance_durable.py --faults                       # faults planted in the Blood code

Every scenario is failed by at least two edited programs that load, on both sides, and by at least one planted fault.
