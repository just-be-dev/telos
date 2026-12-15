//! Durable runs: start, strict replay, recovery, answers and cancellation.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use telos::{CallError, Execution, HostValue, Limits, State, Token};
use telos_core::Source;

use crate::codec::{CODEC_VERSION, CodecError, encode_value};
use crate::id::{Correlation, Digest, OpId, RunId, TaskPath};
use crate::record::{
    Binding, FORMAT, Header, OperationClass, Outcome, ProgramVersion, Record, RequestRecord,
    input_digest,
};
use crate::store::{Store, StoreError};

/// The semantics version a [`DurableProgram`] pins by default. The Rust implementation
/// has no released semantics yet, so hosts should also pin the build
/// ([`DurableProgram::with_implementation`]).
pub const SEMANTICS_VERSION: &str = "telos-rust-pre-1";

/// A checked program and the version a journal pins it to.
#[derive(Clone, Debug)]
pub struct DurableProgram {
    program: telos::Program,
    version: ProgramVersion,
    limits: Limits,
}

impl DurableProgram {
    /// Load `source` through the checker gate ([`telos::load`]) and pin it by the
    /// SHA-256 of its exact text.
    ///
    /// # Errors
    ///
    /// The [`telos::LoadError`] of a program that does not load.
    pub fn load(source: &Source) -> Result<Self, telos::LoadError> {
        let program = telos::load(source)?;
        Ok(Self {
            program,
            version: ProgramVersion {
                source: Digest::of(source.text().as_bytes()),
                semantics: SEMANTICS_VERSION.to_owned(),
                implementation: format!("telos-journal {}", env!("CARGO_PKG_VERSION")),
                codec: CODEC_VERSION,
            },
            limits: Limits::default(),
        })
    }

    /// Pin the implementation build as well (a commit or release ID). A journal written
    /// under one build only replays under the same one.
    #[must_use]
    pub fn with_implementation(mut self, build: &str) -> Self {
        self.version.implementation = build.to_owned();
        self
    }

    /// Run executions with the runtime's `limits` (frames, scopes, collection
    /// policy). Not pinned: the collection policy is not observable (spec 12.2), so
    /// a journal written under one policy replays under another.
    #[must_use]
    pub const fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The pin recorded in journals of this program.
    #[must_use]
    pub const fn version(&self) -> &ProgramVersion {
        &self.version
    }

    /// The checked program.
    #[must_use]
    pub const fn program(&self) -> &telos::Program {
        &self.program
    }
}

/// Why a durable operation was refused or a journal could not be used.
#[derive(Debug)]
pub enum JournalError {
    /// The store failed; [`StoreError::Conflict`] means another worker advanced the
    /// journal and this one is fenced.
    Store(StoreError),
    /// A record could not be decoded, or a value has no durable encoding.
    Codec(CodecError),
    /// The façade refused the run (missing entry, bad arguments, missing capability).
    Start(CallError),
    /// The journal was written for another program, semantics, build, codec or run.
    Version {
        /// What differs.
        field: &'static str,
        /// The journal's value.
        recorded: String,
        /// The current value.
        current: String,
    },
    /// Re-execution asked for something other than the history records. Nothing was
    /// dispatched or appended.
    Divergence {
        /// The record number where they part.
        record: u64,
        /// The committed record (or `end of history`).
        recorded: String,
        /// What re-execution produced.
        replayed: String,
    },
    /// A request, answer or result holds a value with no durable form (a closure).
    NotDurable(String),
    /// An answer or cancellation named an operation that is not pending: stale,
    /// duplicate, from another run, or for a different input.
    Stale(String),
    /// The answer does not fit the operation's declared answer type; the operation
    /// stays pending.
    Refused(CallError),
    /// [`DurableRun::start`] on a journal that already has records, or recovery of an
    /// empty one.
    Journal(String),
    /// An append failed after the runtime moved on; recover from the store.
    Poisoned,
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(e) => write!(f, "journal store: {e}"),
            Self::Codec(e) => write!(f, "{e}"),
            Self::Start(e) => write!(f, "cannot start: {e:?}"),
            Self::Version { field, recorded, current } => write!(
                f,
                "journal pins {field} {recorded}, but this host runs {current}; \
                 continue with the original version or migrate explicitly"
            ),
            Self::Divergence { record, recorded, replayed } => write!(
                f,
                "replay diverged at record {record}: history has {recorded}, \
                 re-execution produced {replayed}; nothing was dispatched"
            ),
            Self::NotDurable(m) | Self::Stale(m) | Self::Journal(m) => f.write_str(m),
            Self::Refused(e) => write!(f, "answer refused: {e:?}"),
            Self::Poisoned => f.write_str(
                "a journal append failed after the runtime advanced; recover from the store",
            ),
        }
    }
}

