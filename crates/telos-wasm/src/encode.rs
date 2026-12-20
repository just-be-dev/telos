//! Host values and diagnostics as JSON.
//!
//! A value is an object tagged by `t`:
//!
//! | Value                | JSON                                                         |
//! | -------------------- | ------------------------------------------------------------ |
//! | `()`                 | `{"t":"unit"}`                                               |
//! | `Bool`               | `{"t":"bool","v":true}`                                      |
//! | `Int` (exact)        | `{"t":"int","v":"-12345678901234567890"}` (decimal string)   |
//! | `Float` (provisional, audit P9) | `{"t":"float","v":"1.5"}` (shortest round-trip decimal string; `-0.0` keeps its sign; going in, `NaN`/`Infinity` parse and are refused as not finite) |
//! | `String`             | `{"t":"string","v":"text"}`                                  |
//! | `Range` (spec §2.3.7) | `{"t":"range","first":"1","last":"3"}` (inclusive bounds, decimal strings as for `int`) |
//! | `List<T>` (provisional, audit P6) | `{"t":"list","items":[...]}`                    |
//! | tuple                | `{"t":"tuple","items":[...]}`                                |
//! | `Ok`/`Err`, `Some`/`None`, an `error` value | `{"t":"variant","family":"Result" \| "Option" \| "error","tag":"Ok","fields":[...]}` |
//! | a sum type's or machine's constructor | `{"t":"variant","named":"Door","tag":"Open","fields":[...]}` (`named` is the union that declares the constructor, its nominal identity: spec §2.3.3) |
//! | record               | `{"t":"record","fields":{"age":...,"name":...}}` (out in field-name order; a repeated name is malformed) |
//! | function, handler... | `{"t":"opaque","text":"<fn f>"}` (out only; refused going in) |

#![forbid(unsafe_code)]

use std::rc::Rc;

use telos_core::{Diagnostic, Source, SourceMap, Span};
use telos_embed::{Family, HostValue, Int};
#[cfg(feature = "compiler")]
use telos_modules::Linked;

use crate::json::{Json, write_string};

