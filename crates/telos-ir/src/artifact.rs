//! Checked artifacts: a [`CheckedProgram`] as bytes, so a host can run a program the
//! compile side checked without shipping the parser or the checker
//! (`docs/artifacts.md`).
//!
//! [`encode`] writes an artifact; [`decode`] reads one back, equal to what was
//! encoded. Only a program whose completions the checker decided
//! ([`Completion::Checked`]) has an artifact: [`encode`] refuses
//! [`Completion::Inferred`] ([`EncodeError::Unchecked`]), and the format has no way
//! to say it.
//!
//! # Layout
//!
//! A 24-byte header, then the payload:
//!
//! | Bytes  | Field                                                            |
//! | ------ | ---------------------------------------------------------------- |
//! | 0..8   | [`MAGIC`], `89 54 45 4C 4F 53 0D 0A` (`\x89TELOS\r\n`)            |
//! | 8..12  | format version, `u32` little-endian ([`FORMAT_VERSION`])          |
//! | 12..16 | payload length in bytes, `u32` little-endian                      |
//! | 16..24 | FNV-1a 64 of the payload, `u64` little-endian                     |
//!
//! The payload is the elaborated tree, the completion insertions in the checker's
//! order, the full-row decisions and the fixed-width integer types (each set and map
//! sorted) and the requirement rows (sorted by function name). Integers are LEB128 varints, strings are a length and
//! UTF-8, a sum is a varint tag and its fields, an optional value a `0`/`1` tag.
//! Encoding is deterministic: the same checked program always gives the same bytes.
//!
//! # Versions
//!
//! A decoder reads exactly one version, [`FORMAT_VERSION`], and refuses every other
//! ([`ArtifactError::Version`]): an artifact is rebuilt from source with the
//! compiler of the runtime that runs it. The version changes whenever the bytes of
//! some checked program would change meaning: the tree or a decision gains, loses
//! or reorders a field or a variant, or the runtime starts reading a decision
//! differently. `crates/telos/tests/artifacts.rs` pins version 4 with a committed artifact that
//! must decode and re-encode byte for byte.
//!
//! # Trust and bounds
//!
//! An artifact is *trusted*: the runtime does not re-run the checker, so it relies
//! on the recorded completions, rows and requirement rows being the checker's. A
//! host loads only artifacts it produced or authenticated itself (the checksum
//! detects accidents, not tampering). Decoding untrusted bytes is still bounded and
//! never panics: the total size ([`Limits::max_bytes`]), the nesting depth of
//! expressions, blocks, statements, patterns and types ([`Limits::max_depth`],
//! checked before recursing) and every length (an element takes at least one byte,
//! so no count allocates more than the input supports) are limited, and every tag,
//! boolean, span, string and integer literal is validated.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use telos_core::Span;

use crate::ast::{self, IntLiteral};
use crate::checked::CheckedProgram;
use crate::elaboration::{Completion, Insertion, RowArg, Rows, Target, Wrap};
use crate::fixed::{FixedInt, Widths};

/// The first eight bytes of every artifact.
pub const MAGIC: [u8; 8] = *b"\x89TELOS\r\n";

/// The format version this crate writes and the only one it reads.
pub const FORMAT_VERSION: u32 = 4;

/// The length of the header before the payload.
pub const HEADER_LEN: usize = 24;

/// Bounds on what [`decode`] accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest artifact, header included, in bytes. Default 64 MiB.
    pub max_bytes: usize,
    /// The deepest nesting of expressions, blocks, statements, patterns and types.
    /// Default [`DEFAULT_MAX_DEPTH`].
    pub max_depth: u32,
}

/// The default [`Limits::max_depth`]: four nested tree nodes for each of the
/// parser's 256 levels (`telos_syntax::DEFAULT_MAX_DEPTH`), which counts an
/// expression and the block, statement or pattern it sits in separately, with room
/// for the checker's elaboration.
pub const DEFAULT_MAX_DEPTH: u32 = 1024;

impl Default for Limits {
    fn default() -> Self {
        Self { max_bytes: 64 << 20, max_depth: DEFAULT_MAX_DEPTH }
    }
}

/// Why [`encode`] has no artifact for a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// The program's completions were not decided by the checker
    /// ([`Completion::Inferred`]): only checked programs are compiled.
    Unchecked,
    /// The payload does not fit the format's `u32` length.
    TooLarge {
        /// The payload's length.
        len: usize,
    },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unchecked => {
                f.write_str("only a program the checker verified can be compiled to an artifact")
            }
            Self::TooLarge { len } => write!(f, "the artifact payload ({len} bytes) is too large"),
        }
    }
}

