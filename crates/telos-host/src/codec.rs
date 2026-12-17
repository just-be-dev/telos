//! Codecs: exact conversions between typed Rust values and [`HostValue`]s.
//!
//! [`Codec`] is implemented here for the types a binding's signatures use for Telos
//! primitives and containers, and by generated code for the program's unions, records
//! and errors. Decoding never trusts its input: a value of another shape is a
//! [`DecodeError`] naming where it was found, never a panic or a guess.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fmt;
use std::ops::RangeInclusive;

use telos::{Family, HostValue, Int};

/// A Rust type with an exact Telos host form.
pub trait Codec: Sized {
    /// The host form of `self`.
    fn encode(&self) -> HostValue;

    /// The value `value` is the host form of.
    ///
    /// # Errors
    ///
    /// [`DecodeError`] when `value` is not of this type's shape.
    fn decode(value: HostValue) -> Result<Self, DecodeError>;
}

/// A host value that does not have the shape the binding expects: the program and
/// the bindings disagree, or a host passed a value of the wrong type through a
/// generic parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    path: Vec<String>,
    expected: String,
    found: String,
}

/// The longest rendering of a found value a [`DecodeError`] keeps.
const FOUND_MAX: usize = 80;

impl DecodeError {
    /// `value` is not the `expected` type (as Telos writes it: `Int`, `Piece`).
    #[must_use]
    pub fn new(expected: impl Into<String>, value: &HostValue) -> Self {
        Self::described(expected, describe(value))
    }

    /// A value described as `found` is not the `expected` type.
    #[must_use]
    pub fn described(expected: impl Into<String>, found: impl Into<String>) -> Self {
        let mut found = found.into();
        if found.chars().count() > FOUND_MAX {
            found = found.chars().take(FOUND_MAX).collect::<String>() + "...";
        }
        Self { path: Vec::new(), expected: expected.into(), found }
    }

    /// The same error, found inside `segment` (a field, an item index, a parameter).
    #[must_use]
    pub fn at(mut self, segment: impl Into<String>) -> Self {
        self.path.insert(0, segment.into());
        self
    }

    /// Where the value was found, outermost first (`args.board`, `0`, `Man.0`).
    #[must_use]
    pub fn path(&self) -> &[String] {
        &self.path
    }

    /// The type the binding expected.
    #[must_use]
    pub fn expected(&self) -> &str {
        &self.expected
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.path.is_empty() {
            write!(f, "at {}: ", self.path.join("."))?;
        }
        write!(f, "expected {}, found {}", self.expected, self.found)
    }
}

impl std::error::Error for DecodeError {}

/// How a value reads in an error: its Telos rendering.
fn describe(value: &HostValue) -> String {
    value.to_string()
}

/// Decode `value` as `T`, the error placed at `segment`.
///
/// # Errors
///
/// As [`Codec::decode`].
pub fn field<T: Codec>(value: HostValue, segment: &str) -> Result<T, DecodeError> {
    T::decode(value).map_err(|e| e.at(segment))
}

/// The `N` fields of a constructor, error or request whose fields `what` names.
///
/// # Errors
///
/// [`DecodeError`] when there are not exactly `N`.
pub fn fields<const N: usize>(
    fields: Vec<HostValue>,
    what: &str,
) -> Result<[HostValue; N], DecodeError> {
    let n = fields.len();
    fields.try_into().map_err(|_| {
        DecodeError::described(format!("{what} with {N} field(s)"), format!("{n} field(s)"))
    })
}

/// The owner (the union declaring the constructor), tag and fields of a union value;
/// `expected` names the union for the error.
///
/// # Errors
///
/// [`DecodeError`] when `value` is not a union value.
pub fn union(
    value: HostValue,
    expected: &str,
) -> Result<(String, String, Vec<HostValue>), DecodeError> {
    match value {
        HostValue::Variant { family: Family::Named(owner), tag, fields } => {
            Ok((owner, tag, fields))
        }
        other => Err(DecodeError::new(expected, &other)),
    }
}

/// The tag and fields of an `error` value; `expected` names the errors for the error.
///
/// # Errors
///
/// [`DecodeError`] when `value` is not an `error` value.
pub fn error(value: HostValue, expected: &str) -> Result<(String, Vec<HostValue>), DecodeError> {
    match value {
        HostValue::Variant { family: Family::Error, tag, fields } => Ok((tag, fields)),
        other => Err(DecodeError::new(expected, &other)),
    }
}

