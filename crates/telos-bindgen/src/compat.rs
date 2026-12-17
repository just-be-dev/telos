//! The contract check bindings run at load: is the loaded program's host contract
//! the one the bindings were generated from? Compared section by section, not by
//! fingerprint, so a stale binding is named precisely and a digest collision cannot
//! pass. The same rules as telos-js's `contractDifferences` (`src/bind/index.ts`):
//!
//! - Sections are `module`, `entry NAME`, `effect KEY`, `type KEY` and `error KEY`.
//! - What only describes the interface for readers (`compatibility`, `modules`,
//!   `visibility`, `row`, printed `type`s, `written` annotations) is left out, as are
//!   fields this reader does not know, so a field added within contract version 1
//!   does not break a binding.
//! - Each difference is one line: `entry abs changed at params[0].name`,
//!   `effect Terminal changed at operations (length 2 -> 3)`, `entry abs is gone`,
//!   `type Sku is new`.

use serde_json::{Map, Value};

use crate::canonical;
use crate::model::{CONTRACT, VERSION};

const TYPE_KEYS: &[&str] = &[
    "kind", "items", "item", "ok", "errors", "fields", "rest", "ref", "args", "name", "type",
    "params", "result", "requires", "effect", "of", "text",
];
const ENTRY: &[&str] = &[
    "name",
    "module",
    "type_params",
    "params",
    "result",
    "requires",
    "instances",
    "callback_params",
    "start",
    "unsupported",
];
const EFFECT: &[&str] =
    &["name", "module", "declared", "type_params", "keys", "includes", "operations"];
const TYPE_DECL: &[&str] = &["name", "module", "kind", "type_params", "alternatives", "target"];
const ERROR_DECL: &[&str] = &["name", "module", "fields"];

/// What differs between the contract `expected` (the document the bindings embed)
/// and `found` (the loaded program's, for the same entries): one line per section,
/// empty when the program fits.
///
/// # Errors
///
/// When either text is not a host contract document of version 1.
pub fn differences(expected: &str, found: &str) -> Result<Vec<String>, String> {
    let want = sections(expected)?;
    let got = sections(found)?;
    let mut out = Vec::new();
    for (section, text) in &want {
        match got.iter().find(|(s, _)| s == section) {
            None => out.push(format!("{section} is gone")),
            Some((_, other)) if other != text => {
                out.push(format!("{section} changed{}", first_difference(text, other)));
            }
            Some(_) => {}
        }
    }
    for (section, _) in &got {
        if !want.iter().any(|(s, _)| s == section) {
            out.push(format!("{section} is new"));
        }
    }
    Ok(out)
}

/// The parts of a contract a host depends on, by section, in document order, each
/// as canonical JSON.
///
/// # Errors
///
/// When `text` is not a host contract document of version 1.
pub fn sections(text: &str) -> Result<Vec<(String, String)>, String> {
    let document: Value =
        serde_json::from_str(text).map_err(|e| format!("not a host contract document: {e}"))?;
    let Value::Object(doc) = &document else {
        return Err("not a host contract document".to_owned());
    };
    if doc.get("contract").and_then(Value::as_str) != Some(CONTRACT) {
        return Err("not a host contract document".to_owned());
    }
    match doc.get("version").and_then(Value::as_u64) {
        Some(VERSION) => {}
        _ => {
            let v = doc.get("version").map_or_else(|| "undefined".to_owned(), Value::to_string);
            return Err(format!(
                "host contract version {v} is not supported (bindings read version {VERSION})"
            ));
        }
    }
    let mut out = Vec::new();
    out.push((
        "module".to_owned(),
        canonical::encode(&project_type(doc.get("module").unwrap_or(&Value::Null))),
    ));
    if let Some(Value::Array(entries)) = doc.get("entries") {
        for e in entries {
            if let Value::Object(o) = e {
                let name = o.get("name").map_or_else(String::new, display);
                out.push((
                    format!("entry {name}"),
                    canonical::encode(&pick(e, ENTRY, &["result"])),
                ));
            }
        }
    }
    for (field, label, keys, types) in [
        ("effects", "effect", EFFECT, &[][..]),
        ("types", "type", TYPE_DECL, &["target"][..]),
        ("errors", "error", ERROR_DECL, &[][..]),
    ] {
        if let Some(Value::Object(map)) = doc.get(field) {
            for (key, decl) in map {
                out.push((format!("{label} {key}"), canonical::encode(&pick(decl, keys, types))));
            }
        }
    }
    Ok(out)
}