impl std::error::Error for EncodeError {}

/// Why [`decode`] refused bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactError {
    /// The bytes do not start with [`MAGIC`].
    NotAnArtifact,
    /// An artifact of another format version.
    Version {
        /// The version the artifact declares.
        found: u32,
        /// The version this build reads.
        supported: u32,
    },
    /// Larger than [`Limits::max_bytes`].
    TooLarge {
        /// The length of the input or the payload length the header declares.
        len: u64,
        /// The limit.
        limit: usize,
    },
    /// The input ends before the header or the payload does.
    Truncated,
    /// The payload's checksum differs from the header's: the artifact was damaged.
    Checksum,
    /// The payload is not a well-formed checked program.
    Malformed {
        /// The payload offset where reading failed.
        offset: usize,
        /// What was wrong.
        reason: &'static str,
    },
    /// Nested deeper than [`Limits::max_depth`].
    TooDeep {
        /// The limit.
        limit: u32,
    },
}

impl fmt::Display for ArtifactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnArtifact => f.write_str("not a Telos artifact"),
            Self::Version { found, supported } => write!(
                f,
                "artifact format version {found} is not supported (this runtime reads version \
                 {supported}); recompile it from source"
            ),
            Self::TooLarge { len, limit } => {
                write!(f, "the artifact ({len} bytes) exceeds the limit of {limit} bytes")
            }
            Self::Truncated => f.write_str("the artifact is truncated"),
            Self::Checksum => f.write_str("the artifact's checksum does not match: it is damaged"),
            Self::Malformed { offset, reason } => {
                write!(f, "malformed artifact at payload offset {offset}: {reason}")
            }
            Self::TooDeep { limit } => write!(f, "the artifact nests deeper than {limit}"),
        }
    }
}

impl std::error::Error for ArtifactError {}

/// The artifact of `program`.
///
/// # Errors
///
/// [`EncodeError::Unchecked`] for a program with [`Completion::Inferred`];
/// [`EncodeError::TooLarge`] if the payload exceeds `u32::MAX` bytes.
pub fn encode(program: &CheckedProgram) -> Result<Vec<u8>, EncodeError> {
    let Completion::Checked(insertions) = program.completion() else {
        return Err(EncodeError::Unchecked);
    };
    let mut w = Writer { bytes: Vec::new() };
    program.program().put(&mut w);
    insertions.put(&mut w);
    let rows = program.rows();
    rows.functions.put(&mut w);
    rows.evidence.put(&mut w);
    rows.tails.put(&mut w);
    program.widths().put(&mut w);
    program.all_requirements().put(&mut w);
    let payload = w.bytes;
    let len =
        u32::try_from(payload.len()).map_err(|_| EncodeError::TooLarge { len: payload.len() })?;
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&checksum(&payload).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// The format version `bytes` declare, if they start with an artifact header; for
/// hosts that report or dispatch on it before [`decode`].
#[must_use]
pub fn version(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 12 || bytes[..8] != MAGIC {
        return None;
    }
    Some(u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]))
}

/// The checked program in artifact `bytes`, within `limits`.
///
/// # Errors
///
/// An [`ArtifactError`]: not an artifact, another version, over a limit, truncated,
/// damaged (checksum) or malformed.
pub fn decode(bytes: &[u8], limits: &Limits) -> Result<CheckedProgram, ArtifactError> {
    if bytes.len() > limits.max_bytes {
        return Err(ArtifactError::TooLarge { len: bytes.len() as u64, limit: limits.max_bytes });
    }
    if bytes.len() < MAGIC.len() || bytes[..MAGIC.len()] != MAGIC {
        return Err(if MAGIC.starts_with(bytes) {
            ArtifactError::Truncated
        } else {
            ArtifactError::NotAnArtifact
        });
    }
    let found = version(bytes).ok_or(ArtifactError::Truncated)?;
    if found != FORMAT_VERSION {
        return Err(ArtifactError::Version { found, supported: FORMAT_VERSION });
    }
    let header = bytes.get(..HEADER_LEN).ok_or(ArtifactError::Truncated)?;
    let len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let sum = u64::from_le_bytes([
        header[16], header[17], header[18], header[19], header[20], header[21], header[22],
        header[23],
    ]);
    let declared = HEADER_LEN as u64 + u64::from(len);
    if declared > limits.max_bytes as u64 {
        return Err(ArtifactError::TooLarge { len: declared, limit: limits.max_bytes });
    }
    let payload = &bytes[HEADER_LEN..];
    match payload.len().cmp(&(len as usize)) {
        std::cmp::Ordering::Less => return Err(ArtifactError::Truncated),
        std::cmp::Ordering::Greater => {
            return Err(ArtifactError::Malformed {
                offset: len as usize,
                reason: "bytes after the payload",
            });
        }
        std::cmp::Ordering::Equal => {}
    }
    if checksum(payload) != sum {
        return Err(ArtifactError::Checksum);
    }
    decode_payload(payload, limits.max_depth)
}

