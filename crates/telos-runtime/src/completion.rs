//! Type-directed completion of normally completing tails (spec §8.3.2): the seam
//! between the static checker and the runtime.
//!
//! The checker decides, for each tail of a function, closure, returning operation
//! clause or machine transition, whether its value is wrapped in `Ok`, `Some` or
//! `Ok(Some(..))` (§8.3.2–8.3.3: "Record that decision in the elaborated body"). A
//! program loaded with [`Program::load_elaborated`](crate::Program::load_elaborated)
//! applies exactly those [`Insertion`]s and no others: nothing is decided by looking
//! at a value at run time, and the reference's run-time `Ok`-wrapping (the
//! crate's `fallible` analysis) is off.
//!
//! The types mirror `telos_check::{Insertion, Wrap, Target}` field for field, so a
//! checked load converts one into the other without this crate depending on the
//! checker:
//!
//! ```ignore
//! let insertions = loaded.elaboration().insertions.iter().map(|i| Insertion {
//!     span: i.span,
//!     wrap: match i.wrap { check::Wrap::Ok => Wrap::Ok, check::Wrap::Some => Wrap::Some, check::Wrap::OkSome => Wrap::OkSome },
//!     target: match i.target {
//!         check::Target::Value => Target::Value,
//!         check::Target::Reply => Target::Reply,
//!         check::Target::Recovery => Target::Recovery,
//!         check::Target::Absence => Target::Absence,
//!     },
//! });
//! let program = Program::load_elaborated(loaded.program(), insertions)?;
//! ```
//!
//! An insertion is identified by its target and the span of the tail expression
//! ([`telos_syntax::ast::Expr::span`], not its anchor), as the checker records it: the
//! final expression of a block, each arm of a tail `if` or `match`, a final `let` or
//! assignment statement (its statement span; the value is `()`), an empty block (its
//! span) and, for [`Target::Reply`], a machine clause body.

use std::collections::HashMap;

use telos_core::Span;

use crate::value::Value;

/// The constructors added around a completing value.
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
    /// `value` with the constructors added.
    #[must_use]
    pub fn apply(self, value: Value) -> Value {
        match self {
            Self::Ok => Value::ok(value),
            Self::Some => Value::some(value),
            Self::OkSome => Value::ok(Value::some(value)),
        }
    }
}

impl Insertion {
    /// `value`, the tail's value, with the insertion applied: for [`Target::Reply`],
    /// to the second item of a `(next state, reply)` pair. `Err(value)` when the
    /// value is not such a pair.
    pub(crate) fn complete(wrap: Wrap, target: Target, value: Value) -> Result<Value, Value> {
        match (target, value) {
            (Target::Value, value) => Ok(wrap.apply(value)),
            (Target::Reply, Value::Tuple(pair)) if pair.items().len() == 2 => {
                let mut items = pair.items().to_vec();
                let reply = items.pop().unwrap_or(Value::Unit);
                items.push(wrap.apply(reply));
                Ok(Value::tuple(items))
            }
            (Target::Reply | Target::Recovery | Target::Absence, other) => Err(other),
        }
    }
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

/// What a call of a full-row function passes for the row (spec §5.8.1, `-> B ..R`);
/// mirrors `telos_check::RowShape`.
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
#[derive(Clone, Debug, Default)]
pub struct Rows {
    /// The full-row functions, by name.
    pub functions: std::collections::HashSet<String>,
    /// The evidence each call of one passes, by the call's anchor.
    pub evidence: HashMap<Span, RowArg>,
    /// The tails completed by adding the layers of the function's evidence.
    pub tails: std::collections::HashSet<Span>,
}

/// The name of the hidden parameter holding a full-row function's evidence. Not a
/// valid identifier, so no program can name it.
pub(crate) const ROW_PARAM: &str = "%row";

impl RowArg {
    /// The evidence as a runtime value.
    pub(crate) fn encode(wrap: Option<Wrap>) -> Value {
        Value::str(match wrap {
            None => "",
            Some(Wrap::Ok) => "Ok",
            Some(Wrap::Some) => "Some",
            Some(Wrap::OkSome) => "OkSome",
        })
    }

    /// The projection an evidence value encodes; `None` for any other value.
    pub(crate) fn decode(value: &Value) -> Option<Option<Wrap>> {
        let Value::Str(s) = value else { return None };
        match &**s {
            "" => Some(None),
            "Ok" => Some(Some(Wrap::Ok)),
            "Some" => Some(Some(Wrap::Some)),
            "OkSome" => Some(Some(Wrap::OkSome)),
            _ => None,
        }
    }
}

/// How a loaded program completes function bodies.
#[derive(Debug, Default)]
pub(crate) enum Completions {
    /// No checker ran: the reference's run-time rule (`fallible`).
    #[default]
    Inferred,
    /// Exactly the checker's insertions, by tail span.
    Elaborated(HashMap<(Span, Target), Wrap>),
}

impl Completions {
    pub(crate) fn elaborated(insertions: impl IntoIterator<Item = Insertion>) -> Self {
        Self::Elaborated(insertions.into_iter().map(|i| ((i.span, i.target), i.wrap)).collect())
    }

    /// The insertion at a tail, if any. Always `None` when inferred.
    pub(crate) fn at(&self, span: Span, target: Target) -> Option<Wrap> {
        match self {
            Self::Inferred => None,
            Self::Elaborated(map) => map.get(&(span, target)).copied(),
        }
    }

    pub(crate) const fn is_elaborated(&self) -> bool {
        matches!(self, Self::Elaborated(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::format_value;

    #[test]
    fn a_reply_is_the_second_item_of_a_transition_pair() {
        let pair = Value::tuple(vec![Value::int(5), Value::int(4)]);
        let done = Insertion::complete(Wrap::OkSome, Target::Reply, pair).expect("a pair");
        assert_eq!(format_value(&done), "(5, Ok(Some(4)))");
        let not_pair = Insertion::complete(Wrap::Ok, Target::Reply, Value::int(1));
        assert!(not_pair.is_err());
        let value = Insertion::complete(Wrap::Some, Target::Value, Value::Unit).expect("any");
        assert_eq!(format_value(&value), "Some(())");
    }
}
