//! Exact, unbounded `Int` (spec §2.3, §2.4): the semantics of the TypeScript
//! reference's `BigInt`.
//!
//! Values that fit an `i64` stay inline; larger ones are a shared [`BigInt`]. The
//! representation is canonical (a big value never fits an `i64`), so derived equality
//! and hashing are value equality.

use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

use num_bigint::{BigInt, Sign};
use num_traits::{ToPrimitive, Zero};
use telos_ir::ast::IntLiteral;

/// An exact integer.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Int(Repr);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Repr {
    Small(i64),
    Big(Rc<BigInt>),
}

impl Int {
    /// Zero.
    pub const ZERO: Self = Self(Repr::Small(0));

    fn from_big(big: BigInt) -> Self {
        match big.to_i64() {
            Some(n) => Self(Repr::Small(n)),
            None => Self(Repr::Big(Rc::new(big))),
        }
    }

    fn to_big(&self) -> BigInt {
        match &self.0 {
            Repr::Small(n) => BigInt::from(*n),
            Repr::Big(b) => (**b).clone(),
        }
    }

    /// The value of a literal as the lexer read it.
    #[must_use]
    pub fn from_literal(literal: &IntLiteral) -> Self {
        let digits = literal.magnitude();
        let parsed = digits.parse::<i64>().ok().map(|n| if literal.is_negative() { -n } else { n });
        match parsed {
            Some(n) => Self(Repr::Small(n)),
            None => {
                // `magnitude` is ASCII digits (IntLiteral's invariant), so this parses.
                let magnitude = BigInt::parse_bytes(digits.as_bytes(), 10).unwrap_or_default();
                Self::from_big(if literal.is_negative() { -magnitude } else { magnitude })
            }
        }
    }

    /// Parse optional `-` and ASCII decimal digits, as a host would pass an Int.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        IntLiteral::from_digits(negative, digits).map(|l| Self::from_literal(&l))
    }

    /// Whether the value is held inline (fits an `i64`).
    #[must_use]
    #[inline]
    pub fn is_small(&self) -> bool {
        matches!(self.0, Repr::Small(_))
    }

    /// The value as an `i64`, if it fits.
    #[must_use]
    #[inline]
    pub fn to_i64(&self) -> Option<i64> {
        match &self.0 {
            Repr::Small(n) => Some(*n),
            Repr::Big(_) => None,
        }
    }

    /// The value as an `i128`, if it fits.
    #[must_use]
    pub fn to_i128(&self) -> Option<i128> {
        match &self.0 {
            Repr::Small(n) => Some(i128::from(*n)),
            Repr::Big(b) => b.to_i128(),
        }
    }

    /// A number whose low 64 bits are those of the value's two's complement form.
    pub(crate) fn low_bits(&self) -> i128 {
        self.to_i128().unwrap_or_else(|| {
            // `&` on a `BigInt` works on its two's complement form.
            (self.to_big() & BigInt::from(u64::MAX)).to_i128().unwrap_or_default()
        })
    }

    /// The integer `n`.
    #[must_use]
    pub fn from_i128(n: i128) -> Self {
        i64::try_from(n).map_or_else(|_| Self::from_big(BigInt::from(n)), Self::from)
    }

    /// The number of bits of the magnitude (0 for zero).
    #[must_use]
    pub fn bits(&self) -> u64 {
        match &self.0 {
            Repr::Small(n) => u64::from(64 - n.unsigned_abs().leading_zeros()),
            Repr::Big(b) => b.bits(),
        }
    }

    /// Whether the value is below zero.
    #[must_use]
    pub fn is_negative(&self) -> bool {
        match &self.0 {
            Repr::Small(n) => *n < 0,
            Repr::Big(b) => b.sign() == Sign::Minus,
        }
    }

    /// Whether the value is zero.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        match &self.0 {
            Repr::Small(n) => *n == 0,
            Repr::Big(b) => b.is_zero(),
        }
    }

    /// `self + other`.
    #[must_use]
    pub fn add(&self, other: &Self) -> Self {
        if let (Repr::Small(a), Repr::Small(b)) = (&self.0, &other.0)
            && let Some(n) = a.checked_add(*b)
        {
            return Self(Repr::Small(n));
        }
        Self::from_big(self.to_big() + other.to_big())
    }

    /// `self - other`.
    #[must_use]
    pub fn sub(&self, other: &Self) -> Self {
        if let (Repr::Small(a), Repr::Small(b)) = (&self.0, &other.0)
            && let Some(n) = a.checked_sub(*b)
        {
            return Self(Repr::Small(n));
        }
        Self::from_big(self.to_big() - other.to_big())
    }

    /// `self * other`.
    #[must_use]
    pub fn mul(&self, other: &Self) -> Self {
        if let (Repr::Small(a), Repr::Small(b)) = (&self.0, &other.0)
            && let Some(n) = a.checked_mul(*b)
        {
            return Self(Repr::Small(n));
        }
        Self::from_big(self.to_big() * other.to_big())
    }

    /// `self / other`, truncating toward zero (provisional: audit decision P9); `None`
    /// when `other` is zero.
    #[must_use]
    pub fn div(&self, other: &Self) -> Option<Self> {
        if other.is_zero() {
            return None;
        }
        if let (Repr::Small(a), Repr::Small(b)) = (&self.0, &other.0)
            && let Some(n) = a.checked_div(*b)
        {
            return Some(Self(Repr::Small(n)));
        }
        // `BigInt`'s `/` truncates toward zero.
        Some(Self::from_big(self.to_big() / other.to_big()))
    }

    /// `self % other`, with the sign of `self` (provisional: audit decision P9); `None`
    /// when `other` is zero.
    #[must_use]
    pub fn rem(&self, other: &Self) -> Option<Self> {
        if other.is_zero() {
            return None;
        }
        if let (Repr::Small(a), Repr::Small(b)) = (&self.0, &other.0)
            && let Some(n) = a.checked_rem(*b)
        {
            return Some(Self(Repr::Small(n)));
        }
        // `BigInt`'s `%` has the sign of the dividend.
        Some(Self::from_big(self.to_big() % other.to_big()))
    }

    /// `-self`.
    #[must_use]
    pub fn neg(&self) -> Self {
        match &self.0 {
            Repr::Small(n) => match n.checked_neg() {
                Some(m) => Self(Repr::Small(m)),
                None => Self::from_big(-BigInt::from(*n)),
            },
            Repr::Big(b) => Self::from_big(-(**b).clone()),
        }
    }
}