/// The checked program in `payload`, a payload without its header (no checksum).
fn decode_payload(payload: &[u8], max_depth: u32) -> Result<CheckedProgram, ArtifactError> {
    let mut r = Reader { bytes: payload, pos: 0, depth: 0, max_depth };
    let program = ast::Program::read_from(&mut r)?;
    let insertions = Vec::<Insertion>::read_from(&mut r)?;
    let rows = Rows {
        functions: HashSet::read_from(&mut r)?,
        evidence: HashMap::read_from(&mut r)?,
        tails: HashSet::read_from(&mut r)?,
    };
    let widths = Widths::read_from(&mut r)?;
    let requirements = BTreeMap::<String, Vec<String>>::read_from(&mut r)?;
    if r.pos != payload.len() {
        return Err(r.malformed("bytes after the checked program"));
    }
    Ok(CheckedProgram::new(program, Completion::Checked(insertions))
        .with_rows(rows)
        .with_widths(widths)
        .with_requirements(requirements))
}

/// FNV-1a, 64 bits.
fn checksum(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

// --- the codec ---------------------------------------------------------------------

struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    fn uint(&mut self, mut n: u64) {
        while n >= 0x80 {
            self.bytes.push((n as u8 & 0x7f) | 0x80);
            n >>= 7;
        }
        self.bytes.push(n as u8);
    }

    fn len(&mut self, n: usize) {
        self.uint(n as u64);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: u32,
    max_depth: u32,
}

type Read<T> = Result<T, ArtifactError>;

impl Reader<'_> {
    const fn malformed(&self, reason: &'static str) -> ArtifactError {
        ArtifactError::Malformed { offset: self.pos, reason }
    }

    fn byte(&mut self) -> Read<u8> {
        let b = *self.bytes.get(self.pos).ok_or(ArtifactError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn uint(&mut self) -> Read<u64> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            let bits = u64::from(b & 0x7f);
            if shift == 63 && bits > 1 {
                return Err(self.malformed("integer out of range"));
            }
            n |= bits << shift;
            if b & 0x80 == 0 {
                if b == 0 && shift > 0 {
                    return Err(self.malformed("integer not in shortest form"));
                }
                return Ok(n);
            }
        }
        Err(self.malformed("integer out of range"))
    }

    fn u32(&mut self) -> Read<u32> {
        u32::try_from(self.uint()?).map_err(|_| self.malformed("integer out of range"))
    }

    /// A count of elements that each take at least one byte: never more than the
    /// bytes left, so no count allocates more than the input supports.
    fn len(&mut self) -> Read<usize> {
        let n = self.uint()?;
        let left = (self.bytes.len() - self.pos) as u64;
        if n > left {
            return Err(ArtifactError::Truncated);
        }
        Ok(n as usize)
    }

    fn tag(&mut self, variants: u64) -> Read<u64> {
        let tag = self.uint()?;
        if tag >= variants {
            return Err(self.malformed("unknown tag"));
        }
        Ok(tag)
    }

    /// Run `f` one level deeper, refusing to pass [`Limits::max_depth`].
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Read<T>) -> Read<T> {
        if self.depth >= self.max_depth {
            return Err(ArtifactError::TooDeep { limit: self.max_depth });
        }
        self.depth += 1;
        let value = f(self);
        self.depth -= 1;
        value
    }
}

