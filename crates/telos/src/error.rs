//! Typed load and call errors. Every variant carries `telos_core::Diagnostic`s, so a
//! host renders them with `Diagnostic::render` or converts them (the JS adapter builds
//! `TelosError` from the phase, message and location).

use std::fmt;

use telos_check::CheckReport;
use telos_core::{Diagnostic, Span};

/// Why the checker could not establish a program that has no errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unestablished {
    /// The report is [`telos_check::Status::Incomplete`]: its incomplete diagnostics
    /// name the parts the checker did not decide (e.g. a completion it could not infer).
    Check,
    /// The program declares effects and writes an explicit `requires` row (here). The
    /// checker does not check requirement rows yet, and the spec rejects a row
    /// violation at load, so admitting the program could run one it would reject.
    RequirementRows(Span),
}

/// Why [`load`](crate::load) or [`Program::from_parsed`](crate::Program::from_parsed)
/// refused a source. Nothing of a refused program runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// A lexical or syntax error ([`telos_core::Phase::Syntax`]).
    Syntax(Diagnostic),
    /// The checker rejected the program: its error diagnostics, in report order.
    Rejected(telos_check::LoadError),
    /// The checker found no error but did not establish the whole program.
    Incomplete {
        /// What is missing.
        reason: Unestablished,
        /// The checker's report (its incomplete diagnostics for [`Unestablished::Check`]).
        report: Box<CheckReport>,
    },
    /// The runtime refused a program the checker admitted (its own load-time checks of
    /// declarations and patterns). A disagreement between the two crates.
    Runtime(Diagnostic),
    /// The runtime does not implement a construct the program declares
    /// (`telos_runtime::codes::UNSUPPORTED`).
    Unsupported(Diagnostic),
}

impl LoadError {
    /// The diagnostic that decided the refusal: the syntax error, the first checker
    /// error or incomplete, or the runtime's. `None` for unchecked requirement rows.
    #[must_use]
    pub fn diagnostic(&self) -> Option<&Diagnostic> {
        match self {
            Self::Syntax(d) | Self::Runtime(d) | Self::Unsupported(d) => Some(d),
            Self::Rejected(e) => e.causes().next(),
            Self::Incomplete { reason: Unestablished::Check, report } => {
                report.incompletes().next()
            }
            Self::Incomplete { reason: Unestablished::RequirementRows(_), .. } => None,
        }
    }

    /// Whether the refusal reports a limit of this implementation rather than a fault
    /// of the program: an incomplete check or an unsupported construct.
    #[must_use]
    pub const fn is_limitation(&self) -> bool {
        matches!(self, Self::Incomplete { .. } | Self::Unsupported(_))
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(e) => write!(f, "{e}"),
            Self::Incomplete { reason: Unestablished::RequirementRows(_), .. } => {
                f.write_str("Requirement rows are not checked yet")
            }
            other => match other.diagnostic() {
                Some(d) => f.write_str(&d.message),
                None => f.write_str("Load refused"),
            },
        }
    }
}

impl std::error::Error for LoadError {}

/// Why a call or execution did not produce a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The host broke the entry's contract: no such function, wrong arguments, a
    /// value that does not fit, a missing or undeclared capability, `call` on an entry
    /// with requirements, an operation of an ungranted effect, a token that is not
    /// pending, an answer that does not fit ([`telos_core::Phase::Host`], no location).
    Host(Diagnostic),
    /// A defect ended the run (§8: not an expected error; those come back as `Err`
    /// values). Located in the program.
    Failed(Diagnostic),
    /// This implementation cannot do it yet: the entry's requirements are not
    /// established, or the run reached a construct the runtime does not implement.
    Unsupported(Diagnostic),
}

impl CallError {
    /// The diagnostic.
    #[must_use]
    pub const fn diagnostic(&self) -> &Diagnostic {
        match self {
            Self::Host(d) | Self::Failed(d) | Self::Unsupported(d) => d,
        }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.diagnostic().message)
    }
}

impl std::error::Error for CallError {}