impl std::error::Error for JournalError {}

impl From<StoreError> for JournalError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

impl From<CodecError> for JournalError {
    fn from(e: CodecError) -> Self {
        Self::Codec(e)
    }
}

/// Whether a pending operation may already have reached the outside world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// No dispatch was recorded: if the host keeps its obligation to call
    /// [`DurableRun::begin_dispatch`] before sending, nothing was sent.
    NotStarted,
    /// A dispatch was recorded (this many times) and no outcome: it may or may not
    /// have taken effect. Ask the provider by operation ID, redeliver with the same ID
    /// as the idempotency key, or hold the run for reconciliation (§10.3).
    MaybeDelivered(u64),
}

/// The operation a durable run waits on.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingOperation {
    /// The durable key an answer must carry.
    pub correlation: Correlation,
    /// The effect.
    pub effect: String,
    /// The operation.
    pub operation: String,
    /// The arguments, exactly as committed.
    pub args: Vec<HostValue>,
    /// The binding it was issued under.
    pub binding: Binding,
    /// Whether it may already have been delivered.
    pub delivery: Delivery,
    /// Whether this worker found it in history (recovery) rather than issuing it.
    pub recovered: bool,
}

/// Where a durable run stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Waiting on the host: this is the oldest pending operation (in issue order).
    /// Once the program forks tasks (§9) several may be pending at once; all of them
    /// are in [`DurableRun::pending`], and any may be answered.
    Waiting(PendingOperation),
    /// Ended; the outcome is committed.
    Finished(Outcome),
}

/// A run whose host operations are journaled. See the crate documentation for the
/// guarantees and the host's obligations.
pub struct DurableRun<S: Store> {
    store: S,
    header: Header,
    execution: Option<Execution>,
    /// Committed records.
    committed: u64,
    /// Each task's next operation number.
    seqs: BTreeMap<TaskPath, u64>,
    /// The pending operations, in issue order, with the execution's tokens.
    pending: Vec<(Token, PendingOperation)>,
    /// Operations this worker withdrew and committed as withdrawn, not yet taken by
    /// the host.
    withdrawn: Vec<PendingOperation>,
    status: Status,
    poisoned: bool,
    /// Verification mode: replay must account for every record and nothing is appended.
    read_only: bool,
    /// Heap collections of executions this run has ended.
    collections: u64,
}

impl<S: Store> fmt::Debug for DurableRun<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DurableRun")
            .field("run", &self.header.run)
            .field("committed", &self.committed)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

/// The history left to replay, with the number of the next record.
struct Replay {
    records: VecDeque<Record>,
    next: u64,
}

impl Replay {
    fn pop(&mut self) -> Option<Record> {
        let r = self.records.pop_front()?;
        self.next += 1;
        Some(r)
    }

    fn diverge(&self, recorded: Option<&Record>, replayed: String) -> JournalError {
        JournalError::Divergence {
            // `pop` already counted the record, if any.
            record: if recorded.is_some() { self.next - 1 } else { self.next },
            recorded: recorded.map_or_else(|| "end of history".to_owned(), Record::describe),
            replayed,
        }
    }
}

impl<S: Store> DurableRun<S> {
    /// Start run `run` of `entry(args...)` on an empty journal, binding `bindings`
    /// (each granted as a capability). Commits the header, then runs to the first
    /// pending operation or the end.
    ///
    /// # Errors
    ///
    /// [`JournalError::Journal`] for a journal with records; [`JournalError::Start`]
    /// when the façade refuses; [`JournalError::NotDurable`] for arguments with code;
    /// store errors.
    pub fn start(
        program: &DurableProgram,
        mut store: S,
        run: RunId,
        entry: &str,
        args: &[HostValue],
        bindings: &[Binding],
    ) -> Result<(Self, Status), JournalError> {
        if !store.records()?.is_empty() {
            return Err(JournalError::Journal(format!(
                "journal of run {run} already has records; recover it instead"
            )));
        }
        let bindings = sorted(bindings)?;
        let execution = begin(program, entry, args, &bindings)?;
        let header = Header {
            format: FORMAT.to_owned(),
            run,
            program: program.version.clone(),
            entry: entry.to_owned(),
            args: args.to_vec(),
            bindings,
        };
        let bytes = Record::Header(header.clone()).encode().map_err(not_durable)?;
        store.append(0, &bytes)?;
        let mut this = Self::new(store, header, execution, 1, false);
        let status = this.advance(&mut Replay { records: VecDeque::new(), next: 1 }, None)?;
        Ok((this, status))
    }

