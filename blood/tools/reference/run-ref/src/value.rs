//! Values as the case files write them (`conformance/README.md`, Values), to and from the host's.
use serde_json::{Map, Value as Json, json};
use telos_embed::{Family, HostValue, Int};

pub fn to_json(value: &HostValue) -> Json {
    let all = |values: &[HostValue]| values.iter().map(to_json).collect::<Vec<_>>();
    match value {
        HostValue::Unit => json!("unit"),
        HostValue::Bool(b) => json!({ "bool": b }),
        HostValue::Int(n) => json!({ "int": n.to_string() }),
        HostValue::Float(x) if x.is_finite() => json!({ "float": format!("{x:?}") }),
        HostValue::String(s) => json!({ "string": s }),
        HostValue::Range { first, last } => {
            json!({ "range": { "first": first.to_string(), "last": last.to_string() } })
        }
        HostValue::Tuple(items) => json!({ "tuple": all(items) }),
        HostValue::List(items) => json!({ "list": all(items) }),
        HostValue::Variant { family: Family::Result, tag, fields } if fields.len() == 1 => {
            let key = if tag == "Ok" { "ok" } else { "err" };
            json!({ key: to_json(&fields[0]) })
        }
        HostValue::Variant { family: Family::Error, tag, fields } => {
            json!({ "error": { "name": tag, "fields": all(fields) } })
        }
        HostValue::Variant { family, tag, fields } => {
            let family = match family {
                Family::Result => "Result",
                Family::Option => "Option",
                Family::Error => "error",
                Family::Named(name) => name,
            };
            json!({ "variant": { "family": family, "tag": tag, "fields": all(fields) } })
        }
        // The format has no records: one compares by its rendering, as does a float it cannot write.
        HostValue::Record(_) | HostValue::Float(_) => json!({ "opaque": value.to_string() }),
        HostValue::Opaque(text) => json!({ "opaque": text }),
    }
}

pub fn from_json(value: &Json) -> Result<HostValue, String> {
    let bad = || format!("not a value: {value}");
    if value == "unit" {
        return Ok(HostValue::Unit);
    }
    let object = value.as_object().filter(|o| o.len() == 1).ok_or_else(bad)?;
    let (key, v) = object.iter().next().ok_or_else(bad)?;
    let text = |v: &Json| v.as_str().map(str::to_owned).ok_or_else(bad);
    let int = |v: &Json| Int::parse(v.as_str().unwrap_or_default()).ok_or_else(bad);
    let all = |v: &Json| {
        v.as_array().ok_or_else(bad)?.iter().map(from_json).collect::<Result<Vec<_>, _>>()
    };
    let field = |o: &Map<String, Json>, name: &str| o.get(name).cloned().unwrap_or_default();
    let part = |name: &str| v.as_object().map_or(Json::Null, |o| field(o, name));
    Ok(match key.as_str() {
        "int" => HostValue::Int(int(v)?),
        "float" => {
            let x = text(v)?.parse::<f64>().map_err(|_| bad())?;
            HostValue::Float(if x.is_finite() { x } else { return Err(bad()) })
        }
        "bool" => HostValue::Bool(v.as_bool().ok_or_else(bad)?),
        "string" => HostValue::String(text(v)?),
        "tuple" => HostValue::Tuple(all(v)?),
        "list" => HostValue::List(all(v)?),
        "range" => HostValue::Range { first: int(&part("first"))?, last: int(&part("last"))? },
        "ok" => HostValue::ok(from_json(v)?),
        "err" => HostValue::err(from_json(v)?),
        "error" => HostValue::error(text(&part("name"))?, all(&part("fields"))?),
        "variant" => HostValue::Variant {
            family: match text(&part("family"))?.as_str() {
                "Option" => Family::Option,
                "Result" => Family::Result,
                "error" => Family::Error,
                other => Family::Named(other.to_owned()),
            },
            tag: text(&part("tag"))?,
            fields: all(&part("fields"))?,
        },
        "opaque" => HostValue::Opaque(text(v)?),
        _ => return Err(bad()),
    })
}
