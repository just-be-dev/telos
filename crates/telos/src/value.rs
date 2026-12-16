//! Host values: what crosses the embedding boundary (design note seam 4).
//!
//! [`HostValue`] is owned by this crate, not by `telos-runtime`, so the interpreter can
//! change its value layout without changing the host API. Conversion is exact: an
//! [`Int`] is unbounded both ways, strings are passed through unchanged, and every
//! runtime value has exactly one host form. Values a host cannot build (functions,
//! partial applications, constructors, handlers) come out as [`HostValue::Opaque`] with
//! the runtime's rendering and are refused going in. Records keep their field names
//! and union values their declaring union (their nominal identity, spec §2.3.3), so
//! both survive a round trip.
//!
//! Both directions use an explicit work stack, so a deeply nested value (a long chain
//! of tuples) does not recurse on the native or Wasm stack while it is converted.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::rc::Rc;

use telos_runtime::value::{self as rt, Record, Variant};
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
    /// A tagged union (by the name of the `type` that declares the constructor) or a
    /// machine's states.
    Named(String),
}

/// A value as the host sees it.
///
/// Equality is structural, with a `Float` compared as IEEE 754 does (provisional:
/// audit decision P9), so `HostValue` is `PartialEq` but not `Eq`.
#[derive(Clone, Debug, PartialEq)]
pub enum HostValue {
    /// `()`.
    Unit,
    /// `Bool`.
    Bool(bool),
    /// `Int`, exact and unbounded.
    Int(Int),
    /// `Float`: a finite IEEE 754 binary64 value (provisional: audit decision P9).
    Float(f64),
    /// `String`.
    String(String),
    /// `List<T>`, items in order (provisional: audit decision P6).
    List(Vec<HostValue>),
    /// A tuple of two or more items.
    Tuple(Vec<HostValue>),
    /// `Range`: the `Int`s from `first` to `last` inclusive (spec §2.3.7), by its
    /// bounds; empty when `first > last`.
    Range {
        /// The first integer.
        first: Int,
        /// The last integer.
        last: Int,
    },
    /// A constructed value: `Ok(1)`, `None`, `NotFound("x")`.
    Variant {
        /// Its family.
        family: Family,
        /// The constructor name.
        tag: String,
        /// The fields, in order.
        fields: Vec<HostValue>,
    },
    /// A record (spec §2.3.2): its fields by name.
    Record(BTreeMap<String, HostValue>),
    /// A function, partial application, constructor, handler, prelude function
    /// (`List.map`, `boundary`) or traversal view (`Range.by(1..8, 2)`,
    /// `String.scalars("abc")`): the host may look at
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
                // An opaque item or a non-finite Float inside: no Telos rendering.
                _ => write!(f, "{self:?}"),
            },
        }
    }
}

/// Why a host value cannot enter a program. The message is the host diagnostic's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refused(pub(crate) String);

/// What a program declares that host values may name: its `error` declarations and
/// tagged unions, with their constructors' field counts.
#[derive(Clone, Debug, Default)]
pub(crate) struct Declared {
    pub(crate) errors: HashMap<String, usize>,
    /// For each union, the constructors it declares itself (not those it spreads in:
    /// their values belong to the union that declares them).
    pub(crate) unions: HashMap<String, HashMap<String, usize>>,
    /// The declarations the type check of host values follows.
    pub(crate) types: crate::conform::Types,
}

