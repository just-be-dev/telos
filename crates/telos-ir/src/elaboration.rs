//! The checker's decisions the runtime executes: type-directed completion of
//! normally completing tails (spec §8.3.2) and full computation rows (§5.8.1).
//!
//! The checker decides, for each tail of a function, closure, returning operation
//! clause or machine transition, whether its value is wrapped in `Ok`, `Some` or
//! `Ok(Some(..))` (§8.3.2–8.3.3: "Record that decision in the elaborated body"). A
//! checked program carries exactly those [`Insertion`]s; the runtime applies them and
//! no others.
//!
//! An insertion is identified by the span of the tail expression
//! ([`Expr::span`](crate::ast::Expr::span), not its anchor), as the checker records
//! it: the final expression of a block, each arm of a tail `if` or `match`, a final
//! `let` or assignment statement (its statement span; the value is `()`), an empty
//! block (its span) and, for [`Target::Reply`], a machine clause body.

use std::collections::{HashMap, HashSet};

use telos_core::Span;

/// The constructors added around a completing value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wrap {
    /// `Ok(x)`.
    Ok,
    /// `Some(x)`.
    Some,
    /// `Ok(Some(x))`.
    OkSome,
    /// Evaluate the selected tail and return Unit.
    Discard,
}

/// Which part of the value at an [`Insertion`]'s span is wrapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// The value itself: a tail of a function, closure or returning operation clause.
    Value,
    /// The reply of a machine transition: the expression yields `(next state, reply)`
    /// and the reply is wrapped.
    Reply,
    /// A partial `catch` (§8.4), at the span of the whole `catch` expression: its
    /// success value and recovery arm values are wrapped in `Ok` and an uncovered
    /// occurrence becomes `Err`. The wrap is always [`Wrap::Ok`].
    Recovery,
    /// The early None exit of `?`, independent of completion of its present payload.
    Absence,
}

/// One completion decided by the checker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Insertion {
    /// The tail expression.
    pub span: Span,
    /// The constructors to add.
    pub wrap: Wrap,
    /// What is wrapped.
    pub target: Target,
}

/// What a call of a full-row function passes for the row (spec §5.8.1, `-> B ..R`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowArg {
    /// A concrete completion projection: the constructors around the payload.
    Known(Option<Wrap>),
    /// The calling function's own row, forwarded.
    Inherited,
}

/// The checker's decisions about full computation rows (spec §5.8.1–5.8.2). A
/// function declared `-> B ..R` takes the row's projection as a hidden last argument
/// (a parameter no program can name); `*` and its completing tails read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    /// The full-row functions, by name.
    pub functions: HashSet<String>,
    /// The evidence each call of one passes, by the call's anchor.
    pub evidence: HashMap<Span, RowArg>,
    /// The tails completed by adding the layers of the function's evidence.
    pub tails: HashSet<Span>,
}

/// How the runtime completes the tails of a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Completion {
    /// Exactly these insertions, decided by the checker (§8.3.2). Nothing is decided
    /// by looking at a value at run time.
    Checked(Vec<Insertion>),
    /// No checker decided: the runtime wraps by the TypeScript reference's run-time
    /// rule. Only for programs prepared without the checker gate (the runtime's own
    /// tests and the evaluation corpus).
    Inferred,
}
