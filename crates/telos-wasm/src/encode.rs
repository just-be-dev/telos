//! Host values and diagnostics as JSON.
//!
//! A value is an object tagged by `t`:
//!
//! | Value                | JSON                                                         |
//! | -------------------- | ------------------------------------------------------------ |
//! | `()`                 | `{"t":"unit"}`                                               |
//! | `Bool`               | `{"t":"bool","v":true}`                                      |
//! | `Int` (exact)        | `{"t":"int","v":"-12345678901234567890"}` (decimal string)   |
//! | `String`             | `{"t":"string","v":"text"}`                                  |
//! | tuple                | `{"t":"tuple","items":[...]}`                                |
//! | `Ok`/`Err`, `Some`/`None`, an `error` value | `{"t":"variant","family":"Result" \| "Option" \| "error","tag":"Ok","fields":[...]}` |
//! | a sum type's or machine's constructor | `{"t":"variant","named":"Door","tag":"Open","fields":[...]}` |
//! | function, handler... | `{"t":"opaque","text":"<fn f>"}` (out only; refused going in) |

#![forbid(unsafe_code)]

use telos::{Family, HostValue, Int};
use telos_core::{Diagnostic, Source};

use crate::json::{Json, write_string};

/// Append `value` as JSON. Iterative, so a deeply nested value does not recurse.
pub fn write_value(out: &mut String, value: &HostValue) {
    enum Item<'a> {
        Value(&'a HostValue),
        Text(&'static str),
    }
    let mut work = vec![Item::Value(value)];
    while let Some(item) = work.pop() {
        match item {
            Item::Text(t) => out.push_str(t),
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
                HostValue::Tuple(items) => {
                    out.push_str(r#"{"t":"tuple","items":["#);
                    work.push(Item::Text("]}"));
                    for (i, x) in items.iter().enumerate().rev() {
                        work.push(Item::Value(x));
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
    Ok(match tag {
        "unit" => HostValue::Unit,
        "bool" => match field("v")? {
            Json::Bool(b) => HostValue::Bool(*b),
            _ => return Err("v of a bool value must be true or false".to_owned()),
        },
        "int" => {
            let text = string("v")?;
            match Int::parse(&text) {
                Some(n) => HostValue::Int(n),
                None => {
                    return Err(format!("v of an int value must be decimal digits, got {text:?}"));
                }
            }
        }
        "string" => HostValue::String(string("v")?),
        "opaque" => HostValue::Opaque(string("text")?),
        "tuple" => HostValue::Tuple(read_values(field("items")?, "items of a tuple")?),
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

/// A diagnostic as JSON. `source` locates its span: `line` and `col` are the
/// TypeScript reference's (1-based, UTF-16 column), `offset` the UTF-16 offset an
/// editor uses; `rendered` is `Diagnostic::render`.
#[must_use]
pub fn diagnostic_json(d: &Diagnostic, source: Option<&Source>) -> Json {
    let mut fields = vec![
        ("phase".to_owned(), Json::str(d.phase.as_str())),
        ("severity".to_owned(), Json::str(d.severity.as_str())),
        ("code".to_owned(), Json::str(d.code.as_str())),
        ("message".to_owned(), Json::str(d.message.clone())),
    ];
    if let (Some(span), Some(source)) = (d.span, source) {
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
    if let Some(source) = source {
        fields.push(("rendered".to_owned(), Json::str(d.render(source))));
    }
    Json::Object(fields)
}
