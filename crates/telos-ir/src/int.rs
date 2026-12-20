//! Integer literals as the parser reads them and the runtime evaluates them.

use std::fmt;

/// An integer literal of any size, kept as decimal digits.
///
/// Telos `Int` is unbounded and the Rust workspace has not chosen a bignum yet
/// (`docs/rust-design.md`, open decisions), so the syntax layer stores the digits.
/// They are normalized: no leading zeros, and zero is never negative.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IntLiteral {
    negative: bool,
    digits: Box<str>,
}

impl IntLiteral {
    /// The literal for ASCII decimal `digits`, or `None` if `digits` is empty or has
    /// another character.
    #[must_use]
    pub fn from_digits(negative: bool, digits: &str) -> Option<Self> {
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let trimmed = digits.trim_start_matches('0');
        let digits = if trimmed.is_empty() { "0" } else { trimmed };
        Some(Self { negative: negative && digits != "0", digits: digits.into() })
    }

    /// Whether the value is below zero.
    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.negative
    }

    /// The magnitude's decimal digits, without sign or leading zeros.
    #[must_use]
    pub fn magnitude(&self) -> &str {
        &self.digits
    }

    /// The value negated.
    #[must_use]
    pub fn negated(&self) -> Self {
        Self { negative: !self.negative && &*self.digits != "0", digits: self.digits.clone() }
    }

    /// The value plus one.
    #[must_use]
    pub fn succ(&self) -> Self {
        if self.negative {
            self.negated().pred().negated()
        } else {
            Self { negative: false, digits: increment(&self.digits).into() }
        }
    }

    /// The value minus one.
    #[must_use]
    pub fn pred(&self) -> Self {
        if self.negative || &*self.digits == "0" {
            // -n - 1 = -(n + 1); 0 - 1 = -1.
            Self { negative: true, digits: increment(&self.digits).into() }
        } else {
            let digits = decrement(&self.digits);
            Self::from_digits(false, &digits).expect("decimal digits")
        }
    }

    /// The value, if it fits an `i64`.
    #[must_use]
    pub fn to_i64(&self) -> Option<i64> {
        let magnitude: u64 = self.digits.parse().ok()?;
        if self.negative {
            0i64.checked_sub_unsigned(magnitude)
        } else {
            i64::try_from(magnitude).ok()
        }
    }
}

/// The decimal digits of `digits` plus one.
fn increment(digits: &str) -> String {
    let mut out: Vec<u8> = digits.bytes().collect();
    for b in out.iter_mut().rev() {
        if *b == b'9' {
            *b = b'0';
        } else {
            *b += 1;
            return String::from_utf8(out).expect("ASCII digits");
        }
    }
    out.insert(0, b'1');
    String::from_utf8(out).expect("ASCII digits")
}

/// The decimal digits of positive `digits` minus one (leading zeros left for
/// [`IntLiteral::from_digits`] to trim).
fn decrement(digits: &str) -> String {
    let mut out: Vec<u8> = digits.bytes().collect();
    for b in out.iter_mut().rev() {
        if *b == b'0' {
            *b = b'9';
        } else {
            *b -= 1;
            break;
        }
    }
    String::from_utf8(out).expect("ASCII digits")
}

/// Numeric order.
impl Ord for IntLiteral {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let magnitude =
            |a: &Self, b: &Self| a.digits.len().cmp(&b.digits.len()).then(a.digits.cmp(&b.digits));
        match (self.negative, other.negative) {
            (false, false) => magnitude(self, other),
            (true, true) => magnitude(other, self),
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
        }
    }
}

impl PartialOrd for IntLiteral {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for IntLiteral {
    /// Decimal, with `-` when negative: the format of JavaScript's `BigInt#toString`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            f.write_str("-")?;
        }
        f.write_str(&self.digits)
    }
}
