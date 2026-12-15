//! Host values: what crosses the embedding boundary (design note seam 4).
//!
//! [`HostValue`] is owned by this crate, not by `telos-runtime`, so the interpreter can
//! change its value layout without changing the host API. Conversion is exact: an
//! [`Int`] is unbounded both ways, strings are passed through unchanged, and every
//! runtime value has exactly one host form. Values a host cannot build (functions,
//! partial applications, constructors, handlers, and for now lists and floats) come out as [`HostValue::Opaque`] with
//! the runtime's rendering and are refused going in.
//!
//! Both directions use an explicit work stack, so a deeply nested value (a long chain
//! of tuples) does not recurse on the native or Wasm stack while it is converted.

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use telos_runtime::value::{self as rt, Variant};
use telos_runtime::{Int, Value};

/// The nominal family of a [`HostValue::Variant`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    /// `Ok(v)` and `Err(e)`.
    Result,
    /// `Some(v)` and `None` (spec §8.2.1).
    Option,
    /// Values of `error` declarations, e.g. `NotFound("x")`.
    Error,
    /// A sum type or a machine's states, by type or machine name.
    Named(String),
}

/// A value as the host sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostValue {
    /// `()`.
    Unit,
    /// `Bool`.
    Bool(bool),
    /// `Int`, exact and unbounded.
    Int(Int),
    /// `String`.
    String(String),
    /// A tuple of two or more items.
    Tuple(Vec<HostValue>),
    /// A constructed value: `Ok(1)`, `None`, `NotFound("x")`.
    Variant {
        /// Its family.
        family: Family,
        /// The constructor name.
        tag: String,
        /// The fields, in order.
        fields: Vec<HostValue>,
    },
    /// A function, partial application, constructor or handler: the host may look at
    /// its rendering (`<fn f>`, `<closure>`) but cannot pass it back.
    Opaque(String),
}

impl HostValue {
    /// An `Int`.
    #[must_use]
    pub fn int(n: i64) -> Self {
        Self::Int(Int::from(n))
    }

    /// A `String`.
    #[must_use]
    pub fn string(s: impl Into<String>) -> Self {
        Self::String(s.into())
    }

    /// `Ok(value)`.
    #[must_use]
    pub fn ok(value: Self) -> Self {
        Self::Variant { family: Family::Result, tag: "Ok".into(), fields: vec![value] }
    }

    /// `Err(error)`.
    #[must_use]
    pub fn err(error: Self) -> Self {
        Self::Variant { family: Family::Result, tag: "Err".into(), fields: vec![error] }
    }

    /// `Some(value)`.
    #[must_use]
    pub fn some(value: Self) -> Self {
        Self::Variant { family: Family::Option, tag: "Some".into(), fields: vec![value] }
    }

    /// `None`.
    #[must_use]
    pub fn none() -> Self {
        Self::Variant { family: Family::Option, tag: "None".into(), fields: Vec::new() }
    }

    /// The `error` value `name(fields...)`.
    #[must_use]
    pub fn error(name: impl Into<String>, fields: Vec<Self>) -> Self {
        Self::Variant { family: Family::Error, tag: name.into(), fields }
    }
}

/// Renders as the runtime prints values (`formatValue`): `(1, "a")`, `Ok(NotFound)`.
impl fmt::Display for HostValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.to_runtime_unchecked() {
            Some(v) => f.write_str(&rt::format_value(&v)),
            None => match self {
                Self::Opaque(text) => f.write_str(text),
                _ => f.write_str("<opaque>"),
            },
        }
    }
}

/// Why a host value cannot enter a program. The message is the host diagnostic's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refused(pub(crate) String);

/// What a program declares that host values may name: its `error` declarations and
/// their field counts.
#[derive(Clone, Debug, Default)]
pub(crate) struct Declared {
    pub(crate) errors: HashMap<String, usize>,
}

