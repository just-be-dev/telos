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
    /// Discard a normal value at a Unit destination.
    Discard,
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
            Self::Discard => &[],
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
    /// A partial `catch` (§8.4), at the span of the whole `catch` expression: its
    /// success value and recovery values are wrapped in `Ok`, an uncovered occurrence
    /// becomes `Err`. Always [`Wrap::Ok`].
    Recovery,
    /// The early None exit of `?`, independent of completion of its present payload.
    Absence,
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

/// The completion projection a call passes for the full row of its callee (spec
/// §5.8.1, `-> B ..R`): the layers the callee's `*` consumes and its normally
/// completing tails add back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowShape {
    /// A concrete projection: the constructors around the payload (`None`: none).
    Known(Option<Wrap>),
    /// The row of the calling function itself, forwarded.
    Inherited,
}

/// The evidence a call of a full-row function passes (see [`RowShape`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowEvidence {
    /// The call's `(`: [`telos_syntax::ast::Expr::anchor`] of the call.
    pub span: Span,
    /// The projection.
    pub shape: RowShape,
}

/// What checking decided about the program beyond accepting it: the data a runtime
/// needs to run it as the spec says (§8.3.3: "Record that decision in the elaborated
/// body").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Elaboration {
    /// Completions, sorted by span.
    pub insertions: Vec<Insertion>,
    /// Functions declared `-> B ..R`: they take the row's projection as evidence.
    pub row_functions: Vec<String>,
    /// The evidence each call of one passes, sorted by span.
    pub evidence: Vec<RowEvidence>,
    /// Tails completed by adding back the layers of the function's evidence.
    pub row_tails: Vec<Span>,
    /// Requirements routed to canonical implementations or rebound evidence (spec
    /// §5.6.1), sorted by span.
    pub canonical: Vec<CanonicalWrap>,
    /// Concrete field selections for canonical implementations and direct calls.
    pub(crate) labels: Vec<LabelUse>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LabelUse {
    pub owner: String,
    pub field: String,
    pub call: Option<Span>,
}

impl LabelUse {
    pub(crate) fn specialized(&self) -> String {
        format!("{}#field#{}", self.owner, self.field)
    }
}

/// A call or operation request whose evidence the checker routes (spec §5.6.1): the
/// runtime evaluates its operands, then runs it inside `layers`, the first innermost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalWrap {
    /// [`telos_syntax::ast::Expr::anchor`] of the call (or of a nullary request).
    pub span: Span,
    /// The installations around it, innermost first.
    pub layers: Vec<EvidenceLayer>,
}

/// One installation the checker adds around a routed requirement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvidenceLayer {
    /// A fresh installation of the canonical implementation with this declaration name.
    Canonical(String),
    /// Adapt a function value to a callable parameter's evidence layout.
    Adapter {
        /// Number of ordinary arguments.
        arity: usize,
        /// Incoming slot and corresponding slot expected by the function value.
        mapping: Vec<(String, String)>,
    },
    /// Capture a canonical installation once for all slots that share its key.
    Bind {
        /// Canonical declaration.
        name: String,
        /// Local evidence binding.
        alias: String,
    },
    /// Tie a prerequisite to an enclosing canonical request once installed.
    Recursive {
        /// Enclosing canonical binding.
        alias: String,
        /// Prerequisite slot.
        slot: String,
    },
    /// Supply a captured canonical installation to one implicit parameter.
    Forward {
        /// Local evidence binding.
        alias: String,
        /// Destination slot.
        slot: String,
    },
    /// Rebind `effect` (and only it) to an evidence the requirement would otherwise not
    /// reach because a nearer installation of the same effect provides another
    /// instance (`Display<Int?>` around a request for `Display<Int>`).
    Rebind {
        /// The evidence.
        source: EvidenceSource,
        /// The effect it is rebound for.
        effect: String,
    },
}

/// Where a rebound evidence comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EvidenceSource {
    /// The installation of `effect` by the `given` whose
    /// [`telos_syntax::ast::Expr::anchor`] is this span.
    With(Span, String),
    /// The implementation of `effect` supplied when the body starting at this span was
    /// entered: a function body block, or an implementation clause body.
    Incoming(Span, String),
}

