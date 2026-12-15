//! Journal records and their canonical encoding (one store record each).
//!
//! A journal is `Header`, then the run's events in the order they happened, and
//! finally `Terminal`. Each operation has a `Request`, any `Dispatched`, and then an
//! outcome: `Answered`, part of a `Together` delivery, `Cancelled`, or `Withdrawn`
//! (the runtime cancelled its task, or its choice was settled by a sibling). With
//! tasks (§9) several operations are pending at once, so their records interleave.
//! The store frames and checksums records; this module only gives them exact bytes.

use std::fmt;

use telos::HostValue;

use crate::codec::{CodecError, Reader, Writer};
use crate::id::{Digest, OpId, RunId, TaskPath};

/// The journal format this crate writes and reads.
/// Version 2 adds task paths in operation IDs other than `0`, `Withdrawn` and
/// `Together` records; a version-1 journal is refused (no implicit migration).
pub const FORMAT: &str = "telos-journal/2";

/// How recovery treats a bound effect's operations (§10.2). Process-bound resources
/// (sockets, open cursors, transactions) have no class: a durable host must not bind
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OperationClass {
    /// A recorded observation (model output, a read, the clock, entropy): replay
    /// supplies the committed value; a pending one may be asked again.
    Observation,
    /// An external command (publish, send, write): replay reuses the recorded
    /// outcome; a pending one that may have been delivered needs reconciliation by
    /// operation ID (§10.3).
    Command,
    /// A durable wait (approval, signal): replay supplies the accepted event; a pending
    /// one reattaches under the same correlation.
    Wait,
}

impl OperationClass {
    const fn tag(self) -> u8 {
        match self {
            Self::Observation => b'o',
            Self::Command => b'c',
            Self::Wait => b'w',
        }
    }
}

/// The host's binding of one effect: its implementation version and class. The
/// version is pinned in the journal; recovery with another version stops (§10.3 item 5).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Binding {
    /// The effect, e.g. `Approval`.
    pub effect: String,
    /// The host implementation's version, e.g. `approvals-v2`.
    pub version: String,
    /// How recovery treats its operations.
    pub class: OperationClass,
}

impl Binding {
    /// A binding of `effect` at `version`.
    #[must_use]
    pub fn new(effect: &str, version: &str, class: OperationClass) -> Self {
        Self { effect: effect.to_owned(), version: version.to_owned(), class }
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{} ({:?})", self.effect, self.version, self.class)
    }
}

/// What pins a journal to one program: replay under anything else stops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramVersion {
    /// SHA-256 of the exact source text.
    pub source: Digest,
    /// The language semantics version ([`crate::SEMANTICS_VERSION`] unless the host says otherwise).
    pub semantics: String,
    /// The implementation build (crate version by default; hosts should pin a build ID).
    pub implementation: String,
    /// The value codec ([`crate::CODEC_VERSION`]).
    pub codec: u32,
}

/// The first record: everything recovery needs to execute the run again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Header {
    /// The journal format it was written in ([`FORMAT`]).
    pub format: String,
    /// The run.
    pub run: RunId,
    /// The program pin.
    pub program: ProgramVersion,
    /// The entry function.
    pub entry: String,
    /// Its arguments.
    pub args: Vec<HostValue>,
    /// The host bindings, sorted by effect.
    pub bindings: Vec<Binding>,
}

/// An operation intent, committed before the request is exposed to the host.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RequestRecord {
    /// Its logical ID.
    pub op: OpId,
    /// The effect.
    pub effect: String,
    /// The operation.
    pub operation: String,
    /// The binding version it was issued under.
    pub binding: String,
    /// The digest of the canonical (effect, operation, arguments).
    pub input: Digest,
    /// The arguments.
    pub args: Vec<HostValue>,
}

