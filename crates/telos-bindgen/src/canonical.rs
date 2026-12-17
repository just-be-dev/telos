//! Canonical JSON and digests: the byte-exact forms behind contract fingerprints and
//! the manifest's file digests, specified so a JS harness can compute the same.
//!
//! **Canonical JSON** is the value on one line without spaces, object keys sorted by
//! Unicode code point (recursively), arrays in order, strings escaped as
//! `JSON.stringify` escapes them, integers in decimal. **FNV-1a 64** over the UTF-8
//! bytes, written `fnv1a64:` and 16 lowercase hex digits. It detects change; it is
//! not a defence against someone forging a collision.

use std::fmt::Write as _;

use serde_json::Value;

/// The canonical form of `value`.
#[must_use]
pub fn encode(value: &Value) -> String {
    let mut out = String::new();
    write(&mut out, value);
    out
}

/// The fingerprint of a host contract: the digest of its canonical form without
/// the top-level `compatibility` field.
#[must_use]
pub fn fingerprint(contract: &Value) -> String {
    let text = match contract {
        Value::Object(map) => {
            let mut map = map.clone();
            map.remove("compatibility");
            encode(&Value::Object(map))
        }
        other => encode(other),
    };
    digest(text.as_bytes())
}

/// The FNV-1a 64 digest of `bytes`, as `fnv1a64:` and 16 hex digits.
#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("fnv1a64:{hash:016x}")
}

fn write(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let _ = write!(out, "{n}");
        }
        Value::String(s) => string(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(out, item);
            }
            out.push(']');
        }
        Value::Object(map) => {
            // Sort explicitly: the map's own order depends on serde_json's features.
            // Code point order is UTF-8 byte order, which `str`'s `Ord` is.
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                string(out, k);
                out.push(':');
                write(out, &map[k]);
            }
            out.push('}');
        }
    }
}

/// `s` as a JSON string literal, escaped as `JSON.stringify` escapes it.
fn string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_sorted_and_nothing_is_spaced() {
        let v: Value =
            serde_json::from_str(r#"{ "b": [1, {"z": null, "a": "x\n\"é"}], "a": true }"#)
                .unwrap_or_default();
        assert_eq!(encode(&v), r#"{"a":true,"b":[1,{"a":"x\n\"é","z":null}]}"#);
    }

    #[test]
    fn fnv1a64_matches_the_reference_vectors() {
        assert_eq!(digest(b""), "fnv1a64:cbf29ce484222325");
        assert_eq!(digest(b"a"), "fnv1a64:af63dc4c8601ec8c");
        assert_eq!(digest(b"foobar"), "fnv1a64:85944171f73967e8");
    }

    #[test]
    fn the_fingerprint_ignores_compatibility() {
        let a: Value =
            serde_json::from_str(r#"{"compatibility":{"std":"1"},"x":1}"#).unwrap_or_default();
        let b: Value =
            serde_json::from_str(r#"{"x":1,"compatibility":{"std":"2"}}"#).unwrap_or_default();
        assert_eq!(fingerprint(&a), fingerprint(&b));
        assert_eq!(fingerprint(&a), digest(br#"{"x":1}"#));
    }
}
