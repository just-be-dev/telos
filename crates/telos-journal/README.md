# telos-journal

If a worker dies, a replacement can replay the run using the journal of host
operations. `telos-journal` records those operations through the checked
`telos` API. Replay is deterministic and needs no changes to the language or
runtime (spec §10.1–10.5, audit decision P5).

Replay **doesn't guarantee exactly-once external effects**. Read the crate
docs (`src/lib.rs`; `cargo doc -p telos-journal --open`) for the guarantees
and what your host must do.

| Piece | What it does |
| --- | --- |
| `DurableProgram` | Loads through the checker gate and pins the run to the SHA-256 of the source, the semantics version, the build and the codec version. |
| `DurableRun::start` | Commits a header (run, pins, entry, arguments, effect bindings with versions and classes), then runs to the first host operation. |
| Operation IDs | `run/task/seq` (`order-7/0/2`); the same program and answers give the same IDs. |
| Requests | Committed before the host sees them, with a canonical input digest. |
| `answer` / `cancel` | Take a `Correlation` (`op@input-digest`), check the answer's type, commit it, then continue. Stale, duplicate and wrong-input answers are refused. |
| Tasks | Once a program forks (§9), `pending()` lists every pending operation (`order-7/0.1/0` is task `0.1`'s first); answer them in any order. `answer_together` commits a batch with its winners (§9.5.2); `take_withdrawn` lists operations the runtime withdrew (fail-fast, a lost choice, cancellation), each committed. |
| `begin_dispatch` | Marks that an operation may leave the process; recovery then reports it `MaybeDelivered` for reconciliation. |
| `DurableRun::recover` | Checks the pins, re-executes with recorded answers (no dispatch) and stops on the first divergence; returns the pending operation or the committed outcome. |
| `DurableRun::verify` | Re-executes a whole journal read-only and checks every record and the outcome. |
| `MemoryStore`, `FileStore` | Conditional (compare-and-append) stores; the file store `fsync`s each append, holds an OS lock and cuts an interrupted final append on open. |
| `codec` | Exact, canonical value encoding: unbounded `Int`, bit-exact `Float`, nominal variants, records; code values are refused. |

Not yet: timers and deadlines, leases, quotas, checkpoints and compaction, `bracket`
cleanup across worker loss.

## Trying recovery by hand

`examples/recover.rs` is a worker you can kill, for `examples/order.telos` (an order
with a record argument, a tagged-union quote, an approval wait, and a charge whose
decline becomes `PaymentFailed caused_by Declined`). Each invocation is one worker on
`DIR/order.journal`; a pretend provider in `DIR/provider.ledger` deduplicates charges by
operation ID:

```sh
D=$(mktemp -d)
cargo run -p telos-journal --example recover -- $D                 # quotes, then waits for approval
cargo run -p telos-journal --example recover -- $D --approve ada --crash-in-charge
                                                                    # approves, charges, aborts before the receipt is journaled
cargo run -p telos-journal --example recover -- $D                 # recovers: charge is MaybeDelivered, reconciled
                                                                    # from the ledger by op ID, not charged again
cargo run -p telos-journal --example recover -- $D                 # a finished run recovers to its committed outcome
```

Add `--decline` to the charging worker to see the declared error come back. The worker
replays the journal without asking any provider again; only the pending operation is
served. The practical rules it follows: call `begin_dispatch` before a command leaves
the process and send the op ID as the idempotency key; on `MaybeDelivered`, ask the
provider about that ID before dispatching again; a wait is reattached under the same
`Correlation`; an observation may be asked again.

Tests: `cargo test -p telos-journal`. `tests/durability.rs` runs the pending
extension examples `durability/replay` and `durability/collection-independence`,
crash windows between every pair of commits, torn file appends at every byte, and
worker processes aborted mid-run and recovered in the test process, and a journal
written without collection recovered by a worker that collects at every safe point
(`DurableProgram::with_limits`; the collection policy is not pinned).
`tests/tasks.rs` covers runs with tasks: task-path IDs, every completion order
verifying, recovery without re-asking, stale and late answers, fail-fast withdrawals
and cleanup, cancellation, choices (winner, batch, loss mid-choice) and actors.
`tests/typed_recovery.rs` does the same on `examples/order.telos` with typed payloads:
record arguments, union, `Option` and `Result` answers with declared errors, a
`caused_by` failure, refused ill-typed answers on a recovered run, and `verify` of the
finished file.
