//! The fixed-width integer types (spec §2.3.9): their names, ranges and functions,
//! shared by the checker, the runtime and the host side.
//!
//! A fixed-width value is represented like an `Int` everywhere: the type is static, so
//! the checker records it where it decides a result ([`Widths`]) and the runtime
//! needs no tag on the value.

use std::collections::HashMap;
use std::fmt;

use telos_core::Span;

use crate::ast::{IntInterval, IntLiteral};

/// Where the checker found a fixed-width type that the runtime acts on (§2.3.9):
///
/// - an arithmetic operator whose result must fit the type, by
///   [`Expr::anchor`](crate::ast::Expr::anchor): `+ - * / %` and prefix `-`. An
///   operator not listed is exact `Int` or `Float` arithmetic.
/// - an integer literal or range pattern matched against the type, by its span. The
///   patterns of such a position can cover every value.
pub type Widths = HashMap<Span, FixedInt>;

/// A fixed-width integer type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FixedInt {
    /// `Int8`.
    Int8,
    /// `Int16`.
    Int16,
    /// `Int32`.
    Int32,
    /// `Int64`.
    Int64,
    /// `UInt8`.
    UInt8,
    /// `UInt16`.
    UInt16,
    /// `UInt32`.
    UInt32,
    /// `UInt64`.
    UInt64,
}

impl FixedInt {
    /// Every type, signed first, by width.
    pub const ALL: [Self; 8] = [
        Self::Int8,
        Self::Int16,
        Self::Int32,
        Self::Int64,
        Self::UInt8,
        Self::UInt16,
        Self::UInt32,
        Self::UInt64,
    ];

    /// How the type is written.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Int8 => "Int8",
            Self::Int16 => "Int16",
            Self::Int32 => "Int32",
            Self::Int64 => "Int64",
            Self::UInt8 => "UInt8",
            Self::UInt16 => "UInt16",
            Self::UInt32 => "UInt32",
            Self::UInt64 => "UInt64",
        }
    }

    /// The type written `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The width in bits.
    #[must_use]
    pub const fn bits(self) -> u32 {
        match self {
            Self::Int8 | Self::UInt8 => 8,
            Self::Int16 | Self::UInt16 => 16,
            Self::Int32 | Self::UInt32 => 32,
            Self::Int64 | Self::UInt64 => 64,
        }
    }

    /// Whether the type has negative values.
    #[must_use]
    pub const fn signed(self) -> bool {
        matches!(self, Self::Int8 | Self::Int16 | Self::Int32 | Self::Int64)
    }

    /// The least value.
    #[must_use]
    pub const fn min(self) -> i128 {
        if self.signed() { -(1 << (self.bits() - 1)) } else { 0 }
    }

    /// The greatest value.
    #[must_use]
    pub const fn max(self) -> i128 {
        if self.signed() { (1 << (self.bits() - 1)) - 1 } else { (1 << self.bits()) - 1 }
    }

    /// The least and the greatest value, as literals.
    #[must_use]
    pub fn limits(self) -> IntInterval {
        let literal = |n: i128| {
            IntLiteral::from_digits(n < 0, &n.unsigned_abs().to_string())
                .expect("a number has decimal digits")
        };
        (literal(self.min()), literal(self.max()))
    }

    /// Whether `n` is a value of the type.
    #[must_use]
    pub const fn holds(self, n: i128) -> bool {
        self.min() <= n && n <= self.max()
    }

    /// Whether every value of `other` is a value of this type.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.min() <= other.min() && other.max() <= self.max()
    }

    /// The value with the low bits of `n`.
    #[must_use]
    pub const fn wrap(self, n: i128) -> i128 {
        let low = n & ((1 << self.bits()) - 1);
        if low > self.max() { low - (1 << self.bits()) } else { low }
    }

    /// Whether a literal is a value of the type.
    #[must_use]
    pub fn holds_literal(self, n: &IntLiteral) -> bool {
        // More digits than an `i128` holds fit no type here.
        n.to_string().parse().is_ok_and(|n| self.holds(n))
    }
}

