//! A small JSON reader and writer for the messages that cross the Wasm boundary
//! (`docs/rust-design.md`, "Diagnostic and value encoding across Wasm": hand-written,
//! no dependency).
//!
//! The reader accepts RFC 8259 JSON. It keeps numbers as their text (so a budget or an
//! `Int` never passes through a float), rejects lone UTF-16 surrogates in escapes and
//! bounds nesting at [`MAX_DEPTH`], so malformed or hostile input is an error, never a
//! panic or a stack overflow. The writer escapes as `JSON.stringify` does, so the
//! output of the native and the Wasm build compare byte for byte.

#![forbid(unsafe_code)]

use std::fmt::Write as _;

/// The deepest nesting of arrays and objects a message may have. A host value nested
/// deeper than this (about 300 tuples, since a value takes up to three levels per
/// item) is refused as malformed rather than risking the Wasm stack.
pub const MAX_DEPTH: usize = 1000;

/// A parsed JSON value. Objects keep their keys in order; a repeated key is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Json {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number, as written.
    Number(String),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Json>),
    /// An object, in source order.
    Object(Vec<(String, Json)>),
    /// Already-encoded JSON text, written as is (output only).
    Raw(String),
}

// Default drop glue would recurse through the tree, including completed
// subtrees discarded on a parse error. Empty each container before dropping it.
impl Drop for Json {
    fn drop(&mut self) {
        fn take_children(value: &mut Json, pending: &mut Vec<Json>) {
            match value {
                Json::Array(items) => pending.append(items),
                Json::Object(fields) => pending.extend(fields.drain(..).map(|(_, v)| v)),
                _ => {}
            }
        }

        let mut pending = Vec::new();
        take_children(self, &mut pending);
        while let Some(mut child) = pending.pop() {
            take_children(&mut child, &mut pending);
        }
    }
}

impl Json {
    /// The value of `key` in an object.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// An object from `(key, value)` pairs.
    #[must_use]
    pub fn object<const N: usize>(fields: [(&str, Self); N]) -> Self {
        Self::Object(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }

    /// A string value.
    #[must_use]
    pub fn str(s: impl Into<String>) -> Self {
        Self::String(s.into())
    }

    /// A number from an unsigned integer.
    #[must_use]
    pub fn uint(n: u64) -> Self {
        Self::Number(n.to_string())
    }

    /// An array of strings.
    #[must_use]
    pub fn strings<'a>(items: impl IntoIterator<Item = &'a str>) -> Self {
        Self::Array(items.into_iter().map(Self::str).collect())
    }

    /// The JSON text. Iterative, so writing does not recurse.
    #[must_use]
    pub fn encode(&self) -> String {
        enum Item<'a> {
            Value(&'a Json),
            Text(&'static str),
            Key(&'a str),
        }
        let mut out = String::new();
        let mut work = vec![Item::Value(self)];
        while let Some(item) = work.pop() {
            match item {
                Item::Text(t) => out.push_str(t),
                Item::Key(k) => {
                    write_string(&mut out, k);
                    out.push(':');
                }
                Item::Value(v) => match v {
                    Self::Null => out.push_str("null"),
                    Self::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                    Self::Number(n) | Self::Raw(n) => out.push_str(n),
                    Self::String(s) => write_string(&mut out, s),
                    Self::Array(items) => {
                        out.push('[');
                        work.push(Item::Text("]"));
                        for (i, x) in items.iter().enumerate().rev() {
                            work.push(Item::Value(x));
                            if i > 0 {
                                work.push(Item::Text(","));
                            }
                        }
                    }
                    Self::Object(fields) => {
                        out.push('{');
                        work.push(Item::Text("}"));
                        for (i, (k, x)) in fields.iter().enumerate().rev() {
                            work.push(Item::Value(x));
                            work.push(Item::Key(k));
                            if i > 0 {
                                work.push(Item::Text(","));
                            }
                        }
                    }
                },
            }
        }
        out
    }
}

/// Append `s` as a JSON string literal, escaped as `JSON.stringify` escapes it.
pub fn write_string(out: &mut String, s: &str) {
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

/// Why a message is not JSON: what and at which byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// What is wrong.
    pub message: String,
    /// The byte offset in the message.
    pub offset: usize,
}

/// Parse a complete JSON text.
///
/// # Errors
///
/// A [`ParseError`] for anything that is not exactly one JSON value (whitespace
/// around it allowed), nesting past [`MAX_DEPTH`] or a lone surrogate escape.
pub fn parse(text: &str) -> Result<Json, ParseError> {
    let mut p = Parser { bytes: text.as_bytes(), text, pos: 0 };
    let value = p.value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(p.error("unexpected text after the JSON value"));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    text: &'a str,
    pos: usize,
}

impl Parser<'_> {
    fn error(&self, message: &str) -> ParseError {
        ParseError { message: message.to_owned(), offset: self.pos }
    }

    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.pos) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        if self.bytes.get(self.pos) == Some(&b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json, ParseError> {
        if self.bytes[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            Ok(value)
        } else {
            Err(self.error("unexpected character"))
        }
    }

    fn key(&mut self, fields: &[(String, Json)]) -> Result<String, ParseError> {
        self.skip_ws();
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(self.error("expected a string key"));
        }
        let key = self.string()?;
        if fields.iter().any(|(k, _)| *k == key) {
            return Err(self.error("repeated key"));
        }
        self.skip_ws();
        if !self.eat(b':') {
            return Err(self.error("expected :"));
        }
        Ok(key)
    }