enum Build<'a> {
    Visit(&'a HostValue),
    Tuple(usize),
    List(usize),
    Variant(rt::Family, &'a str, usize),
    Record(Vec<&'a str>),
}

impl HostValue {
    /// The runtime value, checking every constructor against `declared`: `Ok`, `Err`
    /// and `Some` take one field, `None` none; `Err` carries an `error` value
    /// (§8.2); an error or union constructor must be declared with that many fields.
    /// Machine states are refused.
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
            List(usize),
            Variant(&'a Variant),
            Record(&'a Record),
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
                    Value::Float(x) => done.push(Self::Float(*x)),
                    Value::Range(r) => {
                        done.push(Self::Range { first: r.first.clone(), last: r.last.clone() });
                    }
                    Value::Tuple(t) => {
                        work.push(Out::Tuple(t.items().len()));
                        work.extend(t.items().iter().rev().map(Out::Visit));
                    }
                    Value::List(t) => {
                        work.push(Out::List(t.items().len()));
                        work.extend(t.items().iter().rev().map(Out::Visit));
                    }
                    // A prelude view built from a constructor no program can write
                    // (`reversed(xs)`) crosses like the other views.
                    Value::Variant(x) if x.tag().starts_with('#') => {
                        done.push(Self::Opaque(rt::format_value(v)));
                    }
                    Value::Variant(x) => {
                        work.push(Out::Variant(x));
                        work.extend(x.fields().iter().rev().map(Out::Visit));
                    }
                    Value::Record(r) => {
                        work.push(Out::Record(r));
                        work.extend(r.fields().iter().rev().map(|(_, v)| Out::Visit(v)));
                    }
                    // A traversal view (§2.3.8) has no host form: the host sees how it
                    // was built, `Range.by(1..8, 2)`, and cannot pass it back.
                    Value::View(_)
                    | Value::Constructor(_)
                    | Value::Closure(_)
                    | Value::Partial(_)
                    | Value::Handler(_)
                    | Value::Builtin(_) => done.push(Self::Opaque(rt::format_value(v))),
                },
                Out::Tuple(n) => {
                    let items = done.split_off(done.len() - n);
                    done.push(Self::Tuple(items));
                }
                Out::Record(r) => {
                    let values = done.split_off(done.len() - r.fields().len());
                    let names = r.fields().iter().map(|(n, _)| n.to_string());
                    done.push(Self::Record(names.zip(values).collect()));
                }
                Out::List(n) => {
                    let items = done.split_off(done.len() - n);
                    done.push(Self::List(items));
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
                HostValue::Float(x) if x.is_finite() => done.push(Value::Float(*x)),
                HostValue::Float(x) => {
                    return Err(Refused(format!("A Float must be finite, got {x}")));
                }
                HostValue::Range { first, last } => {
                    let range = rt::IntRange { first: first.clone(), last: last.clone() };
                    done.push(Value::Range(Rc::new(range)));
                }
                HostValue::Tuple(items) => {
                    work.push(Build::Tuple(items.len()));
                    work.extend(items.iter().rev().map(Build::Visit));
                }
                HostValue::List(items) => {
                    work.push(Build::List(items.len()));
                    work.extend(items.iter().rev().map(Build::Visit));
                }
                HostValue::Variant { family, tag, fields } => {
                    let rt_family = check_constructor(family, tag, fields, declared)?;
                    work.push(Build::Variant(rt_family, tag, fields.len()));
                    work.extend(fields.iter().rev().map(Build::Visit));
                }
                HostValue::Record(fields) => {
                    work.push(Build::Record(fields.keys().map(String::as_str).collect()));
                    work.extend(fields.values().rev().map(Build::Visit));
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
            Build::Record(names) => {
                let values = done.split_off(done.len() - names.len());
                let fields = names.into_iter().map(rt::Name::from).zip(values).collect();
                done.push(Value::Record(Rc::new(Record::new(fields))));
            }
            Build::List(n) => {
                let items = done.split_off(done.len() - n);
                done.push(Value::list(items));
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
            let arity = match declared {
                None => Some(fields.len()),
                Some(d) => {
                    let Some(ctors) = d.unions.get(name) else {
                        return Err(Refused(format!("No union named {name} takes host values")));
                    };
                    ctors.get(tag).copied()
                }
            };
            (rt::Family::Named(name.as_str().into()), arity)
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

/// The constructors each union of `program` declares, for [`Declared::unions`].
pub(crate) fn declared_unions(
    program: &telos_syntax::ast::Program,
) -> HashMap<String, HashMap<String, usize>> {
    use telos_syntax::ast::{Alternative, Decl, TypeBody};
    let mut out: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for decl in &program.decls {
        let Decl::Type(t) = decl else { continue };
        let TypeBody::Union(alts) = &t.body else { continue };
        let ctors = alts.iter().filter_map(|a| match a {
            Alternative::Ctor { name, fields, .. } => Some((name.name.clone(), fields.len())),
            Alternative::Spread(_) => None,
        });
        out.entry(t.name.name.clone()).or_default().extend(ctors);
    }
    out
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
        let shape = HashMap::from([("Circle".to_owned(), 1), ("Empty".to_owned(), 0)]);
        Declared {
            errors: HashMap::from([("NotFound".to_owned(), 1)]),
            unions: HashMap::from([("Shape".to_owned(), shape)]),
            types: crate::conform::Types::default(),
        }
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

    // Provisional: audit decisions P6, P9.
    #[test]
    fn floats_and_lists_have_host_forms() {
        let v = HostValue::List(vec![
            HostValue::Float(1.5),
            HostValue::Float(-0.0),
            HostValue::List(vec![HostValue::Tuple(vec![HostValue::int(1), HostValue::Float(2.0)])]),
        ]);
        let rt = v.to_runtime(&declared()).expect("converts");
        assert_eq!(HostValue::from_runtime(&rt), v);
        assert_eq!(v.to_string(), "[1.5, -0.0, [(1, 2.0)]]");
        assert_eq!(HostValue::List(Vec::new()).to_string(), "[]");
        for x in [f64::NAN, f64::INFINITY] {
            let nested = HostValue::List(vec![HostValue::Float(x)]);
            let refused = nested.to_runtime(&declared()).expect_err("refused").0;
            assert!(refused.starts_with("A Float must be finite"), "{refused}");
        }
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
            .starts_with("No union named Door")
        );
        let circle = |fields| HostValue::Variant {
            family: Family::Named("Shape".into()),
            tag: "Circle".into(),
            fields,
        };
        assert_eq!(refused(circle(vec![])), "Circle takes 1 field(s), got 0");
    }

    #[test]
    fn record_fields_and_union_tags_round_trip() {
        let circle = HostValue::Variant {
            family: Family::Named("Shape".into()),
            tag: "Circle".into(),
            fields: vec![HostValue::int(2)],
        };
        let v = HostValue::Record(BTreeMap::from([
            ("shape".to_owned(), circle),
            ("name".to_owned(), HostValue::string("c")),
            ("tags".to_owned(), HostValue::Record(BTreeMap::new())),
        ]));
        let rt = v.to_runtime(&declared()).expect("converts");
        assert_eq!(HostValue::from_runtime(&rt), v);
        assert_eq!(v.to_string(), "{ name: \"c\", shape: Circle(2), tags: {} }");
    }
}
