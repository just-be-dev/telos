//! The canonical journal codec (version [`CODEC_VERSION`]): exact, typed and
//! deterministic. Every [`HostValue`] that can cross the host boundary has exactly one
//! encoding, and decoding refuses every other byte string, so equal values give equal
//! bytes and equal digests.
//!
//! | Form | Encoding |
//! | --- | --- |
//! | natural number `n` | decimal digits, no leading zero, then `;` |
//! | string | its UTF-8 byte length as a natural, then the bytes |
//! | `()`, `true`, `false` | `U`, `T`, `F` |
//! | `Int` | `I`, optional `-`, decimal digits (canonical: no leading zero, no `-0`), `;` |
//! | `Float` | `D`, the 16 lowercase hex digits of its IEEE 754 bits, `;` (bit-exact) |
//! | `String` | `S`, string |
//! | `Range` | `G`, then its first and its last `Int` as after `I` (sign, digits, `;`) |
//! | `List` | `L`, item count, items |
//! | tuple | `P`, item count (two or more), items |
//! | variant | `V`, family (`R` result, `O` option, `E` error, `N` + union name as a string), tag string, field count, fields |
//! | record | `C`, field count, then name string and value per field, names strictly ascending |
//!
//! [`HostValue::Opaque`] (a closure, handler or other code value) has no encoding:
//! journals never hold code or process-local handles (§10.1, §10.2).
//!
//! Encoding and decoding use explicit work stacks, so deep values do not recurse on
//! the native stack.

use std::collections::BTreeMap;

use telos::{Family, HostValue, Int};

/// The version of this codec, recorded in every journal header.
pub const CODEC_VERSION: u32 = 1;

/// Why bytes could not be decoded, or a value encoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodecError(pub String);

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Appends canonical primitives and values to a byte buffer.
#[derive(Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
}

impl Writer {
    pub(crate) fn tag(&mut self, b: u8) {
        self.bytes.push(b);
    }

    pub(crate) fn nat(&mut self, n: u64) {
        self.bytes.extend_from_slice(n.to_string().as_bytes());
        self.bytes.push(b';');
    }

    pub(crate) fn str(&mut self, s: &str) {
        self.nat(s.len() as u64);
        self.bytes.extend_from_slice(s.as_bytes());
    }