    /// Recover the run in `store` on this worker: check the pins, then execute the
    /// program again, supplying recorded answers without dispatching anything, up to
    /// the first operation with no outcome (returned with `recovered` set) or the end.
    /// A journal with a terminal outcome returns it without executing.
    ///
    /// # Errors
    ///
    /// [`JournalError::Version`] when the program, build, codec or bindings differ;
    /// [`JournalError::Divergence`] when re-execution departs from history; store and
    /// codec errors.
    pub fn recover(
        program: &DurableProgram,
        store: S,
        bindings: &[Binding],
    ) -> Result<(Self, Status), JournalError> {
        Self::open(program, store, bindings, false)
    }

    /// Re-execute the whole journal, including a finished one, and check that it
    /// reproduces every record and the terminal outcome. Appends nothing; the result
    /// can still wait on a pending operation but refuses answers.
    ///
    /// # Errors
    ///
    /// As [`DurableRun::recover`].
    pub fn verify(
        program: &DurableProgram,
        store: S,
        bindings: &[Binding],
    ) -> Result<(Self, Status), JournalError> {
        Self::open(program, store, bindings, true)
    }

    fn open(
        program: &DurableProgram,
        mut store: S,
        bindings: &[Binding],
        read_only: bool,
    ) -> Result<(Self, Status), JournalError> {
        let mut records = store
            .records()?
            .iter()
            .map(|b| Record::decode(b))
            .collect::<Result<VecDeque<_>, _>>()?;
        let committed = records.len() as u64;
        let Some(Record::Header(header)) = records.pop_front() else {
            return Err(JournalError::Journal("journal has no header record".to_owned()));
        };
        if header.format != FORMAT {
            return Err(JournalError::Version {
                field: "journal format",
                recorded: header.format,
                current: FORMAT.to_owned(),
            });
        }
        check_version(&header.program, &program.version)?;
        let bindings = sorted(bindings)?;
        if bindings != header.bindings {
            let list =
                |b: &[Binding]| b.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
            return Err(JournalError::Version {
                field: "bindings",
                recorded: list(&header.bindings),
                current: list(&bindings),
            });
        }
        // §10.3: a terminal run returns its committed outcome without restarting.
        if !read_only && let Some(Record::Terminal(outcome)) = records.back() {
            let outcome = outcome.clone();
            let mut this = Self::new(store, header, None, committed, false);
            this.status = Status::Finished(outcome.clone());
            return Ok((this, Status::Finished(outcome)));
        }
        let execution = begin(program, &header.entry, &header.args, &bindings)?;
        let mut this = Self::new(store, header, execution, committed, read_only);
        let status = this.advance(&mut Replay { records, next: 1 }, None)?;
        Ok((this, status))
    }

    fn new(
        store: S,
        header: Header,
        execution: impl Into<Option<Execution>>,
        committed: u64,
        read_only: bool,
    ) -> Self {
        Self {
            store,
            header,
            execution: execution.into(),
            committed,
            seqs: BTreeMap::new(),
            pending: Vec::new(),
            withdrawn: Vec::new(),
            status: Status::Finished(Outcome::Cancelled),
            poisoned: false,
            read_only,
            collections: 0,
        }
    }

    /// Where the run stands.
    #[must_use]
    pub const fn status(&self) -> &Status {
        &self.status
    }

    /// The run's ID.
    #[must_use]
    pub const fn run(&self) -> &RunId {
        &self.header.run
    }

    /// Every pending operation, in issue order. Before the program forks this is at
    /// most the one [`Status::Waiting`] names.
    #[must_use]
    pub fn pending(&self) -> Vec<PendingOperation> {
        self.pending.iter().map(|(_, p)| p.clone()).collect()
    }

    /// Take the operations this worker withdrew since the last call, in order: the
    /// runtime cancelled their task (a sibling failed, or the run is being
    /// cancelled), or another alternative of their choice won (§9.5). Each is
    /// committed as withdrawn: stop serving it; a later answer to it is refused as
    /// stale. A recovering worker does not list withdrawals already in history.
    pub fn take_withdrawn(&mut self) -> Vec<PendingOperation> {
        std::mem::take(&mut self.withdrawn)
    }

