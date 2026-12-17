//! A minimal JSON value with a deterministic, pretty encoding: object fields keep the
//! order they were built in (the contract builds them in a fixed order), arrays are
//! written as given, and nothing depends on hashing.

use std::fmt::Write as _;

/// A JSON value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Json {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A non-negative integer.
    Uint(u64),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Json>),
    /// An object, fields in order.
    Object(Vec<(String, Json)>),
}

impl Json {
    /// A string value.
    #[must_use]
    pub fn str(s: impl Into<String>) -> Self {
        Self::String(s.into())
    }

    /// An array of strings.
    #[must_use]
    pub fn strings<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> Self {
        Self::Array(items.into_iter().map(|s| Self::str(s.as_ref())).collect())
    }

    /// An object from fields.
    #[must_use]
    pub fn object(fields: impl IntoIterator<Item = (&'static str, Self)>) -> Self {
        Self::Object(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }

    /// The field `key` of an object.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The JSON text on one line, without spaces (as `JSON.stringify` writes it).
    #[must_use]
    pub fn encode(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            Self::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            Self::Object(fields) => {
                out.push('{');
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string(out, k);
                    out.push(':');
                    v.write_compact(out);
                }
                out.push('}');
            }
            scalar => scalar.write(out, 0),
        }
    }

    /// The JSON text, two-space indented, with a final newline. An array or object
    /// that fits in 72 characters prints on one line (`{ "kind": "int" }`).
    #[must_use]
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let indent = |out: &mut String, depth: usize| {
            out.push('\n');
            for _ in 0..depth {
                out.push_str("  ");
            }
        };
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Self::Uint(n) => {
                let _ = write!(out, "{n}");
            }
            Self::String(s) => write_string(out, s),
            Self::Array(items) if items.is_empty() => out.push_str("[]"),
            Self::Object(fields) if fields.is_empty() => out.push_str("{}"),
            Self::Array(_) | Self::Object(_) if self.inline(INLINE).is_some() => {
                out.push_str(&self.inline(INLINE).unwrap_or_default());
            }
            Self::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    indent(out, depth + 1);
                    item.write(out, depth + 1);
                }
                indent(out, depth);
                out.push(']');
            }
            Self::Object(fields) => {
                out.push('{');
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    indent(out, depth + 1);
                    write_string(out, k);
                    out.push_str(": ");
                    v.write(out, depth + 1);
                }
                indent(out, depth);
                out.push('}');
            }
        }
    }
}

/// The widest array or object [`Json::pretty`] writes on one line.
pub(crate) const INLINE: usize = 72;

impl Json {
    /// The value on one line, if it is at most `budget` characters.
    fn inline(&self, budget: usize) -> Option<String> {
        let mut out = String::new();
        self.write_inline(&mut out, budget)?;
        Some(out)
    }

    fn write_inline(&self, out: &mut String, budget: usize) -> Option<()> {
        match self {
            Self::Array(items) if !items.is_empty() => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    item.write_inline(out, budget)?;
                }
                out.push(']');
            }
            Self::Object(fields) if !fields.is_empty() => {
                out.push_str("{ ");
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write_string(out, k);
                    out.push_str(": ");
                    v.write_inline(out, budget)?;
                }
                out.push_str(" }");
            }
            other => other.write(out, 0),
        }
        (out.chars().count() <= budget).then_some(())
    }
}

/// Append `s` as a JSON string literal, escaped as `JSON.stringify` escapes it.
fn write_string(out: &mut String, s: &str) {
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
    use super::Json;

    #[test]
    fn pretty_is_indented_and_escaped() {
        let j = Json::object([
            ("a", Json::Array(vec![Json::Uint(1), Json::str("x\"\n")])),
            ("b", Json::Object(Vec::new())),
            ("c", Json::Null),
        ]);
        assert_eq!(j.pretty(), "{ \"a\": [1, \"x\\\"\\n\"], \"b\": {}, \"c\": null }\n");
        assert_eq!(j.encode(), "{\"a\":[1,\"x\\\"\\n\"],\"b\":{},\"c\":null}");
        let long = Json::Array((0..40).map(Json::Uint).collect());
        assert!(long.pretty().starts_with("[\n  0,\n  1,"));
    }
}