/// A string as itself, anything else as JSON (as JS's `String(x)` reads for the
/// values a name can be).
fn display(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// A type's interface: its structure, without what only describes it.
fn project_type(t: &Value) -> Value {
    match t {
        Value::Array(items) => Value::Array(items.iter().map(project_type).collect()),
        Value::Object(o) => {
            let mut out = Map::new();
            for key in TYPE_KEYS {
                if let Some(v) = o.get(*key) {
                    out.insert((*key).to_owned(), project_type(v));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn pick(o: &Value, keys: &[&str], types: &[&str]) -> Value {
    let Value::Object(o) = o else { return Value::Null };
    let mut out = Map::new();
    for key in keys {
        let Some(v) = o.get(*key) else { continue };
        let each = |f: fn(&Value) -> Value| match v {
            Value::Array(items) => Value::Array(items.iter().map(f).collect()),
            _ => Value::Null,
        };
        let projected = if types.contains(key) {
            project_type(v)
        } else {
            match *key {
                "params" | "fields" => each(|f| pick(f, &["name", "type"], &["type"])),
                "operations" => each(|op| pick(op, &["name", "params", "answer"], &["answer"])),
                "alternatives" => each(|a| pick(a, &["name", "owner", "fields"], &[])),
                "instances" => each(|i| pick(i, &["effect", "args"], &["args"])),
                _ => project_type(v),
            }
        };
        out.insert((*key).to_owned(), projected);
    }
    Value::Object(out)
}

/// ` at PATH` for the first place two canonical texts differ, if found.
fn first_difference(a: &str, b: &str) -> String {
    let (Ok(a), Ok(b)) = (serde_json::from_str::<Value>(a), serde_json::from_str::<Value>(b))
    else {
        return String::new();
    };
    match diff_path(&a, &b, "") {
        Some(path) if !path.is_empty() => format!(" at {path}"),
        _ => String::new(),
    }
}

fn diff_path(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                return Some(format!("{at} (length {} -> {})", a.len(), b.len()));
            }
            a.iter()
                .zip(b)
                .enumerate()
                .find_map(|(i, (x, y))| diff_path(x, y, &format!("{at}[{i}]")))
        }
        (Value::Object(a), Value::Object(b)) => {
            let mut keys: Vec<&String> = a.keys().collect();
            keys.extend(b.keys().filter(|k| !a.contains_key(*k)));
            keys.into_iter().find_map(|k| {
                let path = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
                diff_path(a.get(k).unwrap_or(&Value::Null), b.get(k).unwrap_or(&Value::Null), &path)
            })
        }
        _ if a == b => None,
        _ => Some(at.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(entries: &str) -> String {
        format!(
            r#"{{"contract":"telos.host-contract","version":1,"module":"m","compatibility":"x",
            "entries":[{entries}],"effects":{{}},"types":{{}},"errors":{{}}}}"#
        )
    }

    #[test]
    fn reader_only_fields_and_unknown_fields_do_not_count() {
        let a = doc(
            r#"{"name":"abs","params":[{"name":"n","type":{"kind":"int","text":"Int"},"written":"Int"}]}"#,
        );
        let b = doc(
            r#"{"name":"abs","new_field":1,"params":[{"name":"n","type":{"kind":"int","text":"Int"},"written":null}]}"#,
        );
        assert_eq!(differences(&a, &b), Ok(vec![]));
    }

    #[test]
    fn each_difference_names_its_section_and_path() {
        let a =
            doc(r#"{"name":"abs","params":[{"name":"n","type":{"kind":"int"}}]},{"name":"old"}"#);
        let b =
            doc(r#"{"name":"abs","params":[{"name":"m","type":{"kind":"int"}}]},{"name":"new"}"#);
        assert_eq!(
            differences(&a, &b),
            Ok(vec![
                "entry abs changed at params[0].name".to_owned(),
                "entry old is gone".to_owned(),
                "entry new is new".to_owned(),
            ])
        );
    }

    #[test]
    fn another_version_is_refused() {
        let v2 = doc("").replace("\"version\":1", "\"version\":2");
        assert_eq!(
            differences(&doc(""), &v2),
            Err("host contract version 2 is not supported (bindings read version 1)".to_owned())
        );
    }
}