    /// How many records are committed.
    #[must_use]
    pub const fn committed(&self) -> u64 {
        self.committed
    }

    /// How many heap collections this worker's execution of the run ran, ended or
    /// not (see [`DurableProgram::with_limits`]).
    #[must_use]
    pub fn collections(&self) -> u64 {
        self.collections + self.execution.as_ref().map_or(0, Execution::collections)
    }

    fn end_execution(&mut self) {
        if let Some(e) = self.execution.take() {
            self.collections += e.collections();
        }
    }

    /// Give the store back (e.g. to simulate a crash and recover from it).
    pub fn into_store(self) -> S {
        self.store
    }

    /// Record that the host is about to deliver the pending operation (§10.3 item 2:
    /// the intent is already committed; this marks that it may now leave the
    /// process). Returns the attempt number, from 1. Deliver with the operation ID as
    /// the provider's idempotency key where supported.
    ///
    /// # Errors
    ///
    /// [`JournalError::Stale`] when `correlation` is not pending; store errors.
    pub fn begin_dispatch(&mut self, correlation: &Correlation) -> Result<u64, JournalError> {
        self.check_writable()?;
        let i = self.pending_index(correlation)?;
        let attempt = match self.pending[i].1.delivery {
            Delivery::NotStarted => 1,
            Delivery::MaybeDelivered(n) => n + 1,
        };
        self.commit(&Record::Dispatched { op: correlation.op.clone(), attempt })?;
        self.pending[i].1.delivery = Delivery::MaybeDelivered(attempt);
        self.status = self.waiting()?;
        Ok(attempt)
    }

    /// Answer the pending operation and run to the next one or the end. The answer is
    /// checked against the operation's declared type, then committed, then delivered
    /// to the program (§10.3 item 3). A duplicate, stale or mismatched answer is
    /// refused and changes nothing (§12.1).
    ///
    /// # Errors
    ///
    /// [`JournalError::Stale`], [`JournalError::Refused`] (the operation stays
    /// pending), [`JournalError::NotDurable`], store errors ([`StoreError::Conflict`]:
    /// another worker won; this one is poisoned).
    pub fn answer(
        &mut self,
        correlation: &Correlation,
        value: &HostValue,
    ) -> Result<Status, JournalError> {
        self.check_writable()?;
        let i = self.pending_index(correlation)?;
        let token = self.pending[i].0;
        let bytes = Record::Answered { op: correlation.op.clone(), value: value.clone() }
            .encode()
            .map_err(not_durable)?;
        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
        // Validates the answer; a refused one leaves the request pending.
        execution.complete(token, value).map_err(JournalError::Refused)?;
        // The runtime consumed the token; until the answer is durable nothing may run.
        self.pending.remove(i);
        self.append(&bytes)?;
        self.advance(&mut Replay { records: VecDeque::new(), next: self.committed }, None)
    }

    /// Answer several pending operations in one scheduler check (§9.5.2 rule 2):
    /// for alternatives that became ready at the same time, such as a timer and a
    /// message observed together. Among answers to leaves of one `Wait` choice the
    /// first in the choice's depth-first order wins and the others are withdrawn
    /// ([`DurableRun::take_withdrawn`]); answers to different requests are all
    /// delivered. The batch, in the order given, and the operations it delivered
    /// are committed as one record, so replay delivers the same batch at the same
    /// point and checks that the same operations win. Every answer is checked
    /// before anything is delivered: a refused batch leaves every operation
    /// pending.
    ///
    /// # Errors
    ///
    /// As [`DurableRun::answer`], for any entry, or an operation named twice.
    pub fn answer_together(
        &mut self,
        answers: &[(Correlation, HostValue)],
    ) -> Result<Status, JournalError> {
        self.check_writable()?;
        let mut tokens = Vec::with_capacity(answers.len());
        for (c, value) in answers {
            let i = self.pending_index(c)?;
            if answers.iter().filter(|(d, _)| d.op == c.op).count() > 1 {
                return Err(JournalError::Stale(format!(
                    "{} is answered twice in one batch",
                    c.op
                )));
            }
            tokens.push((self.pending[i].0, value.clone()));
        }
        let batch: Vec<(OpId, HostValue)> =
            answers.iter().map(|(c, v)| (c.op.clone(), v.clone())).collect();
        // Check that every answer has a durable form before anything is delivered.
        Record::Together { answers: batch.clone(), delivered: Vec::new() }
            .encode()
            .map_err(not_durable)?;
        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
        let delivered = execution.complete_together(&tokens).map_err(JournalError::Refused)?;
        let delivered = self.take_delivered(&delivered);
        let bytes = Record::Together { answers: batch, delivered }.encode().map_err(not_durable)?;
        self.append(&bytes)?;
        self.advance(&mut Replay { records: VecDeque::new(), next: self.committed }, None)
    }

