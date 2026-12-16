//! Traversal views (spec §2.3.8): `Range.by(range, step)`, `reversed(source)` and
//! `String.scalars(text)`.
//!
//! A view holds its source's bounds or text and nothing else: building one costs the
//! same for `1..8` as for `1..1000000000000`, and `for` computes each item from the
//! previous one ([`View::progression`], the loop's `LoopPhase::Count` and
//! `LoopPhase::Scalars`). A step of zero or less is the defect
//! [`codes::INVALID_STEP`] at the `Range.by` call, before any loop runs.

use std::rc::Rc;

use telos_core::{Diagnostic, Span};

use crate::Int;
use crate::codes;
use crate::machine::defect;
use crate::value::{Value, View, format_value};

/// `Range.by(range, step)`: every `step`-th `Int` of `range` from its first bound.
pub(crate) fn range_by(
    range: &Value,
    step: &Value,
    site: Option<Span>,
) -> Result<Value, Diagnostic> {
    let (Value::Range(r), Value::Int(step)) = (range, step) else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!(
                "Range.by expects a Range and an Int step, got {} and {}",
                format_value(range),
                format_value(step)
            ),
            site,
        ));
    };
    if step.is_negative() || step.is_zero() {
        let hint =
            if step.is_zero() { "" } else { "; to count down, use reversed(Range.by(range, n))" };
        return Err(defect(
            codes::INVALID_STEP,
            format!("Range.by needs a step of at least 1, got {step}{hint}"),
            site,
        ));
    }
    Ok(Value::View(Rc::new(View::Stepped { range: (**r).clone(), step: step.clone() })))
}

/// `reversed(source)`: the items of a range or a `Range.by` view, last first.
pub(crate) fn reversed(source: &Value, site: Option<Span>) -> Result<Value, Diagnostic> {
    let view = match source {
        Value::Range(r) => View::Reversed { range: (**r).clone(), step: None },
        Value::View(v) => match &**v {
            View::Stepped { range, step } => {
                View::Reversed { range: range.clone(), step: Some(step.clone()) }
            }
            _ => return Err(not_reversible(source, site)),
        },
        _ => return Err(not_reversible(source, site)),
    };
    Ok(Value::View(Rc::new(view)))
}

fn not_reversible(source: &Value, site: Option<Span>) -> Diagnostic {
    defect(
        codes::TYPE_MISMATCH,
        format!("reversed expects a Range or a Range.by view, got {}", format_value(source)),
        site,
    )
}

/// `String.scalars(text)`: the Unicode scalar values of `text`.
pub(crate) fn scalars(text: &Value, site: Option<Span>) -> Result<Value, Diagnostic> {
    let Value::Str(s) = text else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!("String.scalars expects a String, got {}", format_value(text)),
            site,
        ));
    };
    Ok(Value::View(Rc::new(View::Scalars(Rc::clone(s)))))
}

/// The first state of the standard traversal of `source` (the `std/iterate`
/// implementations' `Start`, iteration design D.9): `0` for a list (an index) or the
/// scalars of a string (a byte offset), the first `Int` of a range or an `Int` view.
pub(crate) fn traversal_start(source: &Value, site: Option<Span>) -> Result<Value, Diagnostic> {
    match source {
        Value::List(_) => Ok(Value::Int(Int::from(0))),
        Value::Range(r) => Ok(Value::Int(r.first.clone())),
        Value::View(view) => match view.progression() {
            Some((start, ..)) => Ok(Value::Int(start)),
            None => Ok(Value::Int(Int::from(0))),
        },
        other => Err(not_traversable(other, site)),
    }
}

