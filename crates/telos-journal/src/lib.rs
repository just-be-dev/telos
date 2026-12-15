//! A durable Telos host (spec §10.1–10.5, audit decision P5): journals the host
//! operations of a run so that it survives worker loss, by deterministic replay on
//! the checked [`telos`] façade. The language core is unchanged: no source syntax,
//! no runtime hooks; this crate only drives [`telos::Execution`]s.
//!
//! ```
//! use telos::HostValue;
//! use telos_core::Source;
//! use telos_journal::{Binding, DurableProgram, DurableRun, MemoryStore, OperationClass, RunId, Status};
//!
//! let source = Source::new("ask.telos", "effect Ask =\n    | Name(prompt: String) -> String\n\nfn main() -> String requires Ask {\n    Ask.Name(\"who?\")\n}\n").unwrap();
//! let program = DurableProgram::load(&source).unwrap();
//! let bindings = [Binding::new("Ask", "v1", OperationClass::Wait)];
//! let store = MemoryStore::new();
//! let run = RunId::new("r1").unwrap();
//! let (live, status) = DurableRun::start(&program, store.clone(), run, "main", &[], &bindings).unwrap();
//! let Status::Waiting(op) = status else { unreachable!() };
//! assert_eq!(op.correlation.op.to_string(), "r1/0/0");
//! drop(live); // the worker is lost while waiting
//!
//! let (mut again, status) = DurableRun::recover(&program, store, &bindings).unwrap();
//! let Status::Waiting(same) = status else { unreachable!() };
//! assert!(same.recovered && same.correlation == op.correlation);
//! let done = again.answer(&same.correlation, &HostValue::string("Ada")).unwrap();
//! assert_eq!(done, Status::Finished(telos_journal::Outcome::Done(HostValue::string("Ada"))));
//! ```
//!
//! # The journal
//!
//! A run's journal ([`Store`]) is append-only: a header that pins the run ID, the
//! program (SHA-256 of the exact source), the semantics version, the implementation
//! build, the codec version, the entry, its arguments and every effect binding with
//! its version and [`OperationClass`]; then the run's events in the order they
//! happened; and finally a terminal outcome. Per host operation there is a request
//! record (its [`OpId`], effect, operation, binding version, canonical input digest
//! and arguments), zero or more dispatch markers, and one outcome: an answer, a place
//! in a batch of answers delivered together (which also records the operations whose
//! answers were delivered: the winners of a choice), a cancellation, or a withdrawal
//! (the runtime cancelled its task, or another alternative of its choice won). Once a
//! program forks tasks (§9) several operations are pending at once and their records
//! interleave. The header names the journal [`FORMAT`]; another format is a
//! [`JournalError::Version`]. Values use the canonical [`codec`]: exact
//! (unbounded `Int`s, bit-exact `Float`s, nested `Result`s with their nominal error
//! identities) and refusing code values. [`FileStore`] keeps a journal in one file.
//!
//! # Guarantees
//!
//! - **Deterministic operation IDs.** Each operation is `run/task/seq`: the run, the
//!   task path (`0` is the root, `0.1` its second child, from deterministic fork
//!   order) and the task's operation number. Re-executing the same program with the same
//!   answers yields the same IDs, requests and result. Repeated calls from one source
//!   line, and a script-level retry, get new numbers.
//! - **Append before exposure.** A request is committed before [`DurableRun::start`],
//!   [`DurableRun::recover`] or [`DurableRun::answer`] return it to the host, so a host
//!   can only act on an operation that recovery will find.
//! - **Answer durability.** An answer is type-checked, then committed, then delivered;
//!   no script work depends on an answer that is not durable. A duplicate, stale, or
//!   wrong-input answer (its [`Correlation`] names the op ID *and* the input digest) is
//!   refused without effect; a refused answer leaves the operation pending.
//! - **Strict replay.** Recovery re-executes the program and compares every operation it
//!   produces with history: ID, effect, operation, binding version and input digest.
//!   Recorded outcomes are fed back without dispatch, at the same points and in the
//!   same order, so the scheduler makes the same decisions; a batch must deliver to the
//!   same winners and the runtime must withdraw the same operations. The first difference, an extra
//!   or missing record, or a different terminal outcome stops with
//!   [`JournalError::Divergence`] before anything is dispatched or appended. A
//!   different source, semantics, build, codec or binding set stops earlier with
//!   [`JournalError::Version`]; there is no implicit migration.
//! - **Terminal outcomes** are committed before they are reported; recovering a
//!   finished run returns the committed outcome without executing
//!   ([`DurableRun::verify`] re-executes it to check).
//! - **Fencing.** Appends are conditional on the journal length, so of two workers
//!   racing on one journal exactly one commits each step; the loser gets
//!   [`StoreError::Conflict`] and is poisoned. [`FileStore`] also holds an OS lock.
//! - **Nothing process-local is durable.** [`telos::Token`]s, closures and handlers are
//!   never written; a request or result holding code is refused
//!   ([`JournalError::NotDurable`]). Locals, closures, handler installations and
//!   suspended control are rebuilt by execution.
//!
//! # What is not guaranteed
//!
//! **Not exactly-once external effects.** A worker can crash after a provider acted and
//! before its outcome was committed. Recovery then reports the operation pending with
//! [`Delivery::MaybeDelivered`]; whether it happened is for the host to find out
//! (§10.3). The journal guarantees at most one *committed* outcome per operation and
//! that replay never re-dispatches an operation that has one.
//!
//! # Host obligations
//!
//! 1. Use the same program text, build ([`DurableProgram::with_implementation`]) and
//!    bindings to recover; bump a binding's version when its behaviour changes.
//! 2. Call [`DurableRun::begin_dispatch`] before an operation can leave the process, and
//!    send its [`OpId`] as the idempotency key where the provider supports one.
//! 3. On a recovered pending operation: with [`Delivery::NotStarted`] it may be
//!    dispatched; with [`Delivery::MaybeDelivered`] a [`OperationClass::Command`] must be
//!    reconciled (query the provider by ID, redeliver with the same key, or hold the
//!    run), never treated as a fresh retryable failure. Waits reattach under the same
//!    [`Correlation`]; observations may be asked again.
//! 4. Deliver external events with their [`Correlation`] (op ID and input digest), so an
//!    approval binds to the exact text it approves.
//! 5. Run nothing nondeterministic outside operations, keep credentials out of
//!    arguments and answers (they are journaled), and deduplicate logs or metrics a
//!    script emits again during replay.
//! 6. Use a store whose `append` is durable before it returns and conditional on the
//!    length ([`Store`]); give each run its own journal.
//! 7. A crash runs no cleanup (§10.4): a lost worker's scopes stay open until recovery
//!    completes or cancels the run.
//!
//! # Limits of this version
//!
//! No timers, leases, quotas, checkpoints or compaction; full replay on every
//! recovery. With tasks, a withdrawn operation already dispatched is the host's to
//! retract (the journal records the withdrawal, [`DurableRun::take_withdrawn`]); an
//! operation a recovering worker finds withdrawn in history is not reported again.

#![forbid(unsafe_code)]

pub mod codec;
mod id;
mod record;
mod run;
mod sha256;
mod store;

pub use codec::{CODEC_VERSION, CodecError};
pub use id::{Correlation, Digest, OpId, RunId, TaskPath};
pub use record::{Binding, FORMAT, OperationClass, Outcome, ProgramVersion};
pub use run::{
    Delivery, DurableProgram, DurableRun, JournalError, PendingOperation, SEMANTICS_VERSION, Status,
};
#[cfg(not(target_arch = "wasm32"))]
pub use store::FileStore;
pub use store::{MemoryStore, Store, StoreError};
