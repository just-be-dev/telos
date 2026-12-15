# telos-journal

A durable host for Telos (spec §10.1–10.5, audit decision P5). It drives the checked
`telos` façade and journals every host operation, so a run survives the loss of its
worker by deterministic replay. It changes nothing in the language or the runtime.

The guarantees, what is **not** guaranteed (exactly-once external effects) and the
host's obligations are in the crate documentation (`src/lib.rs`; `cargo doc -p
telos-journal --open`). In short:

| Piece | What it does |
| --- | --- |
| `DurableProgram` | Loads through the checker gate and pins the run to the SHA-256 of the source, the semantics version, the build and the codec version. |
| `DurableRun::start` | Commits a header (run, pins, entry, arguments, effect bindings with versions and classes), then runs to the first host operation. |
| Operation IDs | `run/task/seq` (`order-7/0/2`); the same program and answers give the same IDs. |
| Requests | Committed before the host sees them, with a canonical input digest. |
| `answer` / `cancel` | Take a `Correlation` (`op@input-digest`), check the answer's type, commit it, then continue. Stale, duplicate and wrong-input answers are refused. |
| `begin_dispatch` | Marks that an operation may leave the process; recovery then reports it `MaybeDelivered` for reconciliation. |
| `DurableRun::recover` | Checks the pins, re-executes with recorded answers (no dispatch) and stops on the first divergence; returns the pending operation or the committed outcome. |
| `DurableRun::verify` | Re-executes a whole journal read-only and checks every record and the outcome. |
| `MemoryStore`, `FileStore` | Conditional (compare-and-append) stores; the file store `fsync`s each append, holds an OS lock and cuts an interrupted final append on open. |
| `codec` | Exact, canonical value encoding: unbounded `Int`, bit-exact `Float`, nominal variants, records; code values are refused. |

Not yet: concurrent tasks (every ID is on the root task `0`), timers and deadlines,
leases, quotas, checkpoints and compaction, `bracket` cleanup across worker loss.

Tests: `cargo test -p telos-journal`. `tests/durability.rs` runs the pending
extension examples `durability/replay` and `durability/collection-independence`,
crash windows between every pair of commits, torn file appends at every byte, and
worker processes aborted mid-run and recovered in the test process.