    /// Cancel the run at a pending operation: the cancellation is committed, then
    /// the program unwinds (every task, with tasks; their other pending operations
    /// are withdrawn as their tasks unwind). Its cleanup (releases of `bracket`
    /// scopes) is ordinary work: the requests it makes are journaled and answered
    /// like any other, and the terminal outcome is committed once it completes.
    /// While a release runs the cancellation is masked: the operation stays pending
    /// and the run unwinds after it is answered. Cancellation cannot retract a
    /// command already delivered (§10.3).
    ///
    /// # Errors
    ///
    /// As [`DurableRun::answer`].
    pub fn cancel(&mut self, correlation: &Correlation) -> Result<Status, JournalError> {
        self.check_writable()?;
        let i = self.pending_index(correlation)?;
        let token = self.pending[i].0;
        self.commit(&Record::Cancelled { op: correlation.op.clone() })?;
        let mut replay = Replay { records: VecDeque::new(), next: self.committed };
        let state = self.cancel_execution(token)?;
        self.advance(&mut replay, Some(state))
    }

    /// Cancel the execution at `token`; the operation stays pending only if the
    /// cancellation is masked by a running release.
    fn cancel_execution(&mut self, token: Token) -> Result<Result<State, CallError>, JournalError> {
        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
        let state = execution.cancel(token);
        let masked = execution.outstanding().iter().any(|o| o.suspension.token == token);
        if !masked {
            self.pending.retain(|(t, _)| *t != token);
        }
        Ok(state)
    }

    /// Remove the operations whose answers `tokens` delivered from the pending
    /// list, returning their IDs.
    fn take_delivered(&mut self, tokens: &[Token]) -> Vec<OpId> {
        tokens
            .iter()
            .filter_map(|t| {
                let i = self.pending.iter().position(|(x, _)| x == t)?;
                Some(self.pending.remove(i).1.correlation.op)
            })
            .collect()
    }

    fn check_writable(&self) -> Result<(), JournalError> {
        if self.poisoned {
            return Err(JournalError::Poisoned);
        }
        if self.read_only {
            return Err(JournalError::Journal("a verifying replay does not accept answers".into()));
        }
        Ok(())
    }

    fn pending_index(&self, c: &Correlation) -> Result<usize, JournalError> {
        if c.op.run != self.header.run {
            return Err(JournalError::Stale(format!(
                "{} belongs to another run; this is run {}",
                c.op, self.header.run
            )));
        }
        let Some(i) = self.pending.iter().position(|(_, p)| p.correlation.op == c.op) else {
            let waiting: Vec<String> =
                self.pending.iter().map(|(_, p)| p.correlation.op.to_string()).collect();
            return Err(JournalError::Stale(if waiting.is_empty() {
                format!("{} is not pending: run {} waits on nothing", c.op, self.header.run)
            } else {
                format!(
                    "{} is not pending (already answered, withdrawn, cancelled or never \
                     issued); pending: {}",
                    c.op,
                    waiting.join(", ")
                )
            }));
        };
        let pending = &self.pending[i].1;
        if pending.correlation.input != c.input {
            return Err(JournalError::Stale(format!(
                "answer for {} names input {}, but the pending request's input is {}",
                c.op, c.input, pending.correlation.input
            )));
        }
        Ok(i)
    }

    /// The status of a suspended run: its oldest pending operation.
    fn waiting(&self) -> Result<Status, JournalError> {
        self.pending.first().map(|(_, p)| Status::Waiting(p.clone())).ok_or_else(|| {
            JournalError::Journal("the run is suspended but no operation is pending".into())
        })
    }

