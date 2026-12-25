# The journal in Blood

If a worker dies, a replacement continues the run from the journal of its host operations. This is a port of the
Rust crate telos-journal, which it replaced, over `embed/`. The journals are the same, byte for byte: a run that the Rust started can go on here.

| File | What it holds |
|---|---|
| `run.blood` | `DurableProgram` (`load`, pinned by the SHA-256 of its source and by the build) and `DurableRun`: `start`, `recover`, `verify`, `pending`, `answer`, `answer_together`, `cancel`, `begin_dispatch`, `take_withdrawn` |
| `artifact.blood` | `DurableProgram.from_artifact`: a program of any number of modules, compiled and pinned by the SHA-256 of its artifact |
| `id.blood` | Run, task and operation IDs, and the `Correlation` an answer must name: `order-1/0/2@` and the digest of the exact input |
| `record.blood`, `codec.blood` | The records and their bytes: integers of any size, floats bit for bit, no code values |
| `store.blood` | The service `Store`, and `MemoryStore` for tests |
| `file.blood` | `FileJournal`, a `Store` in one file; `FileStore`, the same file as a plain value |

`src/journal/` is the same journal in JavaScript, for compiled programs and for the WebAssembly module
([docs/compiled-js.md](../../docs/compiled-js.md#durable-runs)). It writes the same bytes, so a run can move between the two. A change here needs the
same there: `python3 -I tools/check_js_journal.py` finds what they do differently (`session.blood` is its native side).

## What it guarantees

- **IDs are stable.** The same program with the same answers makes the same requests under the same IDs.
- **A request is committed before the host sees it**, and an answer is checked and committed before the program does. A stale, repeated or
  mistyped answer, or one to another input, is refused and changes nothing.
- **Replay is strict.** Recovery runs the program again on the recorded answers and dispatches nothing. At the first difference from the history
  it stops, before anything is appended. Another source, build, semantics, codec or binding is refused at once.
- **The outcome is committed before it is reported.** A finished run gives it again without executing; `verify` executes to check it.
- **One worker at a time.** An append names its position, so of two workers on one journal one is refused.

It does **not** make external effects happen exactly once. A worker can die after a provider acted and before the answer is committed. Nor does it
have timers, leases, quotas or compaction: replay takes longer as the history grows. A `bracket` release that was not reached when a worker was lost
runs only once a replacement resumes the run.

## What the host must do

1. Call `begin_dispatch` before a request leaves the process, and send the operation's ID along as the idempotency key.
2. When recovery reports `MaybeDelivered`, ask the provider about that ID before sending again. If it cannot say, hold the run.
3. Give each binding its true class. An observation may be asked again; a wait goes on under the same correlation; a command may not be repeated blindly.
4. Check who sends an answer. The correlation says what it answers, not who may answer.
5. After a failed append, drop the run and recover from the store.
6. Keep credentials out of arguments and answers: they are in the journal.
7. Retract what was already sent of an operation the run withdraws (`take_withdrawn`).
8. Change a binding's version, or the build, when its behaviour changes, and keep the old worker for runs that are under way.

A host that [traces](../../docs/tracing.md) its runs loads the program with `traced` and reads `take_events` after every call.

## The stores

`Store` is a service with two operations, `records` and `append(index, record)`. A host can bring its own as a layer; `append` may return only
once the record is durable, and only if `index` is the current length.

    provide { journal.FileJournal("run.journal") } {
        let run = journal.DurableRun.recover(program, bindings)?
        ...
    }

`FileJournal` holds the file and its lock as long as the `provide` and frees both at its end. It syncs every append. Opening cuts off what an
interrupted append left (`Repaired.cut()` says how many bytes) and refuses a file damaged anywhere else. A host that keeps a ledger of its own uses
`FileStore.open`, `append`, `records` and `close` directly.

## Try it

`telos workflow` runs any program on this journal, with timers, messages and answers from the command line
([its guide](../../docs/cli.md#workflows)). The two workers below are hosts of their own, each for one program.

`mise run example:journal DIR` and `mise run example:release DIR` build and run the two workers. By hand, from `blood/`:

    blood build telos.recover.main -o out/telos-recover
    blood build telos.release.main -o out/telos-release

**An order** ([cli/recover.blood](../cli/recover.blood), [order.telos](../../examples/journal/order.telos)). Each command is one worker on
`$D/order.journal`; `$D/provider.ledger` is the pretend payment provider.

    D=$(mktemp -d)
    out/telos-recover $D                                  # asks for a quote, then waits for an approval
    out/telos-recover $D --approve ada --crash-in-charge  # charges, and aborts before the receipt is journaled
    out/telos-recover $D                                  # finds the charge in the ledger; does not charge again
    out/telos-recover $D                                  # a finished run gives its outcome

`--decline` makes the provider decline the charge.

**A release** ([cli/release.blood](../cli/release.blood), [release.telos](../../examples/journal/release.telos)) needs a scan and, within five
minutes, a review. Each command is one worker on the files `release.journal`, `timer` and `registry` in `$D`.

    D=$(mktemp -d)
    out/telos-release $D start release-42 web@abc123
    SCAN=$(out/telos-release $D poll | awk '/pass\/fail/ {print $NF}')
    REVIEW=$(out/telos-release $D poll | awk '/approve\/deny/ {print $NF}')
    out/telos-release $D pass $SCAN
    out/telos-release $D approve $REVIEW --crash-after-publish  # exits with 75 after the registry has it
    out/telos-release $D poll                                   # reconciles: finished Ok("receipt-release-42/0/0")
    out/telos-release $D verify                                 # the same, by executing the whole journal

Other ways to go, each in a new folder: approve first; `deny $REVIEW`; `fail $SCAN`; `cancel` with either key; or `poll` after the deadline, which gives
`Err(Expired)`. When the deadline has passed it wins over a reply that comes with the same command.

Set `TELOS_BUILD_ID` to pin the runs to a build of your own. The worker reads it when it starts, so set it for every command of a run.

## Tests

    blood test journal
    blood build telos.journal_store.main -o out/journal-store && python3 -I tools/test_journal_file.py

The script opens tens of thousands of damaged files, and kills workers in the middle of an append.
Where it differs from the Rust on purpose is in `differences/journal-*.md`.

## Crashes and two workers, checked against a model

`crash_model_tests.blood` says what §10.3 asks of a durable run, as a model for Blood's own
[`verify`](https://github.com/anomalyco/blood/tree/v0.0.20/pkg/verify). `crash_programs_tests.blood` says what six small programs do, as
tables written by hand from the spec. Neither calls the journal, the runtime or the checker. `crash_tests.blood` then holds the real
`DurableRun` to them.

    blood test journal -k worker                                                      # about 15 s on 4 cores
    blood test journal/crash_tests.blood -k "one finished journal" --seeds 8:216      # the rest of the deep search
    python3 -I tools/seeded_bugs.py journal

**The model.** Its state is the journal, the dispatches that really left, and for each worker what it read, what it knows of and which call
it is in. One action is one append. So a worker can be lost, and another can start, recover, answer or cancel, between any two appends of an
answer, a recovery or a start. An append that fails may be durable or not.

**What is compared**, after every action:

- the next record, byte for byte: the same answers write the same bytes, whoever was lost on the way
- what the worker tells its host: the outcome, or each pending operation in order, how often its dispatch is on record, whether it was
  recovered, and what was withdrawn
- of two workers at one place in the journal one append goes in. The other worker gets `Conflict`, then `Poisoned` for every call, and adds nothing
- the same after a failed append
- every stale, foreign, repeated or mistyped answer, cancellation, dispatch and batch is refused and changes nothing
- `recover` and `verify` on every journal that can come about: they give the place the model says, `recover` adds only what the lost worker
  still had to, and `verify` adds nothing

The model itself is checked for what the tables don't say: a dispatch is on record before it leaves, an operation is asked and settled once, the
outcome is the last record, and every run ends, whoever is lost.

**How it decides.** The real code can't stand still inside an append while another worker moves. But a worker touches the world only through
`Store`, as its type says (`needs { Store }`), so what it does depends only on the records it read, its host's calls and what its appends
answered. The test plays each such life once with the real code and keeps the result. At each append where the model has a rival or a loss, it
plays the life again with a store that lets the rival's record in first, or fails.

**What is tried.** These are all the states within the limits, so for these programs and limits it's a proof, and for nothing larger.
A life is one run of the real code; a harm is one with an append that goes wrong.

| Program | Workers | Losses | Dispatches | Cancellations | States | Lives | Harms | Journals |
|---|---|---|---|---|---|---|---|---|
| `report`: the program of §10.1, with an observation, a wait, a command and two declared errors | 1 | 2 | 1 | 2 | 1,723 | 240 | 750 | 59 |
| `retry`: the same request twice, then an error | 1 | 2 | 1 | 2 | 818 | 115 | 340 | 34 |
| `bracket`: an acquire and a release that ask the host and can't be cancelled | 1 | 2 | 1 | 2 | 6,980 | 1,063 | 2,978 | 190 |
| `choice`: two alternatives of one `Wait` | 1 | 2 | 1 | 2 | 1,357 | 152 | 640 | 59 |
| `race`: two tasks, one of which can fail | 1 | 2 | 1 | 2 | 8,171 | 1,084 | 3,692 | 262 |
| `release`: a failing task cancels one inside a `bracket` | 1 | 1 | 1 | 2 | 23,434 | 7,685 | 2,300 | 1,150 |
| `report`, `retry`, `bracket`, `choice` | 1 | 1 | 2 | 2 | 15,697 | 4,611 | 1,710 | 855 |
| `retry` | 2 | 1 | 1 | 1 | 30,625 | 115 | 680 | 34 |
| `report` | 2 | 0 | 1 | 1 | 20,706 | 240 | 750 | 59 |
| `choice` | 2 | 0 | 1 | 1 | 16,218 | 152 | 640 | 59 |
| `bracket` | 2 | 0 | 0 | 1 | 6,434 | 110 | 322 | 27 |
| `race` | 2 | 0 | 0 | 1 | 20,654 | 212 | 734 | 62 |
| `release` | 2 | 0 | 0 | 1 | 54,564 | 543 | 1,664 | 106 |

The model alone is also tried for `report` with two workers, one loss, one dispatch and one cancellation: 93,313 states.

A worker that falls behind can be replaced as often as it's fenced; only losses are limited. Every rule of the six tables is used.

**Deeper.** All six programs with two workers, one loss, one dispatch and one cancellation have 3,941,514 states. A seed takes one of the 342
journals that a run can finish with and tries every way there. Each state is on the way to one of them, so seeds 0 to 341 are all of it.
`blood test` runs the first eight, the shortest. All 342 passed on 24 December 2026, in about ten minutes on three cores.

**The lock** (`lock_tests.blood`). Two `FileStore`s on one file in memory open, append, append at a wrong place, close and die in every order,
while the file is deleted or replaced: all 20,217 sequences of up to 6 steps. Then up to 3 such steps go between any two file operations of an
open: 2,916 runs. Never do both have one file open, and a worker that opened a file knows every record in it. When the file is deleted after
the lock is granted, the open may fail with "cannot sync directory", which is safe. `MemFs` ties a lock to an open file, as `flock` does, but both workers
are in one process here. Only `tools/test_journal_file.py` has processes that are killed inside a write, the kernel's lock and its release
when a process dies, and two processes that race for it.

**What isn't covered.**

- Batches of three answers, more than two workers, an empty batch, `take_withdrawn` called late, and stores that break their contract
  (the last is what `file_tests.blood` is for).
- What a host does with "maybe delivered". The model shows that the count is right, so it can know. It can't make it ask.

**Known.** `verify` gives the outcome of a journal that only lacks its last record, as if it were there. It adds nothing.

**Seeded bugs.** `seeded/` holds 8 small bugs in `run.blood` and `file.blood`, among them a worker that appends wherever the journal ends,
one that goes on after a refused append, and an outcome reported before its record. The tests find all of them.