    fn value(&mut self) -> Result<Json, ParseError> {
        // One frame per open container, each waiting for its next child.
        // A recursive reader can exhaust the debug Wasm stack before MAX_DEPTH.
        enum Frame {
            Array(Vec<Json>),
            Object(Vec<(String, Json)>, String),
        }

        let mut stack = Vec::new();
        'next: loop {
            self.skip_ws();
            let mut value = match self.bytes.get(self.pos) {
                None => return Err(self.error("unexpected end of input")),
                Some(b'n') => self.literal("null", Json::Null)?,
                Some(b't') => self.literal("true", Json::Bool(true))?,
                Some(b'f') => self.literal("false", Json::Bool(false))?,
                Some(b'"') => Json::String(self.string()?),
                Some(b'-' | b'0'..=b'9') => self.number()?,
                Some(b'[' | b'{') if stack.len() >= MAX_DEPTH => {
                    return Err(self.error("nested too deeply"));
                }
                Some(b'[') => {
                    self.pos += 1;
                    self.skip_ws();
                    if !self.eat(b']') {
                        stack.push(Frame::Array(Vec::new()));
                        continue;
                    }
                    Json::Array(Vec::new())
                }
                Some(b'{') => {
                    self.pos += 1;
                    self.skip_ws();
                    if !self.eat(b'}') {
                        stack.push(Frame::Object(Vec::new(), self.key(&[])?));
                        continue;
                    }
                    Json::Object(Vec::new())
                }
                Some(_) => return Err(self.error("unexpected character")),
            };

            // Finish enclosing containers until a sibling needs parsing.
            while let Some(parent) = stack.pop() {
                self.skip_ws();
                value = match parent {
                    Frame::Array(mut items) => {
                        items.push(value);
                        if self.eat(b']') {
                            Json::Array(items)
                        } else if self.eat(b',') {
                            stack.push(Frame::Array(items));
                            continue 'next;
                        } else {
                            return Err(self.error("expected , or ]"));
                        }
                    }
                    Frame::Object(mut fields, key) => {
                        fields.push((key, value));
                        if self.eat(b'}') {
                            Json::Object(fields)
                        } else if self.eat(b',') {
                            let key = self.key(&fields)?;
                            stack.push(Frame::Object(fields, key));
                            continue 'next;
                        } else {
                            return Err(self.error("expected , or }"));
                        }
                    }
                };
            }
            return Ok(value);
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
        }
        self.pos - start
    }

    fn number(&mut self) -> Result<Json, ParseError> {
        let start = self.pos;
        self.eat(b'-');
        if self.eat(b'0') {
            if self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                return Err(self.error("leading zero in a number"));
            }
        } else if self.digits() == 0 {
            return Err(self.error("expected a digit"));
        }
        if self.eat(b'.') && self.digits() == 0 {
            return Err(self.error("expected a digit after ."));
        }
        if self.eat(b'e') || self.eat(b'E') {
            if !self.eat(b'+') {
                self.eat(b'-');
            }
            if self.digits() == 0 {
                return Err(self.error("expected an exponent"));
            }
        }
        Ok(Json::Number(self.text[start..self.pos].to_owned()))
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let digits = self
            .text
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| self.error("expected four hex digits"))?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(self.error("expected four hex digits"));
        }
        self.pos += 4;
        u32::from_str_radix(digits, 16).map_err(|_| self.error("expected four hex digits"))
    }

    fn string(&mut self) -> Result<String, ParseError> {
        self.pos += 1; // the opening quote
        let mut out = String::new();
        loop {
            // Copy the run of plain characters up to the next quote, escape or control.
            let start = self.pos;
            while let Some(&b) = self.bytes.get(self.pos) {
                if b == b'"' || b == b'\\' || b < 0x20 {
                    break;
                }
                self.pos += 1;
            }
            // `start` and `pos` sit on ASCII bytes or the ends, so this slices on
            // character boundaries.
            out.push_str(&self.text[start..self.pos]);
            match self.bytes.get(self.pos) {
                None => return Err(self.error("unterminated string")),
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let Some(&e) = self.bytes.get(self.pos) else {
                        return Err(self.error("unterminated string"));
                    };
                    self.pos += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi) {
                                if !(self.eat(b'\\') && self.eat(b'u')) {
                                    return Err(self.error("lone surrogate in a string"));
                                }
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return Err(self.error("lone surrogate in a string"));
                                }
                                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return Err(self.error("lone surrogate in a string"));
                            } else {
                                hi
                            };
                            match char::from_u32(code) {
                                Some(c) => out.push(c),
                                None => return Err(self.error("invalid escape")),
                            }
                        }
                        _ => return Err(self.error("invalid escape")),
                    }
                }
                Some(_) => return Err(self.error("control character in a string")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_escapes_like_json_stringify() {
        let text = r#"{"a":[1,-2.5e3,true,null,"x\"\\\n\u0001é😀"],"b":{}}"#;
        let v = parse(text).expect("valid");
        assert_eq!(v.encode(), r#"{"a":[1,-2.5e3,true,null,"x\"\\\n\u0001é😀"],"b":{}}"#);
        assert_eq!(parse(r#""\ud83d\ude00""#), Ok(Json::str("😀")));
    }

    #[test]
    fn refuses_malformed_input() {
        for bad in [
            "",
            "{",
            "[1,]",
            "01",
            "1.",
            "\"abc",
            "\"\\ud800\"",
            "\"\\udc00\"",
            "\"\\x\"",
            "{\"a\":1,\"a\":2}",
            "[1] 2",
            "tru",
            "\"\u{1}\"",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test]
    fn deeply_nested_messages_use_bounded_stack() {
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                for (open, close) in [("[", "]"), (r#"{"x":"#, "}"), (r#"[{"x":"#, "}]")] {
                    let levels = MAX_DEPTH / close.len();
                    let prefix = open.repeat(levels);
                    let suffix = close.repeat(levels);
                    let text = format!("{prefix}0{suffix}");
                    assert_eq!(parse(&text).expect("at limit").encode(), text);

                    let deep = format!("{prefix}[]{suffix}");
                    let error = parse(&deep).expect_err("one level too many");
                    assert_eq!(error.offset, prefix.len());
                    assert_eq!(error.message, "nested too deeply");

                    // Discard an already complete, deeply nested subtree on error.
                    let bad = format!("{text}!");
                    assert_eq!(parse(&bad).expect_err("trailing text").offset, text.len());
                }
            })
            .expect("spawn")
            .join()
            .expect("small-stack round trip");
    }

    #[test]
    fn bounds_nesting() {
        let ok = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse(&ok).is_ok());
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert_eq!(parse(&deep).map_err(|e| e.message), Err("nested too deeply".to_owned()));
        let hostile = "[".repeat(1_000_000);
        assert!(parse(&hostile).is_err());
    }
}