/// A value the artifact format can write and read back.
trait Codec: Sized {
    fn put(&self, w: &mut Writer);
    fn read_from(r: &mut Reader<'_>) -> Read<Self>;
}

impl Codec for u32 {
    fn put(&self, w: &mut Writer) {
        w.uint(u64::from(*self));
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        r.u32()
    }
}

impl Codec for usize {
    fn put(&self, w: &mut Writer) {
        w.uint(*self as u64);
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        let n = r.uint()?;
        usize::try_from(n).map_err(|_| r.malformed("integer out of range"))
    }
}

impl Codec for bool {
    fn put(&self, w: &mut Writer) {
        w.bytes.push(u8::from(*self));
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        match r.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(r.malformed("not a boolean")),
        }
    }
}

impl Codec for String {
    fn put(&self, w: &mut Writer) {
        w.len(self.len());
        w.bytes.extend_from_slice(self.as_bytes());
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        let len = r.len()?;
        let bytes = &r.bytes[r.pos..r.pos + len];
        let s = std::str::from_utf8(bytes).map_err(|_| r.malformed("string is not UTF-8"))?;
        r.pos += len;
        Ok(s.to_owned())
    }
}

impl Codec for Span {
    fn put(&self, w: &mut Writer) {
        self.start.put(w);
        // The length, not the end: shorter, and never below the start.
        (self.end - self.start).put(w);
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        let start = r.u32()?;
        let len = r.u32()?;
        let end = start.checked_add(len).ok_or_else(|| r.malformed("span out of range"))?;
        Ok(Self::new(start, end))
    }
}

impl Codec for FixedInt {
    fn put(&self, w: &mut Writer) {
        let tag = Self::ALL.iter().position(|t| t == self).expect("ALL lists every type");
        w.len(tag);
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        Ok(Self::ALL[r.tag(Self::ALL.len() as u64)? as usize])
    }
}

impl Codec for IntLiteral {
    fn put(&self, w: &mut Writer) {
        self.is_negative().put(w);
        self.magnitude().to_owned().put(w);
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        let negative = bool::read_from(r)?;
        let digits = String::read_from(r)?;
        IntLiteral::from_digits(negative, &digits)
            .filter(|i| i.magnitude() == digits && i.is_negative() == negative)
            .ok_or_else(|| r.malformed("integer literal not in normal form"))
    }
}

impl<T: Codec> Codec for Box<T> {
    fn put(&self, w: &mut Writer) {
        (**self).put(w);
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        T::read_from(r).map(Box::new)
    }
}

impl<T: Codec> Codec for Option<T> {
    fn put(&self, w: &mut Writer) {
        match self {
            None => w.bytes.push(0),
            Some(x) => {
                w.bytes.push(1);
                x.put(w);
            }
        }
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        match r.byte()? {
            0 => Ok(None),
            1 => T::read_from(r).map(Some),
            _ => Err(r.malformed("unknown tag")),
        }
    }
}

impl<T: Codec> Codec for Vec<T> {
    fn put(&self, w: &mut Writer) {
        w.len(self.len());
        for x in self {
            x.put(w);
        }
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        let n = r.len()?;
        // No `with_capacity(n)`: an element may be far larger than its first byte.
        let mut v = Vec::new();
        for _ in 0..n {
            v.push(T::read_from(r)?);
        }
        Ok(v)
    }
}

impl<T: Codec> Codec for Box<[T]> {
    fn put(&self, w: &mut Writer) {
        w.len(self.len());
        for x in self.iter() {
            x.put(w);
        }
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        Vec::read_from(r).map(Vec::into_boxed_slice)
    }
}

impl<A: Codec, B: Codec> Codec for (A, B) {
    fn put(&self, w: &mut Writer) {
        self.0.put(w);
        self.1.put(w);
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        Ok((A::read_from(r)?, B::read_from(r)?))
    }
}

/// Sorted elements, strictly ascending: one encoding per set.
fn put_sorted<'a, T: Codec + Ord + 'a>(w: &mut Writer, items: impl Iterator<Item = &'a T>) {
    let mut items: Vec<&T> = items.collect();
    items.sort();
    w.len(items.len());
    for x in items {
        x.put(w);
    }
}

fn get_sorted<T: Codec + Ord>(r: &mut Reader<'_>) -> Read<Vec<T>> {
    let items = Vec::<T>::read_from(r)?;
    if items.windows(2).any(|w| w[0] >= w[1]) {
        return Err(r.malformed("set or map not strictly ascending"));
    }
    Ok(items)
}