enum Build<'a> {
    Visit(&'a HostValue),
    Tuple(usize),
    Variant(rt::Family, &'a str, usize),
}

impl HostValue {
    /// The runtime value, checking every constructor against `declared`: `Ok`, `Err`
    /// and `Some` take one field, `None` none; `Err` carries an `error` value
    /// (§8.2); an error must be declared with that many fields. Named families are
    /// refused: the runtime has no sum types yet.
    pub(crate) fn to_runtime(&self, declared: &Declared) -> Result<Value, Refused> {
        convert_in(self, Some(declared))
    }

    /// The runtime value without checks, for rendering. `None` for an opaque value.
    fn to_runtime_unchecked(&self) -> Option<Value> {
        convert_in(self, None).ok()
    }

    /// The host form of a runtime value.
    #[must_use]
    pub(crate) fn from_runtime(value: &Value) -> Self {
        enum Out<'a> {
            Visit(&'a Value),
            Tuple(usize),
            Variant(&'a Variant),
        }
        let mut work = vec![Out::Visit(value)];
        let mut done: Vec<Self> = Vec::new();
        while let Some(item) = work.pop() {
            match item {
                Out::Visit(v) => match v {
                    Value::Unit => done.push(Self::Unit),
                    Value::Bool(b) => done.push(Self::Bool(*b)),
                    Value::Int(n) => done.push(Self::Int(n.clone())),
                    Value::Str(s) => done.push(Self::String(s.to_string())),
                    Value::Tuple(t) => {
                        work.push(Out::Tuple(t.items().len()));
                        work.extend(t.items().iter().rev().map(Out::Visit));
                    }
                    Value::Variant(x) => {
                        work.push(Out::Variant(x));
                        work.extend(x.fields().iter().rev().map(Out::Visit));
                    }
                    Value::Constructor(_)
                    | Value::Closure(_)
                    | Value::Partial(_)
                    | Value::Handler(_)
                    | Value::Builtin(_) => done.push(Self::Opaque(rt::format_value(v))),
                    // No host form yet (telos-conformance/1 has none; provisional:
                    // audit decisions P6, P9): the host sees the rendering.
                    Value::Float(_) | Value::List(_) => {
                        done.push(Self::Opaque(rt::format_value(v)));
                    }
                },
                Out::Tuple(n) => {
                    let items = done.split_off(done.len() - n);
                    done.push(Self::Tuple(items));
                }
                Out::Variant(x) => {
                    let fields = done.split_off(done.len() - x.fields().len());
                    let family = match x.family() {
                        rt::Family::Result => Family::Result,
                        rt::Family::Option => Family::Option,
                        rt::Family::Error => Family::Error,
                        rt::Family::Named(name) => Family::Named(name.to_string()),
                    };
                    done.push(Self::Variant { family, tag: x.tag().to_owned(), fields });
                }
            }
        }
        done.pop().unwrap_or(Self::Unit)
    }
}

fn convert_in(value: &HostValue, declared: Option<&Declared>) -> Result<Value, Refused> {
    let mut work = vec![Build::Visit(value)];
    let mut done: Vec<Value> = Vec::new();
    while let Some(item) = work.pop() {
        match item {
            Build::Visit(v) => match v {
                HostValue::Unit => done.push(Value::Unit),
                HostValue::Bool(b) => done.push(Value::Bool(*b)),
                HostValue::Int(n) => done.push(Value::Int(n.clone())),
                HostValue::String(s) => done.push(Value::str(s)),
                HostValue::Tuple(items) => {
                    work.push(Build::Tuple(items.len()));
                    work.extend(items.iter().rev().map(Build::Visit));
                }
                HostValue::Variant { family, tag, fields } => {
                    let rt_family = check_constructor(family, tag, fields, declared)?;
                    work.push(Build::Variant(rt_family, tag, fields.len()));
                    work.extend(fields.iter().rev().map(Build::Visit));
                }
                HostValue::Opaque(text) => {
                    return Err(Refused(format!(
                        "An opaque value cannot be passed to a Telos program: {text}"
                    )));
                }
            },
            Build::Tuple(n) => {
                let items = done.split_off(done.len() - n);
                done.push(Value::tuple(items));
            }
            Build::Variant(family, tag, n) => {
                let fields = done.split_off(done.len() - n);
                if declared.is_some()
                    && family == rt::Family::Result
                    && tag == "Err"
                    && !fields.first().is_some_and(Value::is_error)
                {
                    let shown = fields.first().map(rt::format_value).unwrap_or_default();
                    return Err(Refused(format!("Err carries a declared error, got {shown}")));
                }
                done.push(Value::Variant(Rc::new(Variant::new(family, tag.into(), fields))));
            }
        }
    }
    Ok(done.pop().unwrap_or(Value::Unit))
}

/// The runtime family of `family`'s constructor `tag`, after checking its arity.
fn check_constructor(
    family: &Family,
    tag: &str,
    fields: &[HostValue],
    declared: Option<&Declared>,
) -> Result<rt::Family, Refused> {
    let (rt_family, arity) = match family {
        Family::Result => (rt::Family::Result, matches!(tag, "Ok" | "Err").then_some(1)),
        Family::Option => (
            rt::Family::Option,
            match tag {
                "Some" => Some(1),
                "None" => Some(0),
                _ => None,
            },
        ),
        Family::Error => {
            (rt::Family::Error, declared.map_or(Some(fields.len()), |d| d.errors.get(tag).copied()))
        }
        Family::Named(name) => {
            if declared.is_some() {
                return Err(Refused(format!(
                    "No sum type or machine named {name} takes host values"
                )));
            }
            (rt::Family::Named(name.as_str().into()), Some(fields.len()))
        }
    };
    match arity {
        None if *family == Family::Error => Err(Refused(format!("No error named {tag}"))),
        None => Err(Refused(format!("No constructor {tag} in {}", family_name(family)))),
        Some(n) if n != fields.len() && declared.is_some() => {
            Err(Refused(format!("{tag} takes {n} field(s), got {}", fields.len())))
        }
        Some(_) => Ok(rt_family),
    }
}

fn family_name(family: &Family) -> &str {
    match family {
        Family::Result => "Result",
        Family::Option => "Option",
        Family::Error => "error",
        Family::Named(name) => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared() -> Declared {
        Declared { errors: HashMap::from([("NotFound".to_owned(), 1)]) }
    }

    #[test]
    fn round_trips_exactly() {
        let big = Int::parse("-123456789012345678901234567890").expect("int");
        let v = HostValue::Tuple(vec![
            HostValue::Int(big),
            HostValue::string("é\u{1F600}"),
            HostValue::ok(HostValue::some(HostValue::Unit)),
            HostValue::err(HostValue::error("NotFound", vec![HostValue::Bool(true)])),
            HostValue::none(),
        ]);
        let rt = v.to_runtime(&declared()).expect("converts");
        assert_eq!(HostValue::from_runtime(&rt), v);
        assert_eq!(
            v.to_string(),
            "(-123456789012345678901234567890, \"é\u{1F600}\", Ok(Some(())), Err(NotFound(true)), None)"
        );
    }

    #[test]
    fn deep_values_do_not_recurse() {
        let mut v = HostValue::Unit;
        for i in 0..200_000 {
            v = HostValue::Tuple(vec![HostValue::int(i), v]);
        }
        let rt = v.to_runtime(&declared()).expect("converts");
        let back = HostValue::from_runtime(&rt);
        assert!(matches!(&back, HostValue::Tuple(items) if items.len() == 2));
        // Drop the deep host values without recursion.
        let mut stack = vec![back, v];
        while let Some(value) = stack.pop() {
            if let HostValue::Tuple(items) = value {
                stack.extend(items);
            }
        }
    }

    #[test]
    fn refuses_what_a_program_cannot_hold() {
        let d = declared();
        let refused = |v: HostValue| v.to_runtime(&d).expect_err("refused").0;
        assert_eq!(
            refused(HostValue::Opaque("<fn f>".into())),
            "An opaque value cannot be passed to a Telos program: <fn f>"
        );
        assert_eq!(refused(HostValue::error("Missing", vec![])), "No error named Missing");
        assert_eq!(
            refused(HostValue::error("NotFound", vec![])),
            "NotFound takes 1 field(s), got 0"
        );
        assert_eq!(
            refused(HostValue::err(HostValue::int(1))),
            "Err carries a declared error, got 1"
        );
        assert_eq!(
            refused(HostValue::Variant {
                family: Family::Option,
                tag: "Ok".into(),
                fields: vec![]
            }),
            "No constructor Ok in Option"
        );
        assert!(
            refused(HostValue::Variant {
                family: Family::Named("Door".into()),
                tag: "Open".into(),
                fields: vec![]
            })
            .starts_with("No sum type")
        );
    }
}