    fn commit(&mut self, record: &Record) -> Result<(), JournalError> {
        let bytes = record.encode().map_err(not_durable)?;
        self.append(&bytes)
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), JournalError> {
        if self.read_only {
            return Err(JournalError::Journal("a verifying replay reached new work".into()));
        }
        match self.store.append(self.committed, bytes) {
            Ok(()) => {
                self.committed += 1;
                Ok(())
            }
            Err(e) => {
                // The runtime may be ahead of the journal; this worker must not go on.
                self.poisoned = true;
                self.end_execution();
                self.pending.clear();
                Err(e.into())
            }
        }
    }

    /// Run until the next operation without a recorded outcome or the end, consuming
    /// `replay` strictly. `state` is where the execution already stands (after a
    /// cancellation, which runs it); `None` runs it first.
    fn advance(
        &mut self,
        replay: &mut Replay,
        state: Option<Result<State, CallError>>,
    ) -> Result<Status, JournalError> {
        let status = self.drive(replay, state);
        if status.is_err() {
            self.poisoned = true;
            self.end_execution();
            self.pending.clear();
        }
        let status = status?;
        self.status = status.clone();
        Ok(status)
    }

    fn run_execution(&mut self) -> Result<Result<State, CallError>, JournalError> {
        Ok(self.execution.as_mut().ok_or(JournalError::Poisoned)?.run())
    }

    /// The loop live runs and replay share. After every call into the execution
    /// (run, answer, batch, cancellation) its new requests are journaled in issue
    /// order and then its withdrawals in withdrawal order ([`Self::journal_effects`]);
    /// replay makes the same calls at the same points (each recorded outcome is
    /// one), so it reproduces those records exactly or diverges.
    fn drive(
        &mut self,
        replay: &mut Replay,
        state: Option<Result<State, CallError>>,
    ) -> Result<Status, JournalError> {
        let mut state = match state {
            Some(state) => state,
            None => self.run_execution()?,
        };
        loop {
            self.journal_effects(replay)?;
            match state {
                Ok(State::Done(value)) => return self.finish(Outcome::Done(value), replay),
                Ok(State::Cancelled) => return self.finish(Outcome::Cancelled, replay),
                Err(e) => return self.finish(failed(&e), replay),
                Ok(State::Suspended(_)) => {}
            }
            // Suspended: the next recorded outcome, if any, says what happened next.
            state = loop {
                let Some(record) = replay.pop() else { return self.waiting() };
                let index =
                    |op: &OpId| self.pending.iter().position(|(_, p)| p.correlation.op == *op);
                match &record {
                    Record::Dispatched { op, attempt } => {
                        let Some(i) = index(op) else {
                            return Err(replay.diverge(Some(&record), self.expected()));
                        };
                        self.pending[i].1.delivery = Delivery::MaybeDelivered(*attempt);
                    }
                    Record::Answered { op, value } => {
                        let Some(i) = index(op) else {
                            return Err(replay.diverge(Some(&record), self.expected()));
                        };
                        let token = self.pending[i].0;
                        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
                        if let Err(e) = execution.complete(token, value) {
                            return Err(replay.diverge(
                                Some(&record),
                                format!("a request whose answer type refuses it ({e:?})"),
                            ));
                        }
                        self.pending.remove(i);
                        break self.run_execution()?;
                    }
                    Record::Together { answers, delivered } => {
                        let mut tokens = Vec::with_capacity(answers.len());
                        for (op, value) in answers {
                            let Some(i) = index(op) else {
                                return Err(replay.diverge(Some(&record), self.expected()));
                            };
                            tokens.push((self.pending[i].0, value.clone()));
                        }
                        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
                        let won = match execution.complete_together(&tokens) {
                            Ok(won) => won,
                            Err(e) => {
                                return Err(replay.diverge(
                                    Some(&record),
                                    format!("a batch the runtime refuses ({e:?})"),
                                ));
                            }
                        };
                        let won = self.take_delivered(&won);
                        if won != *delivered {
                            let list: Vec<String> = won.iter().map(ToString::to_string).collect();
                            return Err(replay.diverge(
                                Some(&record),
                                format!("a batch that delivered {}", list.join(", ")),
                            ));
                        }
                        break self.run_execution()?;
                    }
                    Record::Cancelled { op } => {
                        let Some(i) = index(op) else {
                            return Err(replay.diverge(Some(&record), self.expected()));
                        };
                        let token = self.pending[i].0;
                        break self.cancel_execution(token)?;
                    }
                    _ => return Err(replay.diverge(Some(&record), self.expected())),
                }
            };
        }
    }

