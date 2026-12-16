//! Traversal views (spec §2.3.8): `Range.by(range, step)` and `String.scalars(text)`,
//! and the built-in steps of the standard `Iterate` and `Reverse` implementations
//! (`reversed(source)` is a prelude function whose view the standard `Reverse`
//! implementations traverse).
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

/// The integers the reverse traversal of a range or `Range.by` view visits, as
/// `(start, bound, step)` with a negative `step`: from the last item of the ascending
/// traversal down to the first bound. `None` for any other source.
pub(crate) fn descending(source: &Value) -> Option<(Int, Int, Int)> {
    let (range, step) = match source {
        Value::Range(r) => (&**r, Int::from(1)),
        Value::View(v) => match &**v {
            View::Stepped { range, step } => (range, step.clone()),
            View::Scalars(_) => return None,
        },
        _ => return None,
    };
    // The last item of the ascending traversal: first + ⌊(last - first) / step⌋ * step.
    let start = if range.first > range.last {
        range.last.clone()
    } else {
        let span = range.last.sub(&range.first);
        let count = span.div(&step).unwrap_or_else(|| Int::from(0));
        range.first.add(&count.mul(&step))
    };
    Some((start, range.first.clone(), step.neg()))
}

/// The first state of the standard reverse traversal of `source` (the standard
/// `Reverse` implementations' `Start`, spec §2.3.8): the last index of a list (`-1`
/// when it is empty), the last item of a range or a `Range.by` view.
pub(crate) fn reverse_start(source: &Value, site: Option<Span>) -> Result<Value, Diagnostic> {
    if let Value::List(list) = source {
        let last = i64::try_from(list.items().len()).unwrap_or(i64::MAX) - 1;
        return Ok(Value::Int(Int::from(last)));
    }
    match descending(source) {
        Some((start, bound, _)) if start >= bound => Ok(Value::Int(start)),
        Some((_, bound, _)) => Ok(Value::Int(bound.sub(&Int::from(1)))),
        None => Err(not_reversible(source, site)),
    }
}

/// The step of the standard reverse traversal of `source` from `state`:
/// `Some((item, previous state))`, or `None` once `state` is before the first item.
pub(crate) fn reverse_step(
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
    let stepped = |item: Value, next: Int| Value::some(Value::tuple(vec![item, Value::Int(next)]));
    if let Value::List(list) = source {
        let item = state
            .to_i64()
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| list.items().get(i).cloned());
        return Ok(item.map_or_else(Value::none, |item| stepped(item, state.sub(&Int::from(1)))));
    }
    match descending(source) {
        Some((_, bound, _)) if *state < bound => Ok(Value::none()),
        Some((_, _, step)) => Ok(stepped(Value::Int(state.clone()), state.add(&step))),
        None => Err(not_reversible(source, site)),
    }
}

fn not_reversible(source: &Value, site: Option<Span>) -> Diagnostic {
    defect(
        codes::TYPE_MISMATCH,
        format!(
            "reversed expects a list, a Range or a Range.by view, got {}",
            format_value(source)
        ),
        site,
    )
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

    /// The items of a reverse traversal, through its built-in start and step.
    fn backwards(source: &Value) -> Vec<i64> {
        let mut state = reverse_start(source, None).expect("reversible");
        let mut out = Vec::new();
        loop {
            let step = reverse_step(source, &state, None).expect("a step");
            let Value::Variant(v) = &step else { panic!("an option") };
            let Some(Value::Tuple(pair)) = v.fields().first() else { break };
            let [Value::Int(item), next] = pair.items() else { panic!("a pair") };
            out.push(item.to_i64().expect("small"));
            state = next.clone();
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
        assert_eq!(backwards(&range(1, 4)), [4, 3, 2, 1]);
        assert_eq!(backwards(&range(4, 1)), Vec::<i64>::new());
        assert_eq!(backwards(&by(range(1, 8), 3)), [7, 4, 1]);
        assert_eq!(backwards(&by(range(-7, -1), 3)), [-1, -4, -7]);
        let list = Value::list(vec![Value::int(1), Value::int(2)]);
        assert_eq!(backwards(&list), [2, 1]);
        assert_eq!(backwards(&Value::list(Vec::new())), Vec::<i64>::new());
    }

    #[test]
    fn invalid_steps_and_sources_are_defects() {
        for step in [0, -1] {
            let d = range_by(&range(1, 3), &Value::int(step), None).expect_err("defect");
            assert_eq!(d.code, codes::INVALID_STEP);
        }
        assert_eq!(
            reverse_start(&Value::int(1), None).expect_err("defect").code,
            codes::TYPE_MISMATCH
        );
        let text = scalars(&Value::str("ab"), None).expect("ok");
        assert_eq!(format_value(&text), r#"String.scalars("ab")"#);
        assert_eq!(scalars(&Value::int(1), None).expect_err("defect").code, codes::TYPE_MISMATCH);
    }
}
