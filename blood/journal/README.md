# The journal in Blood

If a worker dies, a replacement continues the run from the journal of its host operations. This is telos-journal
([crates/telos-journal](../../crates/telos-journal/README.md)) in Blood, over `embed/`. The journals are the same, byte for byte: a run that Rust
started can go on here, and back.

| File | What it holds |
|---|---|
| `run.blood` | `DurableProgram` (`load`, pinned by the SHA-256 of its source and by the build) and `DurableRun`: `start`, `recover`, `verify`, `pending`, `answer`, `answer_together`, `cancel`, `begin_dispatch`, `take_withdrawn` |
| `id.blood` | Run, task and operation IDs, and the `Correlation` an answer must name: `order-1/0/2@` and the digest of the exact input |
| `record.blood`, `codec.blood` | The records and their bytes: integers of any size, floats bit for bit, no code values |
| `store.blood` | The service `Store`, and `MemoryStore` for tests |
| `file.blood` | `FileJournal`, a `Store` in one file; `FileStore`, the same file as a plain value |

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

From `blood/`:

    blood build telos.recover.main -o out/telos-recover
    blood build telos.release.main -o out/telos-release

**An order** ([cli/recover.blood](../cli/recover.blood), [order.telos](../../crates/telos-journal/examples/order.telos)). Each command is one worker on
`$D/order.journal`; `$D/provider.ledger` is the pretend payment provider.

    D=$(mktemp -d)
    out/telos-recover $D                                  # asks for a quote, then waits for an approval
    out/telos-recover $D --approve ada --crash-in-charge  # charges, and aborts before the receipt is journaled
    out/telos-recover $D                                  # finds the charge in the ledger; does not charge again
    out/telos-recover $D                                  # a finished run gives its outcome

`--decline` makes the provider decline the charge.

**A release** ([cli/release.blood](../cli/release.blood), [release.telos](../../crates/telos-journal/examples/release.telos)) needs a scan and, within five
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

Set `TELOS_BUILD_ID` to pin the runs to a build of your own. The Blood worker reads it when it starts, so set it for every command of a run; the Rust one
has it compiled in.

## Tests and comparisons with Rust

    blood test journal

| Script | Compares |
|---|---|
| `tools/parity_journal_codec.py` | The bytes of values, records and IDs, and what is said of damaged ones |
| `tools/parity_journal_store.py scan`, `kill` | What opening a damaged file gives; killed workers and races for the lock |
| `tools/parity_journal.py` | Every step of random runs, recovery from every prefix, damaged histories; with `--workers`, killed workers that take turns |
| `tools/parity_journal_examples.py` | The two examples: output, exit status and files, with Rust and Blood taking turns on one folder |

Each says at its top what to build first. The differences made on purpose are in `differences/journal-*.md`.