/// How a run ended. Committed before the outcome is reported.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The entry returned this value (an `Err` value for an entry that failed).
    Done(HostValue),
    /// The host cancelled a pending operation, ending the run.
    Cancelled,
    /// A defect, host contract violation or unsupported construct ended the run.
    Failed {
        /// `defect`, `host` or `unsupported`.
        kind: String,
        /// The diagnostic code.
        code: String,
        /// The diagnostic message.
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Record {
    Header(Header),
    Request(RequestRecord),
    Dispatched {
        op: OpId,
        attempt: u64,
    },
    Answered {
        op: OpId,
        value: HostValue,
    },
    Cancelled {
        op: OpId,
    },
    /// The runtime withdrew a pending operation: its task was cancelled (a sibling
    /// failed, or the run is cancelled), or another alternative of its choice won.
    Withdrawn {
        op: OpId,
    },
    /// Answers the host delivered in one scheduler check (§9.5.2 rule 2), in the
    /// order given, and the operations whose answers were delivered (the winners).
    Together {
        answers: Vec<(OpId, HostValue)>,
        delivered: Vec<OpId>,
    },
    Terminal(Outcome),
}

impl Record {
    /// A short description for divergence reports.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Header(h) => format!("header of run {}", h.run),
            Self::Request(r) => format!(
                "request {} {}.{} (binding {}, input {})",
                r.op, r.effect, r.operation, r.binding, r.input
            ),
            Self::Dispatched { op, attempt } => format!("dispatch {attempt} of {op}"),
            Self::Answered { op, value } => format!("answer to {op}: {value}"),
            Self::Cancelled { op } => format!("cancellation of {op}"),
            Self::Withdrawn { op } => format!("withdrawal of {op}"),
            Self::Together { answers, delivered } => format!(
                "answers delivered together to {} (delivered: {})",
                answers.iter().map(|(op, _)| op.to_string()).collect::<Vec<_>>().join(", "),
                delivered.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
            ),
            Self::Terminal(o) => format!("terminal outcome {o:?}"),
        }
    }

    pub(crate) fn encode(&self) -> Result<Vec<u8>, CodecError> {
        let mut w = Writer::default();
        match self {
            Self::Header(h) => {
                w.tag(b'H');
                w.str(&h.format);
                w.str(h.run.as_str());
                w.str(&h.program.source.to_string());
                w.str(&h.program.semantics);
                w.str(&h.program.implementation);
                w.nat(u64::from(h.program.codec));
                w.str(&h.entry);
                values(&mut w, &h.args)?;
                w.nat(h.bindings.len() as u64);
                for b in &h.bindings {
                    w.str(&b.effect);
                    w.str(&b.version);
                    w.tag(b.class.tag());
                }
            }
            Self::Request(r) => {
                w.tag(b'R');
                op(&mut w, &r.op);
                w.str(&r.effect);
                w.str(&r.operation);
                w.str(&r.binding);
                w.str(&r.input.to_string());
                values(&mut w, &r.args)?;
            }
            Self::Dispatched { op: id, attempt } => {
                w.tag(b'X');
                op(&mut w, id);
                w.nat(*attempt);
            }
            Self::Answered { op: id, value } => {
                w.tag(b'A');
                op(&mut w, id);
                w.value(value)?;
            }
            Self::Cancelled { op: id } => {
                w.tag(b'K');
                op(&mut w, id);
            }
            Self::Withdrawn { op: id } => {
                w.tag(b'W');
                op(&mut w, id);
            }
            Self::Together { answers, delivered } => {
                w.tag(b'T');
                w.nat(answers.len() as u64);
                for (id, value) in answers {
                    op(&mut w, id);
                    w.value(value)?;
                }
                w.nat(delivered.len() as u64);
                for id in delivered {
                    op(&mut w, id);
                }
            }
            Self::Terminal(o) => {
                w.tag(b'Z');
                match o {
                    Outcome::Done(v) => {
                        w.tag(b'd');
                        w.value(v)?;
                    }
                    Outcome::Cancelled => w.tag(b'c'),
                    Outcome::Failed { kind, code, message } => {
                        w.tag(b'f');
                        w.str(kind);
                        w.str(code);
                        w.str(message);
                    }
                }
            }
        }
        Ok(w.bytes)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let mut r = Reader::new(bytes);
        let record = match r.tag()? {
            b'H' => {
                // Checked against [`FORMAT`] with the other pins, as a version error.
                let format = r.str()?;
                let run = run_id(&r.str()?)?;
                let source = Digest(r.bytes32()?);
                let semantics = r.str()?;
                let implementation = r.str()?;
                let codec = u32::try_from(r.nat()?)
                    .map_err(|_| CodecError("journal codec: codec version too large".into()))?;
                let entry = r.str()?;
                let args = read_values(&mut r)?;
                let n = r.len()?;
                let mut bindings = Vec::with_capacity(n);
                for _ in 0..n {
                    let effect = r.str()?;
                    let version = r.str()?;
                    let class = match r.tag()? {
                        b'o' => OperationClass::Observation,
                        b'c' => OperationClass::Command,
                        b'w' => OperationClass::Wait,
                        _ => {
                            return Err(CodecError(
                                "journal codec: unknown operation class".into(),
                            ));
                        }
                    };
                    bindings.push(Binding { effect, version, class });
                }
                Self::Header(Header {
                    format,
                    run,
                    program: ProgramVersion { source, semantics, implementation, codec },
                    entry,
                    args,
                    bindings,
                })
            }
            b'R' => Self::Request(RequestRecord {
                op: read_op(&mut r)?,
                effect: r.str()?,
                operation: r.str()?,
                binding: r.str()?,
                input: Digest(r.bytes32()?),
                args: read_values(&mut r)?,
            }),
            b'X' => Self::Dispatched { op: read_op(&mut r)?, attempt: r.nat()? },
            b'A' => Self::Answered { op: read_op(&mut r)?, value: r.value()? },
            b'K' => Self::Cancelled { op: read_op(&mut r)? },
            b'W' => Self::Withdrawn { op: read_op(&mut r)? },
            b'T' => {
                let n = r.len()?;
                let mut answers = Vec::with_capacity(n);
                for _ in 0..n {
                    answers.push((read_op(&mut r)?, r.value()?));
                }
                let n = r.len()?;
                let delivered = (0..n).map(|_| read_op(&mut r)).collect::<Result<_, _>>()?;
                Self::Together { answers, delivered }
            }
            b'Z' => Self::Terminal(match r.tag()? {
                b'd' => Outcome::Done(r.value()?),
                b'c' => Outcome::Cancelled,
                b'f' => Outcome::Failed { kind: r.str()?, code: r.str()?, message: r.str()? },
                _ => return Err(CodecError("journal codec: unknown outcome".into())),
            }),
            _ => return Err(CodecError("journal codec: unknown record kind".into())),
        };
        r.end()?;
        Ok(record)
    }
}

