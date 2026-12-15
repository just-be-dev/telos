//! Durable runs: start, strict replay, recovery, answers and cancellation.

use std::collections::VecDeque;
use std::fmt;

use telos::{CallError, Execution, HostValue, Limits, State, Token};
use telos_core::Source;

use crate::codec::{CODEC_VERSION, CodecError, encode_value};
use crate::id::{Correlation, Digest, OpId, RunId, TaskPath};
use crate::record::{
    Binding, Header, OperationClass, Outcome, ProgramVersion, Record, RequestRecord, input_digest,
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
    /// Waiting on one host operation.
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
    /// The root task's next operation number.
    seq: u64,
    pending: Option<(Token, PendingOperation)>,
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
            run,
            program: program.version.clone(),
            entry: entry.to_owned(),
            args: args.to_vec(),
            bindings,
        };
        let bytes = Record::Header(header.clone()).encode().map_err(not_durable)?;
        store.append(0, &bytes)?;
        let mut this = Self::new(store, header, execution, 1, false);
        let status = this.advance(&mut Replay { records: VecDeque::new(), next: 1 })?;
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
        let status = this.advance(&mut Replay { records, next: 1 })?;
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
            seq: 0,
            pending: None,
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
        let attempt = {
            let (_, pending) = self.pending_for(correlation)?;
            match pending.delivery {
                Delivery::NotStarted => 1,
                Delivery::MaybeDelivered(n) => n + 1,
            }
        };
        self.commit(&Record::Dispatched { op: correlation.op.clone(), attempt })?;
        if let Some((_, pending)) = &mut self.pending {
            pending.delivery = Delivery::MaybeDelivered(attempt);
            self.status = Status::Waiting(pending.clone());
        }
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
        let (token, _) = self.pending_for(correlation)?;
        let bytes = Record::Answered { op: correlation.op.clone(), value: value.clone() }
            .encode()
            .map_err(not_durable)?;
        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
        // Validates the answer; a refused one leaves the request pending.
        execution.complete(token, value).map_err(JournalError::Refused)?;
        // The runtime consumed the token; until the answer is durable nothing may run.
        self.pending = None;
        self.append(&bytes)?;
        self.advance(&mut Replay { records: VecDeque::new(), next: self.committed })
    }

    /// Cancel the run at the pending operation: the cancellation is committed, then
    /// the program unwinds. Its cleanup (releases of `bracket` scopes) is ordinary
    /// work: the requests it makes are journaled and answered like any other, and the
    /// terminal outcome is committed once it completes. While a release runs the
    /// cancellation is masked: the operation stays pending and the run unwinds after
    /// it is answered. Cancellation cannot retract a command already delivered
    /// (§10.3).
    ///
    /// # Errors
    ///
    /// As [`DurableRun::answer`].
    pub fn cancel(&mut self, correlation: &Correlation) -> Result<Status, JournalError> {
        self.check_writable()?;
        let (token, pending) = self.pending_for(correlation)?;
        let pending = pending.clone();
        self.pending = None;
        self.commit(&Record::Cancelled { op: correlation.op.clone() })?;
        let mut replay = Replay { records: VecDeque::new(), next: self.committed };
        match self.cancel_execution(token)? {
            Cancelling::Deferred => {
                self.pending = Some((token, pending.clone()));
                self.status = Status::Waiting(pending.clone());
                Ok(Status::Waiting(pending))
            }
            Cancelling::Unwinding => self.advance(&mut replay),
            Cancelling::Ended(outcome) => self.finish(outcome, &mut replay),
        }
    }

    fn cancel_execution(&mut self, token: Token) -> Result<Cancelling, JournalError> {
        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
        Ok(match execution.cancel(token) {
            Ok(State::Suspended(s)) if s.token == token => Cancelling::Deferred,
            Ok(State::Suspended(_)) => Cancelling::Unwinding,
            Ok(State::Cancelled) => Cancelling::Ended(Outcome::Cancelled),
            Ok(State::Done(value)) => Cancelling::Ended(Outcome::Done(value)),
            Err(e) => Cancelling::Ended(failed(&e)),
        })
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

    fn pending_for(&self, c: &Correlation) -> Result<(Token, &PendingOperation), JournalError> {
        let Some((token, pending)) = &self.pending else {
            return Err(JournalError::Stale(format!(
                "{} is not pending: run {} waits on nothing",
                c.op, self.header.run
            )));
        };
        if pending.correlation.op != c.op {
            return Err(JournalError::Stale(format!(
                "{} is not pending (already answered, cancelled or never issued); {} is",
                c.op, pending.correlation.op
            )));
        }
        if pending.correlation.input != c.input {
            return Err(JournalError::Stale(format!(
                "answer for {} names input {}, but the pending request's input is {}",
                c.op, c.input, pending.correlation.input
            )));
        }
        Ok((*token, pending))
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
                self.pending = None;
                Err(e.into())
            }
        }
    }

    /// Run until the next operation without a recorded outcome or the end, consuming
    /// `replay` strictly.
    fn advance(&mut self, replay: &mut Replay) -> Result<Status, JournalError> {
        let status = self.drive(replay);
        if status.is_err() {
            self.poisoned = true;
            self.end_execution();
            self.pending = None;
        }
        let status = status?;
        self.status = status.clone();
        Ok(status)
    }

    fn drive(&mut self, replay: &mut Replay) -> Result<Status, JournalError> {
        loop {
            let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
            let suspension = match execution.run() {
                Ok(State::Done(value)) => return self.finish(Outcome::Done(value), replay),
                Ok(State::Cancelled) => return self.finish(Outcome::Cancelled, replay),
                Ok(State::Suspended(s)) => s,
                Err(e) => return self.finish(failed(&e), replay),
            };
            let request = self.request_record(&suspension.request)?;
            self.seq += 1;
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
                Some(Record::Request(recorded)) => {
                    if !same_request(&recorded, &request) {
                        return Err(replay.diverge(
                            Some(&Record::Request(recorded)),
                            Record::Request(request).describe(),
                        ));
                    }
                }
                Some(other) => {
                    return Err(replay.diverge(Some(&other), Record::Request(request).describe()));
                }
                None => {
                    // New work: commit the intent before the host sees the request.
                    self.commit(&Record::Request(request))?;
                    self.pending = Some((suspension.token, pending.clone()));
                    return Ok(Status::Waiting(pending));
                }
            }
            // A recorded request: dispatch markers, then its outcome if any.
            pending.recovered = true;
            while let Some(Record::Dispatched { op, attempt }) = replay.records.front() {
                if *op != pending.correlation.op {
                    break;
                }
                pending.delivery = Delivery::MaybeDelivered(*attempt);
                replay.pop();
            }
            // A cancellation masked by a running release leaves the operation pending,
            // so its outcome may follow its cancellation.
            loop {
                match replay.pop() {
                    None => {
                        self.pending = Some((suspension.token, pending.clone()));
                        return Ok(Status::Waiting(pending));
                    }
                    Some(Record::Answered { op, value }) if op == pending.correlation.op => {
                        let execution = self.execution.as_mut().ok_or(JournalError::Poisoned)?;
                        if let Err(e) = execution.complete(suspension.token, &value) {
                            return Err(JournalError::Divergence {
                                record: replay.next - 1,
                                recorded: Record::Answered { op, value }.describe(),
                                replayed: format!("a request whose answer type refuses it ({e:?})"),
                            });
                        }
                        break;
                    }
                    Some(Record::Cancelled { op }) if op == pending.correlation.op => {
                        match self.cancel_execution(suspension.token)? {
                            Cancelling::Deferred => {}
                            Cancelling::Unwinding => break,
                            Cancelling::Ended(outcome) => return self.finish(outcome, replay),
                        }
                    }
                    Some(other) => {
                        return Err(replay.diverge(
                            Some(&other),
                            format!("the outcome of {}", pending.correlation.op),
                        ));
                    }
                }
            }
        }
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

    fn request_record(&self, request: &telos::Request) -> Result<RequestRecord, JournalError> {
        let op = OpId { run: self.header.run.clone(), task: TaskPath::root(), seq: self.seq };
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
    program
        .program
        .start_with(entry, args, &capabilities, program.limits)
        .map_err(JournalError::Start)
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

/// What cancelling the execution did.
enum Cancelling {
    /// A release is running: the operation stays pending (masking).
    Deferred,
    /// The run unwinds; its cleanup continues as ordinary work.
    Unwinding,
    /// The run ended.
    Ended(Outcome),
}