/// The step of the standard traversal of `source` from `state`: `Some((item, next
/// state))`, or `None` at its end (the `std/iterate` implementations' `Next`). Each
/// item is the one `for`'s built-in traversal binds.
pub(crate) fn traversal_step(
    source: &Value,
    state: &Value,
    site: Option<Span>,
) -> Result<Value, Diagnostic> {
    let Value::Int(state) = state else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!("a traversal state must be an Int, got {}", format_value(state)),
            site,
        ));
    };
    let one = Int::from(1);
    let stepped = |item: Value, next: Int| Value::some(Value::tuple(vec![item, Value::Int(next)]));
    let counted = |bound: &Int, step: &Int| {
        let past = if step.is_negative() { state < bound } else { state > bound };
        if past { Value::none() } else { stepped(Value::Int(state.clone()), state.add(step)) }
    };
    match source {
        Value::List(list) => {
            let item = state
                .to_i64()
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| list.items().get(i).cloned());
            Ok(item.map_or_else(Value::none, |item| stepped(item, state.add(&one))))
        }
        Value::Range(r) => Ok(counted(&r.last, &one)),
        Value::View(view) => match (view.progression(), &**view) {
            (Some((_, bound, step)), _) => Ok(counted(&bound, &step)),
            (None, View::Scalars(text)) => {
                let at = state.to_i64().and_then(|i| usize::try_from(i).ok()).unwrap_or(usize::MAX);
                let Some(ch) = text.get(at..).and_then(|rest| rest.chars().next()) else {
                    return Ok(Value::none());
                };
                let end = at + ch.len_utf8();
                let next = Int::from(i64::try_from(end).unwrap_or(i64::MAX));
                Ok(stepped(Value::str(&text[at..end]), next))
            }
            (None, _) => Err(not_traversable(source, site)),
        },
        other => Err(not_traversable(other, site)),
    }
}

fn not_traversable(source: &Value, site: Option<Span>) -> Diagnostic {
    defect(
        codes::TYPE_MISMATCH,
        format!("not a standard traversal source: {}", format_value(source)),
        site,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::int::Int;
    use crate::value::IntRange;

    fn range(first: i64, last: i64) -> Value {
        Value::Range(Rc::new(IntRange { first: Int::from(first), last: Int::from(last) }))
    }

    /// The items of an `Int` view, as the loop computes them.
    fn items(view: &Value) -> Vec<i64> {
        let Value::View(v) = view else { panic!("not a view") };
        let (mut next, bound, step) = v.progression().expect("an Int view");
        let mut out = Vec::new();
        while if step.is_negative() { next >= bound } else { next <= bound } {
            out.push(next.to_i64().expect("small"));
            next = next.add(&step);
        }
        out
    }

    #[test]
    fn stepped_and_reversed_progressions() {
        let by = |r, s: i64| range_by(&r, &Value::int(s), None).expect("valid");
        assert_eq!(items(&by(range(1, 8), 2)), [1, 3, 5, 7]);
        assert_eq!(items(&by(range(1, 7), 2)), [1, 3, 5, 7]);
        assert_eq!(items(&by(range(1, 8), 100)), [1]);
        assert_eq!(items(&by(range(5, 5), 3)), [5]);
        assert_eq!(items(&by(range(8, 1), 2)), Vec::<i64>::new());
        assert_eq!(items(&reversed(&range(1, 4), None).expect("ok")), [4, 3, 2, 1]);
        assert_eq!(items(&reversed(&range(4, 1), None).expect("ok")), Vec::<i64>::new());
        let rev = reversed(&by(range(1, 8), 3), None).expect("ok");
        assert_eq!(items(&rev), [7, 4, 1]);
        assert_eq!(items(&reversed(&by(range(-7, -1), 3), None).expect("ok")), [-1, -4, -7]);
        assert_eq!(format_value(&rev), "reversed(Range.by(1..8, 3))");
    }

    #[test]
    fn invalid_steps_and_sources_are_defects() {
        for step in [0, -1] {
            let d = range_by(&range(1, 3), &Value::int(step), None).expect_err("defect");
            assert_eq!(d.code, codes::INVALID_STEP);
        }
        let twice = reversed(&range(1, 3), None).expect("ok");
        assert_eq!(reversed(&twice, None).expect_err("defect").code, codes::TYPE_MISMATCH);
        let text = scalars(&Value::str("ab"), None).expect("ok");
        assert_eq!(format_value(&text), r#"String.scalars("ab")"#);
        assert_eq!(scalars(&Value::int(1), None).expect_err("defect").code, codes::TYPE_MISMATCH);
    }
}