/// Append `value` as JSON. Iterative, so a deeply nested value does not recurse.
pub fn write_value(out: &mut String, value: &HostValue) {
    enum Item<'a> {
        Value(&'a HostValue),
        Text(&'static str),
        Label(&'a str),
    }
    let mut work = vec![Item::Value(value)];
    while let Some(item) = work.pop() {
        match item {
            Item::Text(t) => out.push_str(t),
            Item::Label(name) => {
                write_string(out, name);
                out.push(':');
            }
            Item::Value(v) => match v {
                HostValue::Unit => out.push_str(r#"{"t":"unit"}"#),
                HostValue::Bool(b) => {
                    out.push_str(if *b {
                        r#"{"t":"bool","v":true}"#
                    } else {
                        r#"{"t":"bool","v":false}"#
                    });
                }
                HostValue::Int(n) => {
                    out.push_str(r#"{"t":"int","v":""#);
                    out.push_str(&n.to_string());
                    out.push_str(r#""}"#);
                }
                HostValue::Range { first, last } => {
                    out.push_str(r#"{"t":"range","first":""#);
                    out.push_str(&first.to_string());
                    out.push_str(r#"","last":""#);
                    out.push_str(&last.to_string());
                    out.push_str(r#""}"#);
                }
                HostValue::Float(x) => {
                    out.push_str(r#"{"t":"float","v":""#);
                    out.push_str(&float_text(*x));
                    out.push_str(r#""}"#);
                }
                HostValue::String(s) => {
                    out.push_str(r#"{"t":"string","v":"#);
                    write_string(out, s);
                    out.push('}');
                }
                HostValue::Opaque(text) => {
                    out.push_str(r#"{"t":"opaque","text":"#);
                    write_string(out, text);
                    out.push('}');
                }
                HostValue::List(items) | HostValue::Tuple(items) => {
                    out.push_str(if matches!(v, HostValue::List(_)) {
                        r#"{"t":"list","items":["#
                    } else {
                        r#"{"t":"tuple","items":["#
                    });
                    work.push(Item::Text("]}"));
                    for (i, x) in items.iter().enumerate().rev() {
                        work.push(Item::Value(x));
                        if i > 0 {
                            work.push(Item::Text(","));
                        }
                    }
                }
                HostValue::Record(fields) => {
                    out.push_str(r#"{"t":"record","fields":{"#);
                    work.push(Item::Text("}}"));
                    for (i, (name, x)) in fields.iter().enumerate().rev() {
                        work.push(Item::Value(x));
                        work.push(Item::Label(name));
                        if i > 0 {
                            work.push(Item::Text(","));
                        }
                    }
                }
                HostValue::Variant { family, tag, fields } => {
                    out.push_str(r#"{"t":"variant","#);
                    match family {
                        Family::Result => out.push_str(r#""family":"Result""#),
                        Family::Option => out.push_str(r#""family":"Option""#),
                        Family::Error => out.push_str(r#""family":"error""#),
                        Family::Named(name) => {
                            out.push_str(r#""named":"#);
                            write_string(out, name);
                        }
                    }
                    out.push_str(r#","tag":"#);
                    write_string(out, tag);
                    out.push_str(r#","fields":["#);
                    work.push(Item::Text("]}"));
                    for (i, x) in fields.iter().enumerate().rev() {
                        work.push(Item::Value(x));
                        if i > 0 {
                            work.push(Item::Text(","));
                        }
                    }
                }
            },
        }
    }
}

/// A float as the protocol writes it: the runtime's rendering (`1.0`, `-0.0`,
/// `1e100`), which JavaScript's `Number` reads back exactly; a non-finite value,
/// which the runtime never makes, as JavaScript spells it.
fn float_text(x: f64) -> String {
    if x.is_nan() {
        "NaN".to_owned()
    } else if x.is_infinite() {
        if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
    } else {
        format!("{x:?}")
    }
}

/// `value` as a [`Json::Raw`].
#[must_use]
pub fn value_json(value: &HostValue) -> Json {
    let mut out = String::new();
    write_value(&mut out, value);
    Json::Raw(out)
}

/// The values of `json`, an array.
///
/// # Errors
///
/// What is malformed.
pub fn read_values(json: &Json, what: &str) -> Result<Vec<HostValue>, String> {
    match json {
        Json::Array(items) => items.iter().map(read_value).collect(),
        _ => Err(format!("{what} must be an array of values")),
    }
}

/// The host value `json` encodes (the table in the module docs).
///
/// # Errors
///
/// What is malformed. Nesting is bounded by the JSON reader.
pub fn read_value(json: &Json) -> Result<HostValue, String> {
    let tag = match json.get("t") {
        Some(Json::String(t)) => t.as_str(),
        _ => return Err("a value must be an object with a string field t".to_owned()),
    };
    let field = |name: &str| json.get(name).ok_or_else(|| format!("a {tag} value needs {name}"));
    let string = |name: &str| match field(name)? {
        Json::String(s) => Ok(s.clone()),
        _ => Err(format!("{name} of a {tag} value must be a string")),
    };
    let int = |name: &str| {
        let text = string(name)?;
        Int::parse(&text).ok_or_else(|| {
            let article = if tag == "int" { "an" } else { "a" };
            format!("{name} of {article} {tag} value must be decimal digits, got {text:?}")
        })
    };
    Ok(match tag {
        "unit" => HostValue::Unit,
        "bool" => match field("v")? {
            Json::Bool(b) => HostValue::Bool(*b),
            _ => return Err("v of a bool value must be true or false".to_owned()),
        },
        "int" => HostValue::Int(int("v")?),
        "range" => HostValue::Range { first: int("first")?, last: int("last")? },
        "float" => {
            let text = string("v")?;
            match text.parse::<f64>() {
                // Rust also reads `inf` and `infinity`; JavaScript writes `Infinity`.
                Ok(x) if is_float_text(&text) => HostValue::Float(x),
                _ => {
                    return Err(format!(
                        "v of a float value must be a decimal number, got {text:?}"
                    ));
                }
            }
        }
        "string" => HostValue::String(string("v")?),
        "list" => HostValue::List(read_values(field("items")?, "items of a list")?),
        "opaque" => HostValue::Opaque(string("text")?),
        "tuple" => HostValue::Tuple(read_values(field("items")?, "items of a tuple")?),
        "record" => match field("fields")? {
            // The JSON reader refuses a repeated key, so a field cannot be given twice.
            Json::Object(fields) => HostValue::Record(
                fields
                    .iter()
                    .map(|(name, v)| Ok((name.clone(), read_value(v)?)))
                    .collect::<Result<_, String>>()?,
            ),
            _ => return Err("fields of a record value must be an object".to_owned()),
        },
        "variant" => {
            let family = match (json.get("family"), json.get("named")) {
                (Some(Json::String(f)), None) => match f.as_str() {
                    "Result" => Family::Result,
                    "Option" => Family::Option,
                    "error" => Family::Error,
                    _ => return Err(format!("unknown variant family {f:?}; use named")),
                },
                (None, Some(Json::String(name))) => Family::Named(name.clone()),
                _ => {
                    return Err("a variant needs a string family (Result, Option, error) or named"
                        .to_owned());
                }
            };
            let tag = string("tag")?;
            let fields = read_values(field("fields")?, "fields of a variant")?;
            HostValue::Variant { family, tag, fields }
        }
        other => return Err(format!("unknown value kind {other:?}")),
    })
}

/// Whether `text` is a JavaScript number's spelling: decimal digits with an optional
/// sign, fraction and exponent, or `NaN`/`Infinity` (refused later as not finite).
fn is_float_text(text: &str) -> bool {
    if matches!(text, "NaN" | "Infinity" | "-Infinity") {
        return true;
    }
    let body = text.strip_prefix('-').unwrap_or(text);
    let (mantissa, exponent) = match body.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e.strip_prefix(['+', '-']).unwrap_or(e))),
        None => (body, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mantissa_ok = match mantissa.split_once('.') {
        Some((whole, frac)) => digits(whole) && (frac.is_empty() || digits(frac)),
        None => digits(mantissa),
    };
    mantissa_ok && exponent.is_none_or(digits)
}

/// A diagnostic as JSON. `source` locates its span: `line` and `col` are the
/// TypeScript reference's (1-based, UTF-16 column), `offset` the UTF-16 offset an
/// editor uses; `rendered` is `Diagnostic::render`.
#[must_use]
pub fn diagnostic_json(d: &Diagnostic, source: Option<&Source>) -> Json {
    located_json(d, source.cloned().map(Located::One).as_ref())
}

/// What the spans of a program's diagnostics point into: one source, or the
/// modules of a linked (or rejected) graph.
#[derive(Clone, Debug)]
pub enum Located {
    /// A program of one source; spans are offsets into it.
    One(Source),
    /// A linked module graph: spans fall in one module's source, and linked names
    /// (`f@util`) are written as that module spells them.
    #[cfg(feature = "compiler")]
    Linked(Rc<Linked>),
    /// The sources of a graph that did not link.
    Sources(Rc<SourceMap>),
}

impl Located {
    /// The source `span` falls in, and the span within it.
    #[must_use]
    pub fn locate(&self, span: Span) -> Option<(&Source, Span)> {
        match self {
            Self::One(source) => Some((source, span)),
            #[cfg(feature = "compiler")]
            Self::Linked(linked) => linked.sources.local(span),
            Self::Sources(sources) => sources.local(span),
        }
    }

    /// `d`'s message for a reader of the module it points into.
    #[must_use]
    pub fn message(&self, d: &Diagnostic) -> String {
        match self {
            #[cfg(feature = "compiler")]
            Self::Linked(linked) => linked.source_names(&d.message, d.span.map(|s| s.start)),
            Self::One(_) | Self::Sources(_) => d.message.clone(),
        }
    }

    /// `d` rendered as `origin:line:col: severity[code]: message`.
    #[must_use]
    pub fn render(&self, d: &Diagnostic) -> String {
        match self {
            Self::One(source) => d.render(source),
            #[cfg(feature = "compiler")]
            Self::Linked(linked) => linked.render(d),
            Self::Sources(sources) => sources.render(d),
        }
    }

    /// Whether diagnostics name their module's origin (graphs do; one source does
    /// not, so single-source answers are unchanged).
    #[must_use]
    pub const fn names_origin(&self) -> bool {
        !matches!(self, Self::One(_))
    }
}

/// A diagnostic as JSON, located by `located` (see [`diagnostic_json`]). In a module
/// graph, `span`, `line`, `col` and `range` are within the module's own source and
/// `origin` names it (as the host's `loaded` answer did).
#[must_use]
pub fn located_json(d: &Diagnostic, located: Option<&Located>) -> Json {
    let message = located.map_or_else(|| d.message.clone(), |l| l.message(d));
    let mut fields = vec![
        ("phase".to_owned(), Json::str(d.phase.as_str())),
        ("severity".to_owned(), Json::str(d.severity.as_str())),
        ("code".to_owned(), Json::str(d.code.as_str())),
        ("message".to_owned(), Json::str(message)),
    ];
    let place = d.span.zip(located).and_then(|(span, l)| Some((l.locate(span)?, l)));
    if let Some(((source, span), located)) = place {
        if located.names_origin() {
            fields.push(("origin".to_owned(), Json::str(source.name())));
        }
        let start = source.position(span.start);
        let end = source.position(span.end);
        fields.push((
            "span".to_owned(),
            Json::object([
                ("start", Json::uint(u64::from(span.start))),
                ("end", Json::uint(u64::from(span.end))),
            ]),
        ));
        fields.push(("line".to_owned(), Json::uint(u64::from(start.line))));
        fields.push(("col".to_owned(), Json::uint(u64::from(start.utf16_column))));
        fields.push((
            "range".to_owned(),
            Json::object([
                ("from", Json::uint(u64::from(start.utf16_offset))),
                ("to", Json::uint(u64::from(end.utf16_offset))),
            ]),
        ));
    }
    if let Some(located) = located {
        fields.push(("rendered".to_owned(), Json::str(located.render(d))));
    }
    Json::Object(fields)
}

#[cfg(test)]
mod tests {
    use super::{read_value, write_value};
    use crate::json::parse;
    use telos_embed::{HostValue, Int};

    #[test]
    fn ranges_cross_as_their_bounds() {
        let big = "-123456789012345678901234567890";
        let range =
            HostValue::Range { first: Int::parse(big).expect("digits"), last: Int::from(3) };
        let mut out = String::new();
        write_value(&mut out, &range);
        assert_eq!(out, format!(r#"{{"t":"range","first":"{big}","last":"3"}}"#));
        assert_eq!(read_value(&parse(&out).expect("json")).expect("a range"), range);
        for (bad, why) in [
            (r#"{"t":"range","first":"1"}"#, "a range value needs last"),
            (r#"{"t":"range","first":1,"last":"3"}"#, "first of a range value must be a string"),
            (
                r#"{"t":"range","first":"1","last":"x"}"#,
                r#"last of a range value must be decimal digits, got "x""#,
            ),
        ] {
            assert_eq!(read_value(&parse(bad).expect("json")).expect_err("refused"), why);
        }
    }
}
