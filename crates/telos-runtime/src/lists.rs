//! Indexed lists (spec §5.3.1): `List.filled`, `List.get`, `List.length` and the bounds rule shared
//! by reads `xs[i]` and indexed places `xs[i] = v` ([`data::check_place`]).
//!
//! An index is in range when `0 <= i < length`; anything else, including a negative
//! index or one beyond the host's integers, is the defect [`codes::INDEX_OUT_OF_RANGE`]
//! at the `[`. Indices never count from the end, clamp or wrap. A negative count in
//! `List.filled` is the defect [`codes::NEGATIVE_COUNT`] at the call; a count over
//! [`Limits::max_list_items`](crate::Limits::max_list_items), or one the host cannot
//! allocate, ends the run with [`codes::LIST_LIMIT`] (an execution limit, §2.5).
//!
//! [`data::check_place`]: crate::data::check_place

use telos_core::{Diagnostic, Span};

use crate::codes;
use crate::int::Int;
use crate::machine::defect;
use crate::value::{Value, format_value};

/// The position `index` selects in a list of `len` items, if it is in range.
pub(crate) fn position(index: &Int, len: usize) -> Option<usize> {
    let i = usize::try_from(index.to_i64()?).ok()?;
    (i < len).then_some(i)
}

/// The position `index` selects in `items`, or the out-of-range defect at `open`.
pub(crate) fn checked_position(
    items: &[Value],
    index: &Value,
    open: Span,
) -> Result<usize, Diagnostic> {
    let Value::Int(i) = index else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!("A list index must be an Int, got {}", format_value(index)),
            Some(open),
        ));
    };
    position(i, items.len()).ok_or_else(|| {
        defect(
            codes::INDEX_OUT_OF_RANGE,
            format!("Index {i} is out of range for a list of length {}", items.len()),
            Some(open),
        )
    })
}

/// `list[index]`: the element, or a defect at `open` (the `[`).
pub(crate) fn read(list: &Value, index: &Value, open: Span) -> Result<Value, Diagnostic> {
    let Value::List(t) = list else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!("Cannot index {}; only a List is indexable", format_value(list)),
            Some(open),
        ));
    };
    let at = checked_position(t.items(), index, open)?;
    Ok(t.items()[at].clone())
}

/// `List.get(list, index)`: `Some(element)` in range, `None` for any other `Int`.
pub(crate) fn get(list: &Value, index: &Value, site: Option<Span>) -> Result<Value, Diagnostic> {
    let (Value::List(t), Value::Int(i)) = (list, index) else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!(
                "List.get expects a List and an Int, got {} and {}",
                format_value(list),
                format_value(index)
            ),
            site,
        ));
    };
    Ok(match position(i, t.items().len()) {
        Some(at) => Value::some(t.items()[at].clone()),
        None => Value::none(),
    })
}

/// `List.length(list)`: the number of items.
pub(crate) fn length(list: &Value, site: Option<Span>) -> Result<Value, Diagnostic> {
    let Value::List(t) = list else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!("List.length expects a List, got {}", format_value(list)),
            site,
        ));
    };
    Ok(Value::Int(Int::from(i64::try_from(t.items().len()).unwrap_or(i64::MAX))))
}

/// `List.filled(count, value)`: `count` copies of `value`, at most `max` items.
pub(crate) fn filled(
    count: &Value,
    value: Value,
    max: usize,
    site: Option<Span>,
) -> Result<Value, Diagnostic> {
    let Value::Int(n) = count else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!("List.filled expects an Int count, got {}", format_value(count)),
            site,
        ));
    };
    if n.is_negative() {
        return Err(defect(
            codes::NEGATIVE_COUNT,
            format!("List.filled needs a count of at least 0, got {n}"),
            site,
        ));
    }
    let too_many = || {
        defect(
            codes::LIST_LIMIT,
            format!("List.filled({n}, ...) exceeds the run's limit of {max} list items"),
            site,
        )
    };
    let n = n.to_i64().and_then(|n| usize::try_from(n).ok()).ok_or_else(too_many)?;
    if n > max {
        return Err(too_many());
    }
    let mut items: Vec<Value> = Vec::new();
    if items.try_reserve_exact(n).is_err() {
        return Err(defect(
            codes::LIST_LIMIT,
            format!("Out of memory: the host could not allocate a list of {n} items"),
            site,
        ));
    }
    items.resize(n, value);
    Ok(Value::list(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(n: i64) -> Value {
        Value::int(n)
    }

    #[test]
    fn positions_never_wrap_or_clamp() {
        assert_eq!(position(&Int::from(0), 3), Some(0));
        assert_eq!(position(&Int::from(2), 3), Some(2));
        assert_eq!(position(&Int::from(3), 3), None);
        assert_eq!(position(&Int::from(-1), 3), None);
        assert_eq!(position(&Int::from(i64::MIN), 3), None);
        assert_eq!(position(&Int::from(0), 0), None);
    }

    #[test]
    fn filled_guards_negative_and_huge_counts() {
        let span = Some(Span::new(0, 1));
        let ok = filled(&int(3), int(0), 10, span).expect("filled");
        assert_eq!(format_value(&ok), "[0, 0, 0]");
        let empty = filled(&int(0), int(0), 10, span).expect("filled");
        assert_eq!(format_value(&empty), "[]");
        let neg = filled(&int(-1), int(0), 10, span).expect_err("negative");
        assert_eq!(neg.code, codes::NEGATIVE_COUNT);
        let big = filled(&int(11), int(0), 10, span).expect_err("over the limit");
        assert_eq!(big.code, codes::LIST_LIMIT);
        let huge = filled(&int(i64::MAX), int(0), usize::MAX, span).expect_err("unallocatable");
        assert_eq!(huge.code, codes::LIST_LIMIT);
    }
}
