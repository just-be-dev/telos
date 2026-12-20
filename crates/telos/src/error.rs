//! Typed load and call errors. Every variant carries `telos_core::Diagnostic`s, so a
//! host renders them with `Diagnostic::render` or converts them (the JS adapter builds
//! `TelosError` from the phase, message and location).

use std::fmt;

use telos_check::CheckReport;
use telos_core::Diagnostic;

/// Why the checker could not establish a program that has no errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unestablished {
    /// The report is [`telos_check::Status::Incomplete`]: its incomplete diagnostics
    /// name the parts the checker did not decide (e.g. a completion it could not infer).
    Check,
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
    /// error or incomplete, or the runtime's.
    #[must_use]
    pub fn diagnostic(&self) -> Option<&Diagnostic> {
        match self {
            Self::Syntax(d) | Self::Runtime(d) | Self::Unsupported(d) => Some(d),
            Self::Rejected(e) => e.causes().next(),
            Self::Incomplete { reason: Unestablished::Check, report } => {
                report.incompletes().next()
            }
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
            other => match other.diagnostic() {
                Some(d) => f.write_str(&d.message),
                None => f.write_str("Load refused"),
            },
        }
    }
}

impl std::error::Error for LoadError {}

impl LoadError {
    /// The façade's refusal for the runtime-only loader's: the checked program the
    /// checker compiled was refused by the runtime.
    pub(crate) fn from_embedded(e: telos_embed::LoadError) -> Self {
        match e {
            telos_embed::LoadError::Unsupported(d) => Self::Unsupported(d),
            telos_embed::LoadError::Runtime(d) => Self::Runtime(d),
            // The façade compiles every program it loads with the checker and loads
            // the checked program directly: neither case can arise.
            other @ (telos_embed::LoadError::Artifact(_) | telos_embed::LoadError::Unchecked) => {
                Self::Runtime(telos_core::Diagnostic::error(
                    telos_core::Phase::Runtime,
                    telos_runtime::codes::INTERNAL,
                    other.to_string(),
                ))
            }
        }
    }
}
