//! Type-directed completion of normally completing tails (spec §8.3.2): how the
//! runtime applies the checker's decisions.
//!
//! The decisions themselves ([`Insertion`], [`Wrap`], [`Target`], [`Rows`],
//! [`RowArg`]) are part of the checked program ([`telos_ir::elaboration`]) and
//! re-exported here. A program loaded with
//! [`Program::load_checked`](crate::Program::load_checked) under
//! [`Completion::Checked`](telos_ir::Completion::Checked) applies exactly those
//! insertions and no others: nothing is decided by looking at a value at run time,
//! and the reference's run-time `Ok`-wrapping (the crate's `fallible` analysis) is
//! off.

use std::collections::HashMap;

use telos_core::Span;

pub use telos_ir::elaboration::{Insertion, RowArg, Rows, Target, Wrap};

use crate::value::Value;

/// Adding a [`Wrap`]'s constructors to a runtime value.
pub trait Apply {
    /// `value` with the constructors added.
    #[must_use]
    fn apply(self, value: Value) -> Value;
}

impl Apply for Wrap {
    fn apply(self, value: Value) -> Value {
        match self {
            Self::Discard => Value::Unit,
            Self::Ok => Value::ok(value),
            Self::Some => Value::some(value),
            Self::OkSome => Value::ok(Value::some(value)),
        }
    }
}

/// `value`, a tail's value, with an insertion applied: for [`Target::Reply`], to the
/// second item of a `(next state, reply)` pair. `Err(value)` when the value is not
/// such a pair.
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

/// The name of the hidden parameter holding a full-row function's evidence. Not a
/// valid identifier, so no program can name it.
pub(crate) const ROW_PARAM: &str = "%row";

/// Row evidence (a [`RowArg::Known`] projection) as a runtime value.
pub(crate) fn encode(wrap: Option<Wrap>) -> Value {
    Value::str(match wrap {
        None => "",
        Some(Wrap::Discard) => "Discard",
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
        "Discard" => Some(Some(Wrap::Discard)),
        "Ok" => Some(Some(Wrap::Ok)),
        "Some" => Some(Some(Wrap::Some)),
        "OkSome" => Some(Some(Wrap::OkSome)),
        _ => None,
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
    pub(crate) fn of(completion: &telos_ir::Completion) -> Self {
        match completion {
            telos_ir::Completion::Checked(insertions) => {
                Self::elaborated(insertions.iter().copied())
            }
            telos_ir::Completion::Inferred => Self::Inferred,
        }
    }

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
        let done = complete(Wrap::OkSome, Target::Reply, pair).expect("a pair");
        assert_eq!(format_value(&done), "(5, Ok(Some(4)))");
        let not_pair = complete(Wrap::Ok, Target::Reply, Value::int(1));
        assert!(not_pair.is_err());
        let value = complete(Wrap::Some, Target::Value, Value::Unit).expect("any");
        assert_eq!(format_value(&value), "Some(())");
    }
}
