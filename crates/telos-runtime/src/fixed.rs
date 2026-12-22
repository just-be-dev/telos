//! Fixed-width integers (spec §2.3.9). Their values are [`Int`]s: the checker decides
//! the types, and the program carries them where the runtime must act on one, as
//! [`Node::Fit`](crate::ir::Node::Fit) around an operator and in [`Builtin::Fixed`]
//! for the functions called through a type's name.
//!
//! [`Builtin::Fixed`]: crate::builtins::Builtin::Fixed

use telos_core::{Diagnostic, Span};
use telos_ir::{FixedInt, FixedOp};

use crate::codes;
use crate::int::Int;
use crate::machine::defect;
use crate::value::{Value, format_value};

/// Whether `n` is a value of `t`.
#[inline]
pub(crate) fn holds(t: FixedInt, n: &Int) -> bool {
    match (t, n.to_i64()) {
        (FixedInt::Int64, small) => small.is_some(),
        (FixedInt::UInt64, Some(n)) => n >= 0,
        (FixedInt::UInt64, None) => n.to_i128().is_some_and(|n| t.holds(n)),
        // The limits of the narrower types fit an `i64`.
        #[allow(clippy::cast_possible_truncation)]
        (_, Some(n)) => t.min() as i64 <= n && n <= t.max() as i64,
        (_, None) => false,
    }
}

/// The exact result `value` of the operator at `span`, if `t` holds it.
///
/// # Errors
///
/// An integer-overflow defect.
#[inline]
pub(crate) fn fit(t: FixedInt, value: &Value, span: Span) -> Result<(), Diagnostic> {
    match value {
        Value::Int(n) if holds(t, n) => Ok(()),
        _ => Err(overflow(t, value, span)),
    }
}

#[cold]
fn overflow(t: FixedInt, value: &Value, span: Span) -> Diagnostic {
    defect(
        codes::INTEGER_OVERFLOW,
        format!(
            "The result {} does not fit {t}, which holds {} to {}",
            format_value(value),
            t.min(),
            t.max()
        ),
        Some(span),
    )
}

/// The function `op` of the type `t` (`None`: of `Int`, which has only `from`).
///
/// # Errors
///
/// A defect for a shift count outside the width, and for operands that are not
/// integers, which only an unchecked program can pass.
pub(crate) fn call(
    t: Option<FixedInt>,
    op: FixedOp,
    args: &[Value],
    site: Option<Span>,
) -> Result<Value, Diagnostic> {
    let owner = t.map_or("Int", FixedInt::name);
    let int = |i: usize| match args.get(i) {
        Some(Value::Int(n)) => Ok(n),
        other => Err(defect(
            codes::TYPE_MISMATCH,
            format!(
                "{owner}.{} expects an integer, got {}",
                op.name(),
                other.map_or_else(|| "nothing".to_owned(), format_value)
            ),
            site,
        )),
    };
    let x = int(0)?;
    // The checker let `from` through only where every value fits.
    let Some(t) = t else { return Ok(Value::Int(x.clone())) };
    let some = |n: Option<Int>| match n {
        Some(n) if holds(t, &n) => Value::some(Value::Int(n)),
        _ => Value::none(),
    };
    let wrapped = |n: &Int| Value::Int(Int::from_i128(t.wrap(n.low_bits())));
    // Bitwise operations work on the low 64 bits, where a negative value has its two's
    // complement form.
    let bits = |f: fn(i128, i128) -> i128| {
        Ok(Value::Int(Int::from_i128(t.wrap(f(x.low_bits(), int(1)?.low_bits())))))
    };
    Ok(match op {
        FixedOp::From => {
            let value = Value::Int(x.clone());
            if !holds(t, x) {
                return Err(overflow(t, &value, site.unwrap_or_default()));
            }
            value
        }
        FixedOp::CheckedFrom => some(Some(x.clone())),
        FixedOp::WrappingFrom => wrapped(x),
        FixedOp::WrappingAdd => wrapped(&x.add(int(1)?)),
        FixedOp::WrappingSub => wrapped(&x.sub(int(1)?)),
        FixedOp::WrappingMul => wrapped(&x.mul(int(1)?)),
        FixedOp::CheckedAdd => some(Some(x.add(int(1)?))),
        FixedOp::CheckedSub => some(Some(x.sub(int(1)?))),
        FixedOp::CheckedMul => some(Some(x.mul(int(1)?))),
        FixedOp::CheckedDiv => some(x.div(int(1)?)),
        FixedOp::BitAnd => bits(|a, b| a & b)?,
        FixedOp::BitOr => bits(|a, b| a | b)?,
        FixedOp::BitXor => bits(|a, b| a ^ b)?,
        FixedOp::BitNot => Value::Int(Int::from_i128(t.wrap(!x.low_bits()))),
        FixedOp::ShiftLeft | FixedOp::ShiftRight => {
            let count = int(1)?;
            let by = count.to_i64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n < t.bits());
            let Some(by) = by else {
                return Err(defect(
                    codes::INVALID_SHIFT,
                    format!("{t}.{} by {count}: a count is 0 to {}", op.name(), t.bits() - 1),
                    site,
                ));
            };
            // `wrap` gives the value itself, so `>>` fills with the sign of a signed one.
            let value = t.wrap(x.low_bits());
            let shifted = if op == FixedOp::ShiftLeft { value << by } else { value >> by };
            Value::Int(Int::from_i128(t.wrap(shifted)))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(n: i128) -> Value {
        Value::Int(Int::from_i128(n))
    }

    fn run(t: FixedInt, op: FixedOp, args: &[i128]) -> String {
        let args: Vec<Value> = args.iter().map(|n| int(*n)).collect();
        call(Some(t), op, &args, None).map_or_else(|d| d.code.to_string(), |v| format_value(&v))
    }

    #[test]
    fn sixty_four_bit_limits() {
        let max = i128::from(u64::MAX);
        let u64_ = FixedInt::UInt64;
        assert_eq!(run(u64_, FixedOp::WrappingMul, &[max, max]), "1");
        assert_eq!(run(u64_, FixedOp::CheckedMul, &[max, max]), "None");
        assert_eq!(run(u64_, FixedOp::BitNot, &[0]), max.to_string());
        assert_eq!(run(u64_, FixedOp::ShiftRight, &[max, 63]), "1");
        assert_eq!(run(u64_, FixedOp::ShiftLeft, &[max, 63]), (1_i128 << 63).to_string());
        assert_eq!(run(u64_, FixedOp::ShiftLeft, &[1, 64]), "invalid-shift");
        let min = i128::from(i64::MIN);
        assert_eq!(run(FixedInt::Int64, FixedOp::WrappingSub, &[min, 1]), i64::MAX.to_string());
        assert_eq!(run(FixedInt::Int64, FixedOp::CheckedDiv, &[min, -1]), "None");
        assert_eq!(run(FixedInt::Int8, FixedOp::ShiftRight, &[-128, 7]), "-1");
    }

    #[test]
    fn holds_agrees_with_the_type() {
        for t in FixedInt::ALL {
            for n in [t.min() - 1, t.min(), -1, 0, t.max(), t.max() + 1] {
                assert_eq!(holds(t, &Int::from_i128(n)), t.holds(n), "{t} {n}");
            }
        }
    }

    #[test]
    fn low_bits_of_a_long_integer() {
        let n = Int::parse("-340282366920938463463374607431768211457").expect("an integer");
        assert_eq!(FixedInt::UInt8.wrap(n.low_bits()), 255);
    }
}