    /// What a suspended run expects next from history, for a divergence report.
    fn expected(&self) -> String {
        let ops: Vec<String> =
            self.pending.iter().map(|(_, p)| p.correlation.op.to_string()).collect();
        format!("an outcome of one of the pending operations ({})", ops.join(", "))
    }

    /// Journal what the last call into the execution did: its new requests, in issue
    /// order (each matched against history or committed before the host sees it,
    /// §10.3 item 1), then its withdrawals, in order.
    fn journal_effects(&mut self, replay: &mut Replay) -> Result<(), JournalError> {
        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
        let issued = execution.take_issued();
        let withdrawn = execution.take_withdrawn();
        for o in issued {
            let task: TaskPath = o.task.parse().map_err(|e: String| {
                JournalError::Journal(format!("the runtime reported a bad task path: {e}"))
            })?;
            let next = self.seqs.entry(task.clone()).or_insert(0);
            let seq = *next;
            *next += 1;
            let request = self.request_record(&o.suspension.request, task, seq)?;
            let binding = self.binding(&request.effect)?;
            let mut pending = PendingOperation {
                correlation: Correlation { op: request.op.clone(), input: request.input },
                effect: request.effect.clone(),
                operation: request.operation.clone(),
                args: request.args.clone(),
                binding,
                delivery: Delivery::NotStarted,
                recovered: false,
            };
            match replay.pop() {
                Some(Record::Request(recorded)) if same_request(&recorded, &request) => {
                    pending.recovered = true;
                }
                Some(other) => {
                    return Err(replay.diverge(Some(&other), Record::Request(request).describe()));
                }
                // New work: commit the intent before the host sees the request.
                None => self.commit(&Record::Request(request))?,
            }
            self.pending.push((o.suspension.token, pending));
        }
        for w in withdrawn {
            let token = w.suspension.token;
            let Some(i) = self.pending.iter().position(|(t, _)| *t == token) else {
                return Err(JournalError::Journal(format!(
                    "the runtime withdrew {}.{} of task {}, which was not pending",
                    w.suspension.request.effect, w.suspension.request.op, w.task
                )));
            };
            let (_, pending) = self.pending.remove(i);
            let op = pending.correlation.op.clone();
            match replay.pop() {
                Some(Record::Withdrawn { op: recorded }) if recorded == op => {}
                Some(other) => {
                    return Err(replay.diverge(Some(&other), Record::Withdrawn { op }.describe()));
                }
                None => {
                    self.commit(&Record::Withdrawn { op })?;
                    self.withdrawn.push(pending);
                }
            }
        }
        Ok(())
    }

    /// Check or commit the terminal outcome.
    fn finish(&mut self, outcome: Outcome, replay: &mut Replay) -> Result<Status, JournalError> {
        self.end_execution();
        match replay.pop() {
            Some(Record::Terminal(recorded)) => {
                if !same_outcome(&recorded, &outcome)? {
                    return Err(replay.diverge(
                        Some(&Record::Terminal(recorded)),
                        Record::Terminal(outcome).describe(),
                    ));
                }
            }
            Some(other) => {
                return Err(replay.diverge(Some(&other), Record::Terminal(outcome).describe()));
            }
            // Crashed after the outcome and before its commit, or a live run: commit
            // it before reporting (§10.3 item 4).
            None if self.read_only => {}
            None => self.commit(&Record::Terminal(outcome.clone()))?,
        }
        if let Some(extra) = replay.pop() {
            return Err(replay.diverge(Some(&extra), "the end of the run".to_owned()));
        }
        Ok(Status::Finished(outcome))
    }

    fn request_record(
        &self,
        request: &telos::Request,
        task: TaskPath,
        seq: u64,
    ) -> Result<RequestRecord, JournalError> {
        let op = OpId { run: self.header.run.clone(), task, seq };
        let input = input_digest(&request.effect, &request.op, &request.args).map_err(|e| {
            JournalError::NotDurable(format!(
                "{}.{} ({op}) cannot be journaled: {e}; bind it to an isolated host operation",
                request.effect, request.op
            ))
        })?;
        Ok(RequestRecord {
            binding: self.binding(&request.effect)?.version,
            op,
            effect: request.effect.clone(),
            operation: request.op.clone(),
            input,
            args: request.args.clone(),
        })
    }

    fn binding(&self, effect: &str) -> Result<Binding, JournalError> {
        self.header
            .bindings
            .iter()
            .find(|b| b.effect == effect)
            .cloned()
            .ok_or_else(|| JournalError::NotDurable(format!("{effect} has no durable binding")))
    }
}