    /// Encode `value`.
    ///
    /// # Errors
    ///
    /// A value holding [`HostValue::Opaque`].
    pub(crate) fn value(&mut self, value: &HostValue) -> Result<(), CodecError> {
        enum Work<'a> {
            Value(&'a HostValue),
            Key(&'a str),
        }
        let mut stack = vec![Work::Value(value)];
        while let Some(work) = stack.pop() {
            let v = match work {
                Work::Key(k) => {
                    self.str(k);
                    continue;
                }
                Work::Value(v) => v,
            };
            match v {
                HostValue::Unit => self.tag(b'U'),
                HostValue::Bool(true) => self.tag(b'T'),
                HostValue::Bool(false) => self.tag(b'F'),
                HostValue::Int(n) => {
                    self.tag(b'I');
                    self.bytes.extend_from_slice(n.to_string().as_bytes());
                    self.bytes.push(b';');
                }
                HostValue::Range { first, last } => {
                    self.tag(b'G');
                    for n in [first, last] {
                        self.bytes.extend_from_slice(n.to_string().as_bytes());
                        self.bytes.push(b';');
                    }
                }
                HostValue::Float(x) => {
                    self.tag(b'D');
                    self.bytes.extend_from_slice(format!("{:016x}", x.to_bits()).as_bytes());
                    self.bytes.push(b';');
                }
                HostValue::String(s) => {
                    self.tag(b'S');
                    self.str(s);
                }
                HostValue::List(items) | HostValue::Tuple(items) => {
                    self.tag(if matches!(v, HostValue::List(_)) { b'L' } else { b'P' });
                    self.nat(items.len() as u64);
                    stack.extend(items.iter().rev().map(Work::Value));
                }
                HostValue::Variant { family, tag, fields } => {
                    self.tag(b'V');
                    match family {
                        Family::Result => self.tag(b'R'),
                        Family::Option => self.tag(b'O'),
                        Family::Error => self.tag(b'E'),
                        Family::Named(name) => {
                            self.tag(b'N');
                            self.str(name);
                        }
                    }
                    self.str(tag);
                    self.nat(fields.len() as u64);
                    stack.extend(fields.iter().rev().map(Work::Value));
                }
                HostValue::Record(fields) => {
                    self.tag(b'C');
                    self.nat(fields.len() as u64);
                    for (k, v) in fields.iter().rev() {
                        stack.push(Work::Value(v));
                        stack.push(Work::Key(k));
                    }
                }
                HostValue::Opaque(text) => {
                    return Err(CodecError(format!(
                        "{text} is a code value or process-local handle; journals hold data only"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// The canonical bytes of `value`.
///
/// # Errors
///
/// A value holding [`HostValue::Opaque`].
pub fn encode_value(value: &HostValue) -> Result<Vec<u8>, CodecError> {
    let mut w = Writer::default();
    w.value(value)?;
    Ok(w.bytes)
}

/// The value of canonical `bytes`, refusing trailing bytes and any non-canonical form.
///
/// # Errors
///
/// Bytes that are not exactly one canonical value.
pub fn decode_value(bytes: &[u8]) -> Result<HostValue, CodecError> {
    let mut r = Reader::new(bytes);
    let v = r.value()?;
    r.end()?;
    Ok(v)
}

/// Reads canonical primitives and values.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub(crate) const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn fail<T>(&self, what: &str) -> Result<T, CodecError> {
        Err(CodecError(format!("journal codec: {what} at byte {}", self.at)))
    }

    pub(crate) fn end(&self) -> Result<(), CodecError> {
        if self.at == self.bytes.len() { Ok(()) } else { self.fail("trailing bytes") }
    }

    pub(crate) fn tag(&mut self) -> Result<u8, CodecError> {
        match self.bytes.get(self.at) {
            Some(&b) => {
                self.at += 1;
                Ok(b)
            }
            None => self.fail("unexpected end"),
        }
    }

    /// The text up to the next `;`, which is consumed.
    fn until_semicolon(&mut self) -> Result<&'a str, CodecError> {
        let rest = &self.bytes[self.at..];
        let Some(end) = rest.iter().position(|&b| b == b';') else {
            return self.fail("unterminated number");
        };
        let text = std::str::from_utf8(&rest[..end]).or_else(|_| self.fail("non-ASCII number"))?;
        self.at += end + 1;
        Ok(text)
    }

    pub(crate) fn nat(&mut self) -> Result<u64, CodecError> {
        let text = self.until_semicolon()?;
        match text.parse::<u64>() {
            Ok(n) if n.to_string() == text => Ok(n),
            _ => self.fail("non-canonical natural number"),
        }
    }

    /// A canonical `Int`: optional `-`, digits without a leading zero, `;`.
    fn int(&mut self) -> Result<Int, CodecError> {
        let text = self.until_semicolon()?;
        match Int::parse(text) {
            Some(n) if n.to_string() == text => Ok(n),
            _ => self.fail("non-canonical Int"),
        }
    }

    pub(crate) fn len(&mut self) -> Result<usize, CodecError> {
        let n = self.nat()?;
        // A count can never exceed the bytes left: each item takes at least one.
        match usize::try_from(n) {
            Ok(n) if n <= self.bytes.len() - self.at => Ok(n),
            _ => self.fail("count larger than the input"),
        }
    }

    pub(crate) fn str(&mut self) -> Result<String, CodecError> {
        let n = self.len()?;
        let raw = &self.bytes[self.at..self.at + n];
        let s = std::str::from_utf8(raw).or_else(|_| self.fail("invalid UTF-8"))?.to_owned();
        self.at += n;
        Ok(s)
    }

    pub(crate) fn bytes32(&mut self) -> Result<[u8; 32], CodecError> {
        let text = self.str()?;
        parse_hex32(&text).ok_or_else(|| CodecError(format!("journal codec: bad digest {text}")))
    }

    /// One canonical value.
    pub(crate) fn value(&mut self) -> Result<HostValue, CodecError> {
        let mut stack: Vec<Frame> = Vec::new();
        loop {
            // A record waiting for its next field reads the field name first.
            if let Some(Frame::Record(n, map, key @ None)) = stack.last_mut()
                && map.len() < *n
            {
                let k = self.str()?;
                if map.keys().next_back().is_some_and(|last| *last >= k) {
                    return self.fail("record fields out of order");
                }
                *key = Some(k);
            }
            let mut done = match self.tag()? {
                b'U' => HostValue::Unit,
                b'T' => HostValue::Bool(true),
                b'F' => HostValue::Bool(false),
                b'I' => HostValue::Int(self.int()?),
                b'G' => HostValue::Range { first: self.int()?, last: self.int()? },
                b'D' => {
                    let text = self.until_semicolon()?;
                    let canonical = text.len() == 16
                        && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
                    match u64::from_str_radix(text, 16) {
                        Ok(bits) if canonical => HostValue::Float(f64::from_bits(bits)),
                        _ => return self.fail("non-canonical Float"),
                    }
                }
                b'S' => HostValue::String(self.str()?),
                b'L' => {
                    stack.push(Frame::List(self.len()?, Vec::new()));
                    match close(&mut stack) {
                        Some(v) => v,
                        None => continue,
                    }
                }
                b'P' => {
                    let n = self.len()?;
                    if n < 2 {
                        return self.fail("a tuple has two or more items");
                    }
                    stack.push(Frame::Tuple(n, Vec::new()));
                    continue;
                }
                b'V' => {
                    let family = match self.tag()? {
                        b'R' => Family::Result,
                        b'O' => Family::Option,
                        b'E' => Family::Error,
                        b'N' => Family::Named(self.str()?),
                        _ => return self.fail("unknown variant family"),
                    };
                    let tag = self.str()?;
                    stack.push(Frame::Variant(family, tag, self.len()?, Vec::new()));
                    match close(&mut stack) {
                        Some(v) => v,
                        None => continue,
                    }
                }
                b'C' => {
                    stack.push(Frame::Record(self.len()?, BTreeMap::new(), None));
                    match close(&mut stack) {
                        Some(v) => v,
                        None => continue,
                    }
                }
                _ => return self.fail("unknown value tag"),
            };
            // Attach the finished value to its parent, closing every parent it completes.
            loop {
                match stack.last_mut() {
                    None => return Ok(done),
                    Some(Frame::List(_, items) | Frame::Tuple(_, items)) => items.push(done),
                    Some(Frame::Variant(_, _, _, fields)) => fields.push(done),
                    Some(Frame::Record(_, map, key)) => {
                        let Some(k) = key.take() else {
                            return self.fail("record field without a name");
                        };
                        map.insert(k, done);
                    }
                }
                match close(&mut stack) {
                    Some(v) => done = v,
                    None => break,
                }
            }
        }
    }
}

/// A container being decoded: its expected size and what it holds so far.
enum Frame {
    List(usize, Vec<HostValue>),
    Tuple(usize, Vec<HostValue>),
    Variant(Family, String, usize, Vec<HostValue>),
    Record(usize, BTreeMap<String, HostValue>, Option<String>),
}

/// The finished top frame as a value, popped; `None` while it needs more items.
fn close(stack: &mut Vec<Frame>) -> Option<HostValue> {
    let full = match stack.last()? {
        Frame::List(n, items) | Frame::Tuple(n, items) => items.len() == *n,
        Frame::Variant(_, _, n, fields) => fields.len() == *n,
        Frame::Record(n, map, _) => map.len() == *n,
    };
    if !full {
        return None;
    }
    Some(match stack.pop()? {
        Frame::List(_, items) => HostValue::List(items),
        Frame::Tuple(_, items) => HostValue::Tuple(items),
        Frame::Variant(family, tag, _, fields) => HostValue::Variant { family, tag, fields },
        Frame::Record(_, map, _) => HostValue::Record(map),
    })
}

pub(crate) fn parse_hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{decode_value, encode_value};
    use std::collections::BTreeMap;
    use telos::{Family, HostValue, Int};

    fn round(v: &HostValue) -> Vec<u8> {
        let bytes = encode_value(v).unwrap();
        assert_eq!(&decode_value(&bytes).unwrap(), v, "{}", String::from_utf8_lossy(&bytes));
        bytes
    }

    #[test]
    fn nested_results_keep_both_layers_and_identity() {
        // Nested results: Ok(Err(NotFound(1))) and Ok(Err(ModelError("x"))).
        let v =
            HostValue::ok(HostValue::err(HostValue::error("NotFound", vec![HostValue::int(1)])));
        assert_eq!(round(&v), b"VR2;Ok1;VR3;Err1;VE8;NotFound1;I1;".to_vec());
        let m = HostValue::ok(HostValue::err(HostValue::error(
            "ModelError",
            vec![HostValue::string("x")],
        )));
        round(&m);
        // Same tag, different family: different bytes.
        let named = HostValue::Variant {
            family: Family::Named("Lookup".into()),
            tag: "NotFound".into(),
            fields: vec![HostValue::int(1)],
        };
        assert_ne!(
            round(&named),
            encode_value(&HostValue::error("NotFound", vec![HostValue::int(1)])).unwrap()
        );
    }

    #[test]
    fn every_form_round_trips_exactly() {
        let big = Int::parse("-123456789012345678901234567890").unwrap();
        let mut rec = BTreeMap::new();
        rec.insert("b".to_owned(), HostValue::List(vec![]));
        rec.insert("a".to_owned(), HostValue::Float(-0.0));
        let v = HostValue::Tuple(vec![
            HostValue::Unit,
            HostValue::Bool(true),
            HostValue::Bool(false),
            HostValue::Int(big),
            HostValue::Float(0.1),
            HostValue::string("multi\nline ; with: 3:abc"),
            HostValue::Record(rec),
            HostValue::none(),
            HostValue::List(vec![HostValue::some(HostValue::string("é"))]),
        ]);
        round(&v);
        // -0.0 and 0.0 differ bit-exactly.
        assert_ne!(encode_value(&HostValue::Float(-0.0)), encode_value(&HostValue::Float(0.0)));
    }

    #[test]
    fn ranges_encode_their_two_bounds() {
        let range = |a: &str, b: &str| HostValue::Range {
            first: Int::parse(a).unwrap(),
            last: Int::parse(b).unwrap(),
        };
        assert_eq!(round(&range("1", "3")), b"G1;3;".to_vec());
        assert_eq!(round(&range("-5", "-10")), b"G-5;-10;".to_vec());
        round(&range("-123456789012345678901234567890", "123456789012345678901234567890"));
        round(&HostValue::List(vec![range("0", "0"), HostValue::int(0)]));
        for bad in [&b"G1;"[..], b"G01;3;", b"G1;-0;", b"G1;3", b"G;3;"] {
            assert!(decode_value(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn deep_values_do_not_recurse() {
        let mut v = HostValue::Unit;
        for _ in 0..200_000 {
            v = HostValue::some(v);
        }
        let bytes = encode_value(&v).unwrap();
        let back = decode_value(&bytes).unwrap();
        // Compare by re-encoding (derived PartialEq and Drop recurse); leak both to
        // avoid the recursive drop.
        assert_eq!(encode_value(&back).unwrap(), bytes);
        std::mem::forget(back);
        std::mem::forget(v);
    }

    #[test]
    fn non_canonical_and_code_values_are_refused() {
        for bad in [
            &b"I01;"[..],
            b"I-0;",
            b"I+1;",
            b"D3ff;",
            b"D3FF0000000000000;",
            b"S02;ab",
            b"P1;U",
            b"C2;1;bU1;aU",
            b"C2;1;aU1;aU",
            b"UU",
            b"L5;U",
            b"VX",
            b"S2:\xff\xfe",
        ] {
            assert!(decode_value(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        assert!(encode_value(&HostValue::Opaque("<closure>".into())).is_err());
        assert!(encode_value(&HostValue::List(vec![HostValue::Opaque("<fn f>".into())])).is_err());
    }
}