/// The fields of a closed record with exactly the fields `names`, in that order.
///
/// # Errors
///
/// [`DecodeError`] when `value` is not such a record.
pub fn record<const N: usize>(
    value: HostValue,
    expected: &str,
    names: [&str; N],
) -> Result<[HostValue; N], DecodeError> {
    let HostValue::Record(mut map) = value else {
        return Err(DecodeError::new(expected, &value));
    };
    if map.len() != N || names.iter().any(|n| !map.contains_key(*n)) {
        return Err(DecodeError::new(expected, &HostValue::Record(map)));
    }
    Ok(names.map(|n| map.remove(n).unwrap_or(HostValue::Unit)))
}

/// A value of the opaque type `key`, kept whole: the host holds it but cannot open it.
///
/// # Errors
///
/// [`DecodeError`] when `value` is not of that type.
pub fn opaque(value: HostValue, key: &str) -> Result<HostValue, DecodeError> {
    match &value {
        HostValue::Variant { family: Family::Named(owner), .. } if owner == key => Ok(value),
        _ => Err(DecodeError::new(key, &value)),
    }
}

/// The union value `tag(fields...)` of the union `owner` that declares `tag`.
#[must_use]
pub fn union_value(owner: &str, tag: &str, fields: Vec<HostValue>) -> HostValue {
    HostValue::Variant { family: Family::Named(owner.to_owned()), tag: tag.to_owned(), fields }
}

/// The `error` value `tag(fields...)`.
#[must_use]
pub fn error_value(tag: &str, fields: Vec<HostValue>) -> HostValue {
    HostValue::error(tag, fields)
}

/// The record `{ name: value, ... }`.
#[must_use]
pub fn record_value<const N: usize>(fields: [(&str, HostValue); N]) -> HostValue {
    HostValue::Record(
        fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect::<BTreeMap<_, _>>(),
    )
}

/// An `error` value of any error: for a reified error whose possible errors the
/// contract does not list.
#[derive(Clone, Debug, PartialEq)]
pub struct ErrorValue {
    /// The error's key (`Missing`, `Overdrawn@ledger`).
    pub tag: String,
    /// Its payload.
    pub fields: Vec<HostValue>,
}

impl Codec for ErrorValue {
    fn encode(&self) -> HostValue {
        error_value(&self.tag, self.fields.clone())
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        let (tag, fields) = error(value, "an error")?;
        Ok(Self { tag, fields })
    }
}

impl Codec for HostValue {
    fn encode(&self) -> HostValue {
        self.clone()
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        Ok(value)
    }
}

impl Codec for () {
    fn encode(&self) -> HostValue {
        HostValue::Unit
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::Unit => Ok(()),
            other => Err(DecodeError::new("Unit", &other)),
        }
    }
}

impl Codec for bool {
    fn encode(&self) -> HostValue {
        HostValue::Bool(*self)
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::Bool(b) => Ok(b),
            other => Err(DecodeError::new("Bool", &other)),
        }
    }
}

impl Codec for Int {
    fn encode(&self) -> HostValue {
        HostValue::Int(self.clone())
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::Int(n) => Ok(n),
            other => Err(DecodeError::new("Int", &other)),
        }
    }
}

impl Codec for f64 {
    fn encode(&self) -> HostValue {
        HostValue::Float(*self)
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::Float(x) => Ok(x),
            other => Err(DecodeError::new("Float", &other)),
        }
    }
}

impl Codec for String {
    fn encode(&self) -> HostValue {
        HostValue::String(self.clone())
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::String(s) => Ok(s),
            other => Err(DecodeError::new("String", &other)),
        }
    }
}

impl Codec for RangeInclusive<Int> {
    fn encode(&self) -> HostValue {
        HostValue::Range { first: self.start().clone(), last: self.end().clone() }
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::Range { first, last } => Ok(first..=last),
            other => Err(DecodeError::new("Range", &other)),
        }
    }
}

/// `Never`: no value has this type, so nothing decodes.
impl Codec for Infallible {
    fn encode(&self) -> HostValue {
        match *self {}
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        Err(DecodeError::new("Never", &value))
    }
}

impl<T: Codec> Codec for Box<T> {
    fn encode(&self) -> HostValue {
        (**self).encode()
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        T::decode(value).map(Box::new)
    }
}