/// The input digest of a request: canonical effect, operation and arguments.
///
/// # Errors
///
/// An argument holding code ([`HostValue::Opaque`]).
pub(crate) fn input_digest(
    effect: &str,
    operation: &str,
    args: &[HostValue],
) -> Result<Digest, CodecError> {
    let mut w = Writer::default();
    w.str(effect);
    w.str(operation);
    values(&mut w, args)?;
    Ok(Digest::of(&w.bytes))
}

fn values(w: &mut Writer, values: &[HostValue]) -> Result<(), CodecError> {
    w.nat(values.len() as u64);
    values.iter().try_for_each(|v| w.value(v))
}

fn read_values(r: &mut Reader<'_>) -> Result<Vec<HostValue>, CodecError> {
    let n = r.len()?;
    (0..n).map(|_| r.value()).collect()
}

fn op(w: &mut Writer, op: &OpId) {
    w.str(op.run.as_str());
    w.str(&op.task.to_string());
    w.nat(op.seq);
}

fn read_op(r: &mut Reader<'_>) -> Result<OpId, CodecError> {
    let run = run_id(&r.str()?)?;
    let task: TaskPath = r.str()?.parse().map_err(CodecError)?;
    Ok(OpId { run, task, seq: r.nat()? })
}

fn run_id(s: &str) -> Result<RunId, CodecError> {
    RunId::new(s).ok_or_else(|| CodecError(format!("journal codec: bad run ID {s:?}")))
}