impl fmt::Display for FixedInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A function of an integer type, called through its name: `UInt8.wrapping_add`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FixedOp {
    /// `from(x)`: every value of the source type fits, which the checker decides.
    From,
    /// `checked_from(x)`: `None` when `x` does not fit.
    CheckedFrom,
    /// `wrapping_from(x)`: the low bits of `x`.
    WrappingFrom,
    /// `wrapping_add(a, b)`.
    WrappingAdd,
    /// `wrapping_sub(a, b)`.
    WrappingSub,
    /// `wrapping_mul(a, b)`.
    WrappingMul,
    /// `checked_add(a, b)`.
    CheckedAdd,
    /// `checked_sub(a, b)`.
    CheckedSub,
    /// `checked_mul(a, b)`.
    CheckedMul,
    /// `checked_div(a, b)`.
    CheckedDiv,
    /// `bit_and(a, b)`.
    BitAnd,
    /// `bit_or(a, b)`.
    BitOr,
    /// `bit_xor(a, b)`.
    BitXor,
    /// `bit_not(a)`.
    BitNot,
    /// `shift_left(x, count)`.
    ShiftLeft,
    /// `shift_right(x, count)`.
    ShiftRight,
}

impl FixedOp {
    /// Every function.
    pub const ALL: [Self; 16] = [
        Self::From,
        Self::CheckedFrom,
        Self::WrappingFrom,
        Self::WrappingAdd,
        Self::WrappingSub,
        Self::WrappingMul,
        Self::CheckedAdd,
        Self::CheckedSub,
        Self::CheckedMul,
        Self::CheckedDiv,
        Self::BitAnd,
        Self::BitOr,
        Self::BitXor,
        Self::BitNot,
        Self::ShiftLeft,
        Self::ShiftRight,
    ];

    /// The function's name, after the type's.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::From => "from",
            Self::CheckedFrom => "checked_from",
            Self::WrappingFrom => "wrapping_from",
            Self::WrappingAdd => "wrapping_add",
            Self::WrappingSub => "wrapping_sub",
            Self::WrappingMul => "wrapping_mul",
            Self::CheckedAdd => "checked_add",
            Self::CheckedSub => "checked_sub",
            Self::CheckedMul => "checked_mul",
            Self::CheckedDiv => "checked_div",
            Self::BitAnd => "bit_and",
            Self::BitOr => "bit_or",
            Self::BitXor => "bit_xor",
            Self::BitNot => "bit_not",
            Self::ShiftLeft => "shift_left",
            Self::ShiftRight => "shift_right",
        }
    }

    /// The function called `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.name() == name)
    }

    /// Whether it converts from another integer type.
    #[must_use]
    pub const fn converts(self) -> bool {
        matches!(self, Self::From | Self::CheckedFrom | Self::WrappingFrom)
    }

    /// The number of arguments.
    #[must_use]
    pub const fn arity(self) -> usize {
        if self.converts() || matches!(self, Self::BitNot) { 1 } else { 2 }
    }

    /// Whether the result is a `T?`.
    #[must_use]
    pub const fn optional(self) -> bool {
        matches!(
            self,
            Self::CheckedFrom
                | Self::CheckedAdd
                | Self::CheckedSub
                | Self::CheckedMul
                | Self::CheckedDiv
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_and_wrapping() {
        assert_eq!((FixedInt::Int8.min(), FixedInt::Int8.max()), (-128, 127));
        assert_eq!((FixedInt::UInt64.min(), FixedInt::UInt64.max()), (0, i128::from(u64::MAX)));
        assert_eq!(FixedInt::Int64.min(), i128::from(i64::MIN));
        assert_eq!(FixedInt::UInt8.wrap(300), 44);
        assert_eq!(FixedInt::UInt8.wrap(-1), 255);
        assert_eq!(FixedInt::Int8.wrap(200), -56);
        assert_eq!(FixedInt::Int8.wrap(-129), 127);
        for t in FixedInt::ALL {
            assert_eq!(t.wrap(t.max() + 1), t.min());
            assert_eq!(FixedInt::named(t.name()), Some(t));
        }
        assert!(FixedInt::Int16.contains(FixedInt::UInt8));
        assert!(!FixedInt::UInt64.contains(FixedInt::Int8));
    }

    #[test]
    fn literals_of_any_length() {
        let lit =
            |digits: &str, negative| IntLiteral::from_digits(negative, digits).expect("a literal");
        assert!(FixedInt::UInt64.holds_literal(&lit("18446744073709551615", false)));
        assert!(!FixedInt::UInt64.holds_literal(&lit("18446744073709551616", false)));
        assert!(!FixedInt::UInt64.holds_literal(&lit(&"9".repeat(60), false)));
        assert!(FixedInt::Int8.holds_literal(&lit("128", true)));
    }
}
