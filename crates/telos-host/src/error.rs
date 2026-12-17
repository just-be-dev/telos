//! What a binding call can fail with.

use std::fmt;

use telos::CallError;

use crate::codec::DecodeError;

/// Why a host handler could not answer a request: any error the handler returns
/// (`?` converts it), or a message. The bound call cancels the execution at that
/// request and runs its cleanup, then returns [`Error::Request`].
///
/// Like `anyhow::Error`, it converts from every [`std::error::Error`] and so does not
/// implement that trait itself; [`HostFailure::source_error`] gives the error inside.
pub struct HostFailure {
    inner: Box<dyn std::error::Error + 'static>,
}

impl HostFailure {
    /// A failure described by `message`.
    #[must_use]
    pub fn msg(message: impl fmt::Display) -> Self {
        Self { inner: Box::new(Message(message.to_string())) }
    }

    /// The error the handler returned.
    #[must_use]
    pub fn source_error(&self) -> &(dyn std::error::Error + 'static) {
        &*self.inner
    }
}

impl<E: std::error::Error + 'static> From<E> for HostFailure {
    fn from(error: E) -> Self {
        Self { inner: Box::new(error) }
    }
}

impl fmt::Display for HostFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.inner, f)
    }
}

impl fmt::Debug for HostFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.inner, f)
    }
}

#[derive(Debug)]
struct Message(String);

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Message {}

/// Why a request was not answered.
#[derive(Debug)]
pub enum RequestFailure {
    /// The handler failed.
    Host(HostFailure),
    /// The request's payload did not decode as the bound operation's parameters.
    Decode(Box<DecodeError>),
    /// The request is not an operation of an effect the entry is bound to.
    Unhandled,
    /// The runtime refused the handler's answer (it does not fit the operation's
    /// answer type: a generic answer of the wrong type).
    Refused(Box<CallError>),
}

impl From<HostFailure> for RequestFailure {
    fn from(failure: HostFailure) -> Self {
        Self::Host(failure)
    }
}

impl From<DecodeError> for RequestFailure {
    fn from(error: DecodeError) -> Self {
        Self::Decode(Box::new(error))
    }
}

impl fmt::Display for RequestFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host(e) => write!(f, "the handler failed: {e}"),
            Self::Decode(e) => write!(f, "its payload does not fit the binding: {e}"),
            Self::Unhandled => f.write_str("the binding has no handler for it"),
            Self::Refused(e) => write!(f, "the answer was refused: {e}"),
        }
    }
}

/// What happened to the execution's cleanup after a request failed: the execution
/// is cancelled at that request (spec §10, "Cancel"), so its `bracket` releases run
/// and may make requests of their own, which the same host answers.
#[derive(Debug)]
pub enum Cleanup {
    /// The execution unwound and every release completed.
    Completed,
    /// Cleanup could not run to the end (a release was running at the failed
    /// request, or a request made by cleanup failed too): the execution was abandoned
    /// and its remaining releases skipped.
    Abandoned(String),
    /// A defect in cleanup ended the execution.
    Failed(Box<CallError>),
}

/// Why a bound call or load failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The script did not load: syntax, module loading, a checker rejection or an
    /// incomplete check (rendered diagnostics).
    Load(String),
    /// The loaded script's host contract is not the one the bindings were generated
    /// from (see [`crate::load`]).
    Incompatible {
        /// The fingerprint of the contract the bindings embed (for reference; the
        /// check compares the contracts themselves).
        expected: String,
        /// The loaded script's.
        found: String,
        /// One line per section that differs: `entry play changed at params[0].type`,
        /// `effect Terminal is gone`, `type Piece is new`.
        differences: Vec<String>,
    },
    /// The runtime refused the call or a defect ended the run.
    Call(Box<CallError>),
    /// The entry's result does not decode as its bound type.
    Decode(DecodeError),
    /// A request could not be answered; the execution was cancelled at it.
    Request {
        /// The request's effect.
        effect: String,
        /// The request's operation.
        op: String,
        /// Why it was not answered.
        failure: RequestFailure,
        /// What happened to the execution's cleanup.
        cleanup: Cleanup,
    },
    /// The execution ended cancelled without the host cancelling it.
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(message) => write!(f, "the script did not load:\n{message}"),
            Self::Incompatible { expected, found, differences } => write!(
                f,
                "the script's host contract changed since the bindings were generated \
                 (bound {expected}, loaded {found}): {}; run telos bind again",
                differences.join("; ")
            ),
            Self::Call(e) => fmt::Display::fmt(e, f),
            Self::Decode(e) => write!(f, "the result does not fit the binding: {e}"),
            Self::Request { effect, op, failure, cleanup } => {
                write!(f, "request {effect}.{op} failed: {failure}")?;
                match cleanup {
                    Cleanup::Completed => Ok(()),
                    Cleanup::Abandoned(why) => write!(f, " (cleanup abandoned: {why})"),
                    Cleanup::Failed(e) => write!(f, " (cleanup failed: {e})"),
                }
            }
            Self::Cancelled => f.write_str("the execution was cancelled"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Call(e) => Some(e.as_ref()),
            Self::Decode(e) => Some(e),
            Self::Request { failure: RequestFailure::Host(h), .. } => Some(h.source_error()),
            Self::Request { failure: RequestFailure::Decode(e), .. } => Some(e.as_ref()),
            Self::Request { failure: RequestFailure::Refused(e), .. } => Some(e.as_ref()),
            _ => None,
        }
    }
}

impl From<CallError> for Error {
    fn from(error: CallError) -> Self {
        Self::Call(Box::new(error))
    }
}