impl<T: Codec + Ord + std::hash::Hash> Codec for HashSet<T> {
    fn put(&self, w: &mut Writer) {
        put_sorted(w, self.iter());
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        get_sorted(r).map(|v| v.into_iter().collect())
    }
}

impl<T: Codec + Ord> Codec for BTreeSet<T> {
    fn put(&self, w: &mut Writer) {
        put_sorted(w, self.iter());
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        get_sorted(r).map(|v| v.into_iter().collect())
    }
}

/// A map as its entries sorted by key, keys strictly ascending.
fn put_map<'a, K: Codec + Ord + 'a, V: Codec + 'a>(
    w: &mut Writer,
    entries: impl Iterator<Item = (&'a K, &'a V)>,
) {
    let mut entries: Vec<(&K, &V)> = entries.collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    w.len(entries.len());
    for (k, v) in entries {
        k.put(w);
        v.put(w);
    }
}

fn get_map<K: Codec + Ord, V: Codec>(r: &mut Reader<'_>) -> Read<Vec<(K, V)>> {
    let entries = Vec::<(K, V)>::read_from(r)?;
    if entries.windows(2).any(|w| w[0].0 >= w[1].0) {
        return Err(r.malformed("set or map not strictly ascending"));
    }
    Ok(entries)
}

impl<K: Codec + Ord + std::hash::Hash, V: Codec> Codec for HashMap<K, V> {
    fn put(&self, w: &mut Writer) {
        put_map(w, self.iter());
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        get_map(r).map(|v| v.into_iter().collect())
    }
}

impl<K: Codec + Ord, V: Codec> Codec for BTreeMap<K, V> {
    fn put(&self, w: &mut Writer) {
        put_map(w, self.iter());
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        get_map(r).map(|v| v.into_iter().collect())
    }
}

/// A struct: its fields in order. The `put` destructures every field, so a field
/// added to the tree fails to compile here until the format (and
/// [`FORMAT_VERSION`]) follows. `nested` counts the struct toward
/// [`Limits::max_depth`].
macro_rules! record {
    ($($ty:ident { $($field:ident),* $(,)? })*) => {$(
        impl Codec for ast::$ty {
            fn put(&self, w: &mut Writer) {
                let Self { $($field),* } = self;
                $($field.put(w);)*
            }
            fn read_from(r: &mut Reader<'_>) -> Read<Self> {
                Ok(Self { $($field: Codec::read_from(r)?),* })
            }
        }
    )*};
    (nested $($ty:ident { $($field:ident),* $(,)? })*) => {$(
        impl Codec for ast::$ty {
            fn put(&self, w: &mut Writer) {
                let Self { $($field),* } = self;
                $($field.put(w);)*
            }
            fn read_from(r: &mut Reader<'_>) -> Read<Self> {
                r.nested(|r| Ok(Self { $($field: Codec::read_from(r)?),* }))
            }
        }
    )*};
}

/// An enum: a tag, the variant's index in the list, then its fields. A variant is
/// `Name`, `Name(a, b)` (positional fields, named here only to bind them) or
/// `Name { a, b }`. Every variant must be listed: the `put` match is exhaustive.
macro_rules! sum {
    (@get $r:ident $pos:ident) => { Codec::read_from($r)? };
    ($ty:path { $($variant:ident $(( $($pos:ident),* ))? $({ $($field:ident),* })?),* $(,)? }) => {
        impl Codec for $ty {
            #[allow(unused_assignments, unused_variables)]
            fn put(&self, w: &mut Writer) {
                let mut tag = 0u64;
                $(
                    if let Self::$variant $(( $($pos),* ))? $({ $($field),* })? = self {
                        w.uint(tag);
                        $($( $pos.put(w); )*)?
                        $($( $field.put(w); )*)?
                        return;
                    }
                    tag += 1;
                )*
                // Exhaustive: a variant missing above is a compile error here.
                match self { $(Self::$variant { .. } => {}),* }
            }
            #[allow(unused_assignments)]
            fn read_from(r: &mut Reader<'_>) -> Read<Self> {
                let variants = [$(stringify!($variant)),*].len() as u64;
                let found = r.tag(variants)?;
                let mut tag = 0u64;
                $(
                    if found == tag {
                        return Ok(Self::$variant $(( $( sum!(@get r $pos) ),* ))? $({ $($field: Codec::read_from(r)?),* })?);
                    }
                    tag += 1;
                )*
                unreachable!("the tag is below the number of variants")
            }
        }
    };
}