impl From<i64> for Int {
    fn from(n: i64) -> Self {
        Self(Repr::Small(n))
    }
}

impl From<BigInt> for Int {
    fn from(n: BigInt) -> Self {
        Self::from_big(n)
    }
}

impl PartialOrd for Int {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Int {
    fn cmp(&self, other: &Self) -> Ordering {
        match (&self.0, &other.0) {
            (Repr::Small(a), Repr::Small(b)) => a.cmp(b),
            (Repr::Big(a), Repr::Big(b)) => (**a).cmp(&**b),
            (Repr::Small(_), Repr::Big(b)) => {
                if b.sign() == Sign::Minus {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
            (Repr::Big(a), Repr::Small(_)) => {
                if a.sign() == Sign::Minus {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
        }
    }
}

impl fmt::Display for Int {
    /// Decimal with `-` when negative: JavaScript's `BigInt#toString`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Repr::Small(n) => write!(f, "{n}"),
            Repr::Big(b) => write!(f, "{b}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(s: &str) -> Int {
        Int::parse(s).expect("valid")
    }

    #[test]
    fn small_overflow_promotes_and_demotes() {
        let max = Int::from(i64::MAX);
        let big = max.add(&Int::from(1));
        assert_eq!(big.to_string(), "9223372036854775808");
        assert_eq!(big.to_i64(), None);
        assert_eq!(big.sub(&Int::from(1)), max);
        assert_eq!(big.sub(&Int::from(1)).to_i64(), Some(i64::MAX));
        let min = Int::from(i64::MIN);
        assert_eq!(min.neg().to_string(), "9223372036854775808");
        assert_eq!(min.neg().neg(), min);
        assert_eq!(min.sub(&Int::from(1)).to_string(), "-9223372036854775809");
    }

    #[test]
    fn multiplication_and_ordering_are_exact() {
        let a = int("123456789012345678901234567890");
        let b = a.mul(&a);
        assert_eq!(b.to_string(), "15241578753238836750495351562536198787501905199875019052100");
        assert!(b > a && a > Int::from(i64::MAX) && a.neg() < Int::from(i64::MIN));
        assert!(Int::from(-1) < Int::ZERO);
        assert_eq!(int("-0"), Int::ZERO);
        assert_eq!(int("00042"), Int::from(42));
        assert_eq!(Int::parse("4x"), None);
        assert_eq!(Int::parse(""), None);
        assert_eq!(Int::from(255).bits(), 8);
        assert_eq!(Int::ZERO.bits(), 0);
    }
}
