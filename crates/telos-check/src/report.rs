//! The result of checking: status, diagnostics, declaration types and the elaboration
//! the runtime needs (§8.3.2 completions).

use std::collections::BTreeMap;
use std::fmt;

use telos_core::{Diagnostic, Severity, Span};

/// The outcome of a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    /// Every construct was checked and no error was found.
    Verified,
    /// No error, but at least one part was not established (an `incomplete` diagnostic).
    Incomplete,
    /// At least one error.
    Rejected,
}

impl Status {
    /// The status of a set of diagnostics: `rejected` if any is an error, otherwise
    /// `incomplete` if any is incomplete, otherwise `verified`. Warnings do not count.
    #[must_use]
    pub fn of(diagnostics: &[Diagnostic]) -> Self {
        if diagnostics.iter().any(|d| d.severity == Severity::Error) {
            Self::Rejected
        } else if diagnostics.iter().any(|d| d.severity == Severity::Incomplete) {
            Self::Incomplete
        } else {
            Self::Verified
        }
    }

    /// `verified`, `incomplete` or `rejected`, as the TypeScript `CheckStatus`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Incomplete => "incomplete",
            Self::Rejected => "rejected",
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The constructors the checker decided to add around a completing value (§8.3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wrap {
    /// `Ok(x)`.
    Ok,
    /// `Some(x)`.
    Some,
    /// `Ok(Some(x))`.
    OkSome,
}

impl Wrap {
    /// The constructors from the outside in, e.g. `["Ok", "Some"]`.
    #[must_use]
    pub const fn constructors(self) -> &'static [&'static str] {
        match self {
            Self::Ok => &["Ok"],
            Self::Some => &["Some"],
            Self::OkSome => &["Ok", "Some"],
        }
    }
}

/// Which part of the value at an [`Insertion`]'s span is wrapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// The value of the expression itself: a tail of a function, closure or returning
    /// operation clause.
    Value,
    /// The reply of a machine transition: the expression yields `(next state, reply)`
    /// and the reply is wrapped before it answers the operation.
    Reply,
}

/// One completion decided by the checker. The runtime must apply exactly these and no
/// others: an unannotated body is never wrapped by looking at the value at run time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Insertion {
    /// The tail expression. Nodes the parser builds for a pipe share the operator's
    /// span; they also share the value, so wrapping any of them is the same.
    pub span: Span,
    /// The constructors to add.
    pub wrap: Wrap,
    /// What is wrapped.
    pub target: Target,
}

/// What checking decided about the program beyond accepting it: the data a runtime
/// needs to run it as the spec says (§8.3.3: "Record that decision in the elaborated
/// body").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Elaboration {
    /// Completions, sorted by span.
    pub insertions: Vec<Insertion>,
}

impl Elaboration {
    /// The completion of the tail at `span`, if the checker decided one.
    #[must_use]
    pub fn insertion_at(&self, span: Span) -> Option<&Insertion> {
        self.insertions.iter().find(|i| i.span == span)
    }
}

/// The result of [`check`](crate::check).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    /// Derived from the diagnostics with [`Status::of`].
    pub status: Status,
    /// Every finding, sorted by position (diagnostics without a span first).
    pub diagnostics: Vec<Diagnostic>,
    /// The type of each top-level function, `impl` and machine, e.g.
    /// `fn(Int) -> Result<Int, NotFound>`. Requirement rows are not included.
    pub types: BTreeMap<String, String>,
    /// The completions the runtime must apply.
    pub elaboration: Elaboration,
}

impl CheckReport {
    /// The diagnostics of one severity.
    pub fn with_severity(&self, severity: Severity) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(move |d| d.severity == severity)
    }

    /// The errors.
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.with_severity(Severity::Error)
    }

    /// The parts the checker did not establish.
    pub fn incompletes(&self) -> impl Iterator<Item = &Diagnostic> {
        self.with_severity(Severity::Incomplete)
    }
}