record! {
    Ident { name, span }
    FieldType { name, ty }
    FieldPattern { name, pattern }
    Param { name, ty, span }
    Requires { effects, args, bindings, spreads, span }
    Lambda { params, ret, requires, body }
    MatchArm { pattern, guard, body, span }
    Loop { kind, body }
    Traversal { anchor, start, next }
    With { body, implementation, alias, with_span, only }
    Match { selected_row, impossible_operations, scrutinee, arms }
    OpParam { name, ty, span }
    OpCase { name, params, answer, span }
    EffectDecl { name, type_params, keys, cases, includes, span }
    Include { name, args, span }
    ErrorDecl { name, fields, span }
    ErrorSetDecl { name, members, grouped, span }
    ErrorSetMember { name, spread }
    Clause { op, patterns, resume, body, span }
    ImplDecl {
        row, kind, name, params, type_params, effect, effect_args, requires, spreads, init,
        clauses, completion, span,
    }
    Completion { pattern, body, span }
    FnDecl { name, type_params, params, ret, requires, body, span }
    StateCase { name, fields, span }
    MachineClause { state, op, patterns, body, span, group }
    MachineDecl { name, params, effect, inline_effect, requires, state, init, initial, clauses, span }
    TypeDecl { name, params, body, span }
    Program { decls }
    RowPattern { payload_requirements, hidden, member, alias }
}

record! {
    nested
    Type { kind, span }
    Pattern { kind, span }
    Block { stmts, span }
    If { cond, then, otherwise, span }
    Expr { kind, span }
    Stmt { kind, span }
}

sum!(ast::TypeKind {
    Name { name, args },
    Tuple(items),
    Hole,
    Union(items),
    Record { fields, rest },
    Fn { params, ret, requires },
    Spread(name),
    Full { payload, rows },
});

sum!(ast::Literal { Int(i), Str(s), Bool(b) });

sum!(ast::PatternKind {
    Wild,
    Bind(name),
    Lit(lit),
    Range { start, end },
    Tuple(items),
    Ctor { name, args },
    Request { effect, op, args },
    Alias { pattern, name, as_span },
    Or(items),
    Record { fields, rest },
});

sum!(ast::Else { Block(b), If(i) });

sum!(ast::BinaryOp { Or, And, Eq, NotEq, Lt, LtEq, Gt, GtEq, Add, Sub, Mul, Div, Rem, Range });

sum!(ast::Arg { Expr(e), Hole(s) });

sum!(ast::ExprKind {
    Int(i),
    Float(f),
    Str(s),
    Interp(parts),
    List(items),
    Bool(b),
    Unit,
    Tuple(items),
    Var(name),
    Block(b),
    Lambda(l),
    If(i),
    Negate(e),
    Binary { op, op_span, left, right },
    Member { object, name },
    Capture(b),
    CausedBy { error, cause, keyword },
    Propagate { operand, bang },
    Forward { operand, star },
    Call { callee, args, open },
    Index { object, index, open },
    With(with),
    Provision(items),
    Impl(i),
    Match(m),
    Record(entries),
    Absent { operand, question },
    OptionalMember { object, name, question },
    Coalesce { value, fallback, op_span },
    Loop(l),
    Break(e),
    Continue,
    Return(e),
    TypePath(ty, name),
    Request(e, ty),
    Evidence(name),
    Incoming { effect, slot },
});

sum!(ast::RecordEntry { Field { name, value }, Spread(e) });
sum!(ast::InterpPart { Text(s), Expr(e) });
sum!(ast::LoopKind { Loop, While(cond), For { binder, items, traversal } });

sum!(ast::StmtKind {
    Let { name, mutable, ty, init },
    Assign { name, value },
    Expr(e),
    LetPattern { pattern, init },
    SetField { root, path, value },
});

sum!(ast::Selector { Field(name), Index { index, open } });
sum!(ast::ImplKind { Named, Canonical, Expression });
sum!(ast::MachineState { Cases(cases), Type(ty) });
sum!(ast::TypeBody { Alias(ty), Union(alternatives) });
sum!(ast::Alternative { Ctor { name, fields, span }, Spread(ty) });

sum!(ast::Decl {
    Effect(d),
    Error(d),
    ErrorSet(d),
    Impl(d),
    Fn(d),
    Machine(d),
    Type(d),
});

sum!(ast::RowMember { Field, Constructor, Operation(op) });