impl<T: Codec> Codec for Vec<T> {
    fn encode(&self) -> HostValue {
        HostValue::List(self.iter().map(Codec::encode).collect())
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::List(items) => items
                .into_iter()
                .enumerate()
                .map(|(i, v)| T::decode(v).map_err(|e| e.at(i.to_string())))
                .collect(),
            other => Err(DecodeError::new("List", &other)),
        }
    }
}

impl<T: Codec> Codec for Option<T> {
    fn encode(&self) -> HostValue {
        match self {
            Some(v) => HostValue::some(v.encode()),
            None => HostValue::none(),
        }
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::Variant { family: Family::Option, tag, fields } => match tag.as_str() {
                "Some" => {
                    let [v] = self::fields::<1>(fields, "Some")?;
                    field(v, "Some").map(Some)
                }
                "None" if fields.is_empty() => Ok(None),
                _ => Err(DecodeError::described("Option", tag)),
            },
            other => Err(DecodeError::new("Option", &other)),
        }
    }
}

impl<T: Codec, E: Codec> Codec for Result<T, E> {
    fn encode(&self) -> HostValue {
        match self {
            Ok(v) => HostValue::ok(v.encode()),
            Err(e) => HostValue::err(e.encode()),
        }
    }

    fn decode(value: HostValue) -> Result<Self, DecodeError> {
        match value {
            HostValue::Variant { family: Family::Result, tag, fields } => {
                let [v] = self::fields::<1>(fields, &tag)?;
                match tag.as_str() {
                    "Ok" => field(v, "Ok").map(Ok),
                    "Err" => field(v, "Err").map(Err),
                    _ => Err(DecodeError::described("Result", tag)),
                }
            }
            other => Err(DecodeError::new("Result", &other)),
        }
    }
}

macro_rules! tuples {
    ($($n:literal => ($($t:ident $i:tt),+);)+) => {$(
        impl<$($t: Codec),+> Codec for ($($t,)+) {
            fn encode(&self) -> HostValue {
                HostValue::Tuple(vec![$(self.$i.encode()),+])
            }

            fn decode(value: HostValue) -> Result<Self, DecodeError> {
                match value {
                    HostValue::Tuple(items) if items.len() == $n => {
                        let mut items = items.into_iter();
                        Ok(($(
                            field::<$t>(items.next().unwrap_or(HostValue::Unit), stringify!($i))?,
                        )+))
                    }
                    other => Err(DecodeError::new(concat!("a tuple of ", $n), &other)),
                }
            }
        }
    )+};
}

tuples! {
    1 => (A 0);
    2 => (A 0, B 1);
    3 => (A 0, B 1, C 2);
    4 => (A 0, B 1, C 2, D 3);
    5 => (A 0, B 1, C 2, D 3, E 4);
    6 => (A 0, B 1, C 2, D 3, E 4, F 5);
    7 => (A 0, B 1, C 2, D 3, E 4, F 5, G 6);
    8 => (A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
    9 => (A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8);
    10 => (A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9);
    11 => (A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10);
    12 => (A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round<T: Codec + PartialEq + fmt::Debug>(v: T) {
        let host = v.encode();
        assert_eq!(T::decode(host).ok(), Some(v));
    }

    #[test]
    fn primitives_and_containers_round_trip() {
        round(());
        round(true);
        round(Int::from(-7));
        round(1.5_f64);
        round("é".to_owned());
        round(vec![Some(Int::from(1)), None]);
        round((Int::from(1), "a".to_owned(), false));
        round(Int::from(1)..=Int::from(3));
        round::<Result<Int, String>>(Err("no".to_owned()));
        round(Box::new(Int::from(2)));
    }

    #[test]
    fn a_mismatch_names_where_it_was_found() {
        let value = HostValue::List(vec![HostValue::int(1), HostValue::string("x")]);
        let e = Vec::<Int>::decode(value).expect_err("a String is not an Int");
        assert_eq!(e.to_string(), "at 1: expected Int, found \"x\"");
        let e = <(Int, Int)>::decode(HostValue::int(1)).expect_err("not a tuple");
        assert_eq!(e.expected(), "a tuple of 2");
        assert!(Infallible::decode(HostValue::Unit).is_err());
    }

    #[test]
    fn records_need_exactly_their_fields() {
        let r = record_value([("col", HostValue::int(1)), ("row", HostValue::int(2))]);
        let [col, row] = record(r.clone(), "Square", ["col", "row"]).expect("a Square");
        assert_eq!((col, row), (HostValue::int(1), HostValue::int(2)));
        assert!(record(r, "Square", ["col"]).is_err());
    }
}