impl Elaboration {
    /// The completion of the tail at `span`, if the checker decided one.
    #[must_use]
    pub fn insertion_at(&self, span: Span) -> Option<&Insertion> {
        self.insertions.iter().find(|i| i.span == span)
    }
}

/// What a top-level declaration is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeclKind {
    /// `fn name(...)`.
    Function,
    /// `impl name(...) for Effect`.
    Implementation,
    /// `machine name(...) for Effect`.
    Machine,
}

/// A family whose members must be known at a direct call (§5.6.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    /// Zero-based index of the parameter carrying the family.
    pub parameter: usize,
    /// True for packed requests, false for tagged unions.
    pub packed: bool,
    /// Per-member instances with rigid Payload and Answer placeholders.
    pub instances: Vec<String>,
}

/// The checked interface of a top-level declaration: what a loader needs to call or
/// install it without re-checking its body (§5 "Inference and interfaces", item 4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// Function, implementation or machine.
    pub kind: DeclKind,
    /// The type, as in [`CheckReport::types`].
    pub ty: String,
    /// The parameter types (configuration parameters for handlers).
    pub params: Vec<String>,
    /// The result type of a function; `None` for handlers.
    pub result: Option<String>,
    /// The effect an implementation or machine handles.
    pub effect: Option<String>,
    /// The requirement row, sorted: for a function, the implicit implementations a call
    /// needs (beyond what its callbacks need, see `callback_params`); for a handler,
    /// what its setup and clauses need where it is installed. Captured private cells
    /// that may outlive the call show as `Heap`.
    pub requires: Vec<String>,
    /// Conditional requirements and the parameter determining them.
    pub member_row: Option<MemberRow>,
    /// All independent member folds in first-use order.
    pub member_rows: Vec<MemberRow>,
    /// The written `requires` bound, if any (`Some(vec![])` for `requires {}`).
    pub declared: Option<Vec<String>>,
    /// The parameters (by index) whose callbacks' requirements become requirements of
    /// a call: the row is polymorphic in them (`fn apply(f) { f() }`).
    pub callback_params: Vec<usize>,
    /// The parameters as data: names, checked types and written annotations
    /// (configuration parameters for handlers). Variables are named consistently
    /// across `fields`, `result_type` and `instances`.
    pub fields: Vec<crate::interface::Field>,
    /// The result type of a function as data; `None` for handlers.
    pub result_type: Option<crate::interface::TypeTerm>,
    /// The written result annotation, if any.
    pub written_result: Option<String>,
    /// The type variables of the signature, in order of appearance.
    pub type_vars: Vec<String>,
    /// The instances of generic effects in the requirement row (written, or exported
    /// by inference), in row order.
    pub instances: Vec<crate::interface::Instance>,
}

/// The result of [`check`](crate::check).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    /// Derived from the diagnostics with [`Status::of`].
    pub status: Status,
    /// Every finding, sorted by position (diagnostics without a span first).
    pub diagnostics: Vec<Diagnostic>,
    /// The type of each top-level function, `impl` and machine, e.g.
    /// `fn(Int) -> Result<Int, NotFound>`. Requirement rows are not included; they are
    /// in [`signatures`](Self::signatures).
    pub types: BTreeMap<String, String>,
    /// The interface of each top-level function, `impl` and machine, including its
    /// requirement row. Present for every name in `types`.
    pub signatures: BTreeMap<String, Signature>,
    /// The completions the runtime must apply.
    pub elaboration: Elaboration,
    /// `mut` cells promoted to persistent cells (spec §5.2), by the span of the
    /// binding's name: a hook for cleanup and concurrency checks.
    pub promoted: BTreeMap<telos_core::Span, crate::capture::Promotion>,
    /// The effects, unions, aliases and errors as data, for host contracts.
    pub interfaces: crate::interface::Interfaces,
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

    /// The requirement row of a top-level declaration (see [`Signature::requires`]).
    #[must_use]
    pub fn requirements(&self, name: &str) -> Option<&[String]> {
        self.signatures.get(name).map(|s| s.requires.as_slice())
    }

    /// The parts the checker did not establish.
    pub fn incompletes(&self) -> impl Iterator<Item = &Diagnostic> {
        self.with_severity(Severity::Incomplete)
    }
}
