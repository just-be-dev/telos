//! Typed load and call errors. Every runtime refusal carries a
//! `telos_core::Diagnostic`, so a host renders it with `Diagnostic::render` (given
//! the program's source) or converts it.

use std::fmt;

use telos_core::Diagnostic;
use telos_ir::artifact::ArtifactError;

/// Why [`Program::load`](crate::Program::load) or
/// [`Program::from_checked`](crate::Program::from_checked) refused a program.
/// Nothing of a refused program runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The bytes are not an artifact this runtime reads: another format version,
    /// damaged, malformed or over a limit.
    Artifact(ArtifactError),
    /// The program's completions were not decided by the checker
    /// ([`telos_ir::Completion::Inferred`]); hosts run only checked programs.
    Unchecked,
    /// The runtime refused the program (its own load-time checks of declarations and
    /// patterns).
    Runtime(Diagnostic),
    /// The runtime does not implement a construct the program declares
    /// (`telos_runtime::codes::UNSUPPORTED`).
    Unsupported(Diagnostic),
}

impl LoadError {
    /// The runtime's diagnostic, if the runtime refused the program.
    #[must_use]
    pub const fn diagnostic(&self) -> Option<&Diagnostic> {
        match self {
            Self::Runtime(d) | Self::Unsupported(d) => Some(d),
            Self::Artifact(_) | Self::Unchecked => None,
        }
    }

    /// A refusal of the runtime's load, by its diagnostic's code.
    pub(crate) fn runtime(d: Diagnostic) -> Self {
        if d.code == telos_runtime::codes::UNSUPPORTED {
            Self::Unsupported(d)
        } else {
            Self::Runtime(d)
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Artifact(e) => write!(f, "{e}"),
            Self::Unchecked => f.write_str("only a program the checker verified can be loaded"),
            Self::Runtime(d) | Self::Unsupported(d) => f.write_str(&d.message),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<ArtifactError> for LoadError {
    fn from(e: ArtifactError) -> Self {
        Self::Artifact(e)
    }
}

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
    /// This implementation cannot do it yet: the run reached a construct the runtime
    /// does not implement.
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