fn begin(
    program: &DurableProgram,
    entry: &str,
    args: &[HostValue],
    bindings: &[Binding],
) -> Result<Execution, JournalError> {
    for arg in args {
        encode_value(arg).map_err(not_durable)?;
    }
    let capabilities: Vec<&str> = bindings.iter().map(|b| b.effect.as_str()).collect();
    let mut execution = program
        .program
        .start_with(entry, args, &capabilities, program.limits)
        .map_err(JournalError::Start)?;
    execution.record_issued_requests();
    Ok(execution)
}

fn sorted(bindings: &[Binding]) -> Result<Vec<Binding>, JournalError> {
    let mut out = bindings.to_vec();
    out.sort_by(|a, b| a.effect.cmp(&b.effect));
    if out.windows(2).any(|w| w[0].effect == w[1].effect) {
        return Err(JournalError::Journal("an effect is bound twice".to_owned()));
    }
    Ok(out)
}

fn check_version(recorded: &ProgramVersion, current: &ProgramVersion) -> Result<(), JournalError> {
    let fields: [(&'static str, String, String); 4] = [
        ("program source", recorded.source.to_string(), current.source.to_string()),
        ("semantics", recorded.semantics.clone(), current.semantics.clone()),
        ("implementation", recorded.implementation.clone(), current.implementation.clone()),
        ("codec", recorded.codec.to_string(), current.codec.to_string()),
    ];
    for (field, recorded, current) in fields {
        if recorded != current {
            return Err(JournalError::Version { field, recorded, current });
        }
    }
    Ok(())
}

/// Requests match when every committed field does; the input digest covers the
/// arguments exactly (bit-exact floats included).
fn same_request(a: &RequestRecord, b: &RequestRecord) -> bool {
    a.op == b.op
        && a.effect == b.effect
        && a.operation == b.operation
        && a.binding == b.binding
        && a.input == b.input
}

fn same_outcome(a: &Outcome, b: &Outcome) -> Result<bool, JournalError> {
    Ok(match (a, b) {
        (Outcome::Done(x), Outcome::Done(y)) => {
            encode_value(x).map_err(not_durable)? == encode_value(y).map_err(not_durable)?
        }
        _ => a == b,
    })
}

fn not_durable(e: CodecError) -> JournalError {
    JournalError::NotDurable(e.0)
}

fn failed(e: &CallError) -> Outcome {
    let (kind, d) = match e {
        CallError::Failed(d) => ("defect", d),
        CallError::Host(d) => ("host", d),
        CallError::Unsupported(d) => ("unsupported", d),
    };
    Outcome::Failed { kind: kind.to_owned(), code: d.code.to_string(), message: d.message.clone() }
}

impl OperationClass {
    /// Whether recovery may simply ask again for a pending operation of this class
    /// whatever its [`Delivery`]: true for observations and waits, false for commands.
    #[must_use]
    pub const fn redeliverable(self) -> bool {
        !matches!(self, Self::Command)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::store::MemoryStore;

    const LOG: &str = "effect Log =\n    | Ev(label: String) -> Unit\n\nfn main() requires Log {\n    Log.Ev(\"a\")\n}\n";

    #[test]
    fn a_journal_of_another_format_is_a_version_error() {
        let source = Source::new("log.telos", LOG).unwrap();
        let program = DurableProgram::load(&source).unwrap();
        let bindings = [Binding::new("Log", "log-v1", OperationClass::Command)];
        let store = MemoryStore::new();
        let run = RunId::new("old").unwrap();
        DurableRun::start(&program, store.clone(), run.clone(), "main", &[], &bindings).unwrap();
        // Rewrite the header as format 1 (no task paths, no withdrawals or batches).
        let mut records = store.clone().records().unwrap();
        let Record::Header(mut header) = Record::decode(&records[0]).unwrap() else {
            panic!("no header")
        };
        header.format = "telos-journal/1".to_owned();
        records[0] = Record::Header(header).encode().unwrap();
        let mut old = MemoryStore::new();
        for (i, r) in records.iter().enumerate() {
            old.append(i as u64, r).unwrap();
        }
        let refused = DurableRun::recover(&program, old, &bindings);
        let Err(JournalError::Version { field, recorded, current }) = refused else {
            panic!("{refused:?}")
        };
        assert_eq!(field, "journal format");
        assert_eq!(recorded, "telos-journal/1");
        assert_eq!(current, FORMAT);
    }
}