sum!(Wrap { Ok, Some, OkSome, Discard });
sum!(Target { Value, Reply, Absence });
sum!(RowArg { Known(w), Inherited });

impl Codec for Insertion {
    fn put(&self, w: &mut Writer) {
        let Self { span, wrap, target } = self;
        span.put(w);
        wrap.put(w);
        target.put(w);
    }
    fn read_from(r: &mut Reader<'_>) -> Read<Self> {
        Ok(Self {
            span: Codec::read_from(r)?,
            wrap: Codec::read_from(r)?,
            target: Codec::read_from(r)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> CheckedProgram {
        let span = Span::new(0, 3);
        let ident = |name: &str| ast::Ident { name: name.to_owned(), span };
        let body = ast::Block {
            stmts: vec![ast::Stmt {
                kind: ast::StmtKind::Expr(ast::Expr {
                    kind: ast::ExprKind::Int(IntLiteral::from_digits(true, "42").expect("digits")),
                    span,
                }),
                span,
            }],
            span,
        };
        let program = ast::Program {
            decls: vec![ast::Decl::Fn(ast::FnDecl {
                name: ident("main"),
                type_params: Vec::new(),
                params: Vec::new(),
                ret: None,
                requires: None,
                body,
                span,
            })],
        };
        let tail = Insertion { span, wrap: Wrap::Ok, target: Target::Value };
        let mut rows = Rows::default();
        rows.functions.insert("main".to_owned());
        rows.evidence.insert(span, RowArg::Known(Some(Wrap::OkSome)));
        rows.evidence.insert(Span::new(5, 9), RowArg::Inherited);
        rows.tails.insert(span);
        CheckedProgram::new(program, Completion::Checked(vec![tail]))
            .with_rows(rows)
            .with_widths(Widths::from([(span, FixedInt::UInt8)]))
            .with_requirements(BTreeMap::from([("main".to_owned(), vec!["Log".to_owned()])]))
    }

    #[test]
    fn round_trips_exactly() {
        let checked = sample();
        let bytes = encode(&checked).expect("encodes");
        assert_eq!(bytes[..8], MAGIC);
        assert_eq!(version(&bytes), Some(FORMAT_VERSION));
        assert_eq!(decode(&bytes, &Limits::default()), Ok(checked.clone()));
        assert_eq!(encode(&checked), Ok(bytes), "deterministic");
    }

    #[test]
    fn unchecked_programs_have_no_artifact() {
        let inferred =
            CheckedProgram::new(ast::Program { decls: Vec::new() }, Completion::Inferred);
        assert_eq!(encode(&inferred), Err(EncodeError::Unchecked));
    }

    #[test]
    fn varints_are_canonical() {
        for n in [0, 1, 127, 128, 300, u64::from(u32::MAX), u64::MAX] {
            let mut w = Writer { bytes: Vec::new() };
            w.uint(n);
            let mut r = Reader { bytes: &w.bytes, pos: 0, depth: 0, max_depth: 1 };
            assert_eq!(r.uint(), Ok(n));
        }
        let mut r = Reader { bytes: &[0x80, 0x00], pos: 0, depth: 0, max_depth: 1 };
        assert!(matches!(r.uint(), Err(ArtifactError::Malformed { .. })));
        let over = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02];
        let mut r = Reader { bytes: &over, pos: 0, depth: 0, max_depth: 1 };
        assert!(matches!(r.uint(), Err(ArtifactError::Malformed { .. })));
    }

    #[test]
    fn every_truncation_is_refused_without_panicking() {
        let bytes = encode(&sample()).expect("encodes");
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end], &Limits::default()).is_err(), "prefix of {end} bytes");
        }
    }

    #[test]
    fn payload_damage_is_refused_without_panicking() {
        let bytes = encode(&sample()).expect("encodes");
        let payload = &bytes[HEADER_LEN..];
        for i in 0..payload.len() {
            for flip in [0x01, 0x80, 0xff] {
                let mut damaged = bytes.clone();
                damaged[HEADER_LEN + i] ^= flip;
                assert_eq!(decode(&damaged, &Limits::default()), Err(ArtifactError::Checksum));
                // Past the checksum, the decoder still validates every byte.
                let mut p = payload.to_vec();
                p[i] ^= flip;
                let _ = decode_payload(&p, DEFAULT_MAX_DEPTH);
            }
        }
    }
}
