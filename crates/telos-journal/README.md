# telos-journal

If a worker dies, a replacement can replay the run using the journal of host
operations. `telos-journal` records those operations through the checked
`telos` API. Replay is deterministic and needs no changes to the language or
runtime (spec §10.1–10.5, P5).

Replay **doesn't guarantee exactly-once external effects**. Read the crate
docs (`src/lib.rs`; `mise run docs:rust --open`) for the guarantees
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
mise run example:journal $D                 # quotes, then waits for approval
mise run example:journal $D --approve ada --crash-in-charge
                                             # approves, charges, aborts before the receipt is journaled
mise run example:journal $D                 # recovers: charge is MaybeDelivered, reconciled
                                             # from the ledger by op ID, not charged again
mise run example:journal $D                 # a finished run recovers to its committed outcome
```

Add `--decline` to the charging worker to see the declared error come back. The worker
replays the journal without asking any provider again; only the pending operation is
served. The practical rules it follows: call `begin_dispatch` before a command leaves
the process and send the op ID as the idempotency key; on `MaybeDelivered`, ask the
provider about that ID before dispatching again; a wait is reattached under the same
`Correlation`; an observation may be asked again.

Tests: `mise run test:rust -p telos-journal`. `tests/durability.rs` runs the pending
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

## Durable release

[release.telos](examples/release.telos) starts a scan and a human review in
the same `Task.scope`. The review races an inbox against a five-minute timer
with `Wait.Choose`. Both tasks must succeed before publication. A failed
scan, denial or timeout cancels outstanding sibling work.

[release.rs](examples/release.rs) runs one worker per invocation. Try this
from the repository root. Each command can run in a fresh process.

```sh
D=$(mktemp -d)
mise run example:release "$D" start release-42 web@abc123
# Copy the final field from each pending request.
SCAN=$(mise run example:release "$D" poll | awk '/pass\/fail/ {print $NF}')
REVIEW=$(mise run example:release "$D" poll | awk '/approve\/deny/ {print $NF}')
mise run example:release "$D" pass "$SCAN"
mise run example:release "$D" approve "$REVIEW" --crash-after-publish
# The previous command deliberately exits with code 75 after the registry write.
mise run example:release "$D" poll
mise run example:release "$D" verify
```

The last two commands should both report `Ok("receipt-release-42/0/0")`.
The recovering worker finds the publication in the registry by operation ID.
`verify` replays the entire journal, including the outcome, without dispatch.
Try a new directory and run ID for each variation.

- Send `approve "$REVIEW"` first. This withdraws the timer. A later scan
  result can still complete the release.
- Try `deny "$REVIEW"`, `fail "$SCAN"` or `cancel "$SCAN"`. The first two
  return declared errors. Cancellation ends the run as `Cancelled`. A stale
  reply or a key for another operation cannot change the outcome.
- Leave the review unanswered and `poll` after the printed deadline to see
  `Err(Expired)`. Run `mise run test:rust -p telos-journal --example release`
  for [clock-controlled tests](examples/release/tests.rs) without sleeping.

### What survives a restart

- **Telos** schedules the tasks, selects the winning wait and withdraws
  losing requests. **The journal** records IDs, inputs, answers, withdrawals
  and the terminal outcome in `release.journal`. Recovery reconstructs an
  unfinished run by replay. A process exit leaves the run recoverable.
- **The host** records the absolute Unix deadline in `timer` before showing
  the approval. Each invocation checks it before processing a reply. At the
  deadline the timer wins. A production host needs a clock and a scheduler
  to wake workers. This example only advances when invoked.
- The CLI stands in for the scanner and reviewer. Each correlation includes
  the run, task, operation and digest of the exact request, including the
  artifact. Use immutable artifact IDs and authenticate real senders separately.
  The host must retract or reconcile any external work already sent on withdrawal.
- The offline `registry` file models a provider with one conditional write
  per release and authoritative lookup. Keep all three files together.
  The worker marks dispatch before publishing. After a crash a real provider
  must support lookup or safe redelivery under the same idempotency key.
  Hold ambiguous writes for reconciliation. A single journal outcome alone
  cannot guarantee exactly-once external effects.
- Recovery checks the source, journal format, semantics, codec, build and
  binding versions. Supply a unique `TELOS_BUILD_ID` at compile time for a
  real build (the demo uses `release-demo-v1`). Keep the old worker for
  existing runs when upgrading. There is no automatic migration, VM snapshot
  or history compaction. Replay cost grows with the history.

See [spec §10.1–10.5](../../spec/10a-embedding-contract.md) for the proposed
durable host contract.
