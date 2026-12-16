//! The case format `telos-conformance/1`, as serde types.
//!
//! The single definition of the format is `conformance/runner/fixture.ts` (the JSON
//! Schema `conformance/case.schema.json` is generated from it); these types mirror it
//! and are at least as strict:
//!
//! - unknown keys are rejected everywhere (`deny_unknown_fields`);
//! - optional keys may be absent but never `null`, and required nullable keys
//!   (`loc`) must be present;
//! - integers are decimal text matching `-?(0|[1-9][0-9]*)`, never JSON numbers;
//! - objects that carry one of several shapes (`Outcome`, `Exchange`) must hold
//!   exactly one shape.
//!
//! [`Case::validate`] adds the rules the schema cannot express (a `call` run has no
//! script, a reuse step follows a token, a case that does not load has no runs, ...).
//! [`Case::from_json`] decodes and validates in one step.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize};

/// The format tag every case carries.
pub const FORMAT: &str = "telos-conformance/1";

/// Deserialize a present key: `null` is an error instead of `None`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// Deserialize a required key whose value may be `null` (no implicit default).
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

// --- scalars -------------------------------------------------------------------------

/// The `format` field: always [`FORMAT`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatTag;

impl Serialize for FormatTag {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(FORMAT)
    }
}

impl<'de> Deserialize<'de> for FormatTag {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let tag = String::deserialize(d)?;
        if tag == FORMAT {
            Ok(Self)
        } else {
            Err(de::Error::custom(format_args!("unsupported format {tag:?}, expected {FORMAT:?}")))
        }
    }
}

/// The JSON literal `true` (`"cancelled": true`, `"cancel": true`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct True;

impl Serialize for True {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bool(true)
    }
}

impl<'de> Deserialize<'de> for True {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if bool::deserialize(d)? { Ok(Self) } else { Err(de::Error::custom("expected `true`")) }
    }
}

/// An exact integer as canonical decimal text (`0`, `-12`, never `012` or `1.0`).
///
/// Any size: implementations with big integers compare text, never floats.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct IntText(String);

impl IntText {
    /// Validate decimal text in the fixture's form.
    ///
    /// # Errors
    ///
    /// Unless `text` matches `-?(0|[1-9][0-9]*)`.
    pub fn new(text: impl Into<String>) -> Result<Self, InvalidInt> {
        let text = text.into();
        let digits = text.strip_prefix('-').unwrap_or(&text);
        let canonical = match digits.as_bytes() {
            [] => false,
            [b'0'] => true,
            [first, rest @ ..] => {
                (b'1'..=b'9').contains(first) && rest.iter().all(u8::is_ascii_digit)
            }
        };
        if canonical { Ok(Self(text)) } else { Err(InvalidInt(text)) }
    }

    /// The decimal text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<i64> for IntText {
    fn from(n: i64) -> Self {
        Self(n.to_string())
    }
}

impl From<i128> for IntText {
    fn from(n: i128) -> Self {
        Self(n.to_string())
    }
}

impl fmt::Display for IntText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for IntText {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::new(String::deserialize(d)?).map_err(de::Error::custom)
    }
}

/// A finite IEEE 754 binary64 value, written in fixtures as decimal text (`"1.5"`,
/// `"-0.0"`, `"3"`, `"1e-7"`, `"2.5E+300"`). Provisional: P9.
///
/// The text must match `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?` and denotes
/// the nearest binary64 value (ties to even), which must be finite. Equality is by
/// value, not text: `"0.5"` equals `"5e-1"`, and `-0.0` differs from `0.0` (bit
/// equality, which for finite values is IEEE equality except for the sign of zero).
/// It serializes in Rust's shortest round-trip form (`3.0`, `0.30000000000000004`,
/// `1e-7`), so the runner's comparison of serialized values compares values.
#[derive(Clone, Copy, Debug)]
pub struct FloatText(f64);

impl FloatText {
    /// Validate decimal text in the fixture's form.
    ///
    /// # Errors
    ///
    /// Unless `text` has the fixture's form and denotes a finite value.
    pub fn new(text: &str) -> Result<Self, InvalidFloat> {
        let invalid = || InvalidFloat(text.to_owned());
        if !float_syntax(text) {
            return Err(invalid());
        }
        let x: f64 = text.parse().map_err(|_| invalid())?;
        Self::finite(x).ok_or_else(invalid)
    }

    /// `x`, when it is finite.
    #[must_use]
    pub fn finite(x: f64) -> Option<Self> {
        x.is_finite().then_some(Self(x))
    }

    /// The value.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`, without a regex engine.
fn float_syntax(text: &str) -> bool {
    fn digits(s: &[u8]) -> usize {
        s.iter().take_while(|b| b.is_ascii_digit()).count()
    }
    let mut s = text.as_bytes();
    if let [b'-', rest @ ..] = s {
        s = rest;
    }
    let int = digits(s);
    if int == 0 || (int > 1 && s[0] == b'0') {
        return false;
    }
    s = &s[int..];
    if let [b'.', rest @ ..] = s {
        let n = digits(rest);
        if n == 0 {
            return false;
        }
        s = &rest[n..];
    }
    if let [b'e' | b'E', rest @ ..] = s {
        let rest = match rest {
            [b'+' | b'-', r @ ..] => r,
            r => r,
        };
        let n = digits(rest);
        if n == 0 {
            return false;
        }
        s = &rest[n..];
    }
    s.is_empty()
}

impl PartialEq for FloatText {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for FloatText {}

impl fmt::Display for FloatText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl Serialize for FloatText {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for FloatText {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::new(&String::deserialize(d)?).map_err(de::Error::custom)
    }
}

/// Text that is not a finite float in the fixture's form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidFloat(pub String);

impl fmt::Display for InvalidFloat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} is not a finite decimal float (-?(0|[1-9][0-9]*)(\\.[0-9]+)?([eE][+-]?[0-9]+)?)",
            self.0
        )
    }
}

impl std::error::Error for InvalidFloat {}

/// Text that is not a canonical decimal integer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidInt(pub String);

impl fmt::Display for InvalidInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not a decimal integer (-?(0|[1-9][0-9]*))", self.0)
    }
}

impl std::error::Error for InvalidInt {}

// --- values --------------------------------------------------------------------------

/// A Telos value, externally tagged (`{ "int": "1" }`), except `"unit"`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Value {
    /// `Int`, exact.
    Int(IntText),
    /// `Float`, a finite binary64 value compared by value (provisional: P9).
    Float(FloatText),
    /// `Bool`.
    Bool(bool),
    /// `String`.
    String(String),
    /// `()`.
    Unit,
    /// A tuple.
    Tuple(Vec<Value>),
    /// A `List<T>`, items in order (provisional: P6).
    List(Vec<Value>),
    /// A `Range` (spec §2.3.7): `{ "range": { "first": "-5", "last": "3" } }`, both
    /// bounds included and exact; empty when `first > last`.
    Range {
        /// The first integer.
        first: IntText,
        /// The last integer.
        last: IntText,
    },
    /// `Ok(v)`.
    Ok(Box<Value>),
    /// `Err(v)`.
    Err(Box<Value>),
    /// An error value.
    Error {
        /// The error's name, e.g. `NotFound`.
        name: String,
        /// Its fields, in order.
        fields: Vec<Value>,
    },
    /// A constructor of a sum type or a machine state.
    Variant {
        /// The type or machine.
        family: String,
        /// The constructor.
        tag: String,
        /// Its fields, in order.
        fields: Vec<Value>,
    },
    /// Functions, handlers and operations: compared by their kind text only.
    Opaque(String),
}

impl Value {
    /// `{ "int": n }`.
    #[must_use]
    pub fn int(n: i64) -> Self {
        Self::Int(n.into())
    }

    /// `{ "string": s }`.
    #[must_use]
    pub fn string(s: impl Into<String>) -> Self {
        Self::String(s.into())
    }
}

// --- locations and failures ----------------------------------------------------------

/// A 1-based line and column. **The column counts Unicode scalar values** (Rust
/// `char`s), not UTF-16 code units and not bytes. See [`crate::loc`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "RawLoc")]
pub struct Loc {
    /// 1-based line; only `\n` ends a line.
    pub line: u32,
    /// 1-based column in Unicode scalar values.
    pub col: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLoc {
    line: u32,
    col: u32,
}

impl TryFrom<RawLoc> for Loc {
    type Error = String;
    fn try_from(raw: RawLoc) -> Result<Self, String> {
        if raw.line == 0 || raw.col == 0 {
            return Err(format!("loc {}:{} is not 1-based", raw.line, raw.col));
        }
        Ok(Self { line: raw.line, col: raw.col })
    }
}

/// Where a failure comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// Parsing or building declarations.
    Syntax,
    /// A Telos runtime failure.
    Runtime,
    /// The embedding API (missing capability, wrong answer, reused token); no location.
    Host,
}

/// A Telos failure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    /// Normative.
    pub kind: FailureKind,
    /// Normative; `null` when the failure has no location.
    #[serde(deserialize_with = "nullable")]
    pub loc: Option<Loc>,
    /// Informative: the reference wording, without the location suffix.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// An effect operation an execution is suspended on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Effect name.
    pub effect: String,
    /// Operation name.
    pub op: String,
    /// Arguments.
    pub args: Vec<Value>,
}

// --- outcomes ------------------------------------------------------------------------

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawOutcome", into = "RawOutcome")]
pub enum Outcome {
    /// Completed with a value.
    Value {
        /// Normative.
        value: Value,
        /// Informative: the reference rendering (`formatValue`).
        display: Option<String>,
    },
    /// A Telos failure (a host failure in a script step also ends the run here).
    Failure(Failure),
    /// The host cancelled the execution.
    Cancelled,
    /// The script ended while the execution still waits on this request.
    Pending(Request),
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOutcome {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    display: Option<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    failure: Option<Failure>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    cancelled: Option<True>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pending: Option<Request>,
}

impl TryFrom<RawOutcome> for Outcome {
    type Error = &'static str;
    fn try_from(raw: RawOutcome) -> Result<Self, Self::Error> {
        match raw {
            RawOutcome {
                value: Some(value),
                display,
                failure: None,
                cancelled: None,
                pending: None,
            } => Ok(Self::Value { value, display }),
            RawOutcome {
                value: None,
                display: None,
                failure: Some(f),
                cancelled: None,
                pending: None,
            } => Ok(Self::Failure(f)),
            RawOutcome {
                value: None,
                display: None,
                failure: None,
                cancelled: Some(True),
                pending: None,
            } => Ok(Self::Cancelled),
            RawOutcome {
                value: None,
                display: None,
                failure: None,
                cancelled: None,
                pending: Some(r),
            } => Ok(Self::Pending(r)),
            _ => Err(
                "an outcome is exactly one of {value, display?}, {failure}, {cancelled}, {pending}",
            ),
        }
    }
}

impl From<Outcome> for RawOutcome {
    fn from(o: Outcome) -> Self {
        match o {
            Outcome::Value { value, display } => {
                Self { value: Some(value), display, ..Self::default() }
            }
            Outcome::Failure(f) => Self { failure: Some(f), ..Self::default() },
            Outcome::Cancelled => Self { cancelled: Some(True), ..Self::default() },
            Outcome::Pending(r) => Self { pending: Some(r), ..Self::default() },
        }
    }
}

/// Whether the source loads (parses and builds its declarations).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum LoadOutcome {
    /// `"ok"`.
    Ok,
    /// `{ "failure": Failure }`.
    Failure(Failure),
}

// --- host scripts --------------------------------------------------------------------

/// Which token operation a reuse step repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReuseKind {
    /// `token.resume(answer)`.
    Resume,
    /// `token.cancel()`.
    Cancel,
}

/// One step of the host's side of an execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawExchange", into = "RawExchange")]
pub enum Exchange {
    /// The execution must be suspended on `request`; answer it.
    Resume {
        /// The expected request.
        request: Request,
        /// The host's answer.
        resume: Value,
    },
    /// The execution must be suspended on `request`; cancel it.
    Cancel {
        /// The expected request.
        request: Request,
    },
    /// Use the token consumed by the previous step again; it must fail with `expect`.
    Reuse {
        /// The operation repeated.
        reuse: ReuseKind,
        /// The answer passed to a repeated resume (`unit` when absent).
        answer: Option<Value>,
        /// The expected (host) failure.
        expect: Failure,
    },
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExchange {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    request: Option<Request>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    resume: Option<Value>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    cancel: Option<True>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    reuse: Option<ReuseKind>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    answer: Option<Value>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    expect: Option<Failure>,
}

impl TryFrom<RawExchange> for Exchange {
    type Error = &'static str;
    fn try_from(raw: RawExchange) -> Result<Self, Self::Error> {
        match raw {
            RawExchange {
                request: Some(request),
                resume: Some(resume),
                cancel: None,
                reuse: None,
                answer: None,
                expect: None,
            } => Ok(Self::Resume { request, resume }),
            RawExchange {
                request: Some(request),
                resume: None,
                cancel: Some(True),
                reuse: None,
                answer: None,
                expect: None,
            } => Ok(Self::Cancel { request }),
            RawExchange {
                request: None,
                resume: None,
                cancel: None,
                reuse: Some(reuse),
                answer,
                expect: Some(expect),
            } => Ok(Self::Reuse { reuse, answer, expect }),
            _ => {
                Err("a script step is exactly one of {request, resume}, {request, cancel: true}, \
                      {reuse, answer?, expect}")
            }
        }
    }
}

impl From<Exchange> for RawExchange {
    fn from(e: Exchange) -> Self {
        match e {
            Exchange::Resume { request, resume } => {
                Self { request: Some(request), resume: Some(resume), ..Self::default() }
            }
            Exchange::Cancel { request } => {
                Self { request: Some(request), cancel: Some(True), ..Self::default() }
            }
            Exchange::Reuse { reuse, answer, expect } => {
                Self { reuse: Some(reuse), answer, expect: Some(expect), ..Self::default() }
            }
        }
    }
}

// --- cases ---------------------------------------------------------------------------

/// `normative`: the spec requires the outcome. `legacy`: what the prototype does; a
/// conforming implementation may differ as the `quirk` says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Required by the spec.
    Normative,
    /// Documents the prototype.
    Legacy,
}

impl Tier {
    /// `normative` or `legacy`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normative => "normative",
            Self::Legacy => "legacy",
        }
    }
}

/// How a run executes its entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// An eager synchronous call, without host capabilities.
    Call,
    /// An execution the host drives with `script`.
    Start,
}

/// One execution against the case's loaded program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// What the run shows.
    pub name: String,
    /// `call` or `start`.
    pub mode: Mode,
    /// The entry function.
    pub entry: String,
    /// Its arguments.
    pub args: Vec<Value>,
    /// `start` only: effects the host grants.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    /// `start` only: the host's side of the conversation, in order.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub script: Option<Vec<Exchange>>,
    /// The outcome after the script.
    pub expect: Outcome,
    /// Overrides the case's tier.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub tier: Option<Tier>,
    /// Overrides the case's spec references.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub spec: Option<Vec<String>>,
    /// Overrides the case's quirk.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub quirk: Option<String>,
    /// Overrides the case's note.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// An entry's contract (`Program#signature`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    /// Parameter names.
    pub params: Vec<String>,
    /// Required effects.
    pub requirements: Vec<String>,
}

/// Checker diagnostic severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Rejects the program.
    Error,
    /// Accepted but suspicious.
    Warning,
    /// Could not be established.
    Incomplete,
}

impl From<telos_core::Severity> for Severity {
    fn from(s: telos_core::Severity) -> Self {
        match s {
            telos_core::Severity::Error => Self::Error,
            telos_core::Severity::Warning => Self::Warning,
            telos_core::Severity::Incomplete => Self::Incomplete,
        }
    }
}

/// A checker diagnostic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    /// Normative: the stable kebab-case code.
    pub code: String,
    /// Normative.
    pub severity: Severity,
    /// Normative.
    #[serde(deserialize_with = "nullable")]
    pub loc: Option<Loc>,
    /// Informative.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The checker's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// No errors and nothing incomplete.
    Verified,
    /// Some part could not be established.
    Incomplete,
    /// At least one error.
    Rejected,
}

/// A static checker report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckExpect {
    /// Normative.
    pub status: CheckStatus,
    /// Normative `code`, `severity` and `loc`, in order.
    pub diagnostics: Vec<Diagnostic>,
    /// Informative: the reference rendering of top-level types, by name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub types: Option<BTreeMap<String, String>>,
}

/// The logical path of a case's own source in its module graph (`Case::modules`).
pub const ENTRY_MODULE: &str = "main";

/// One case: a Telos source and what loading, checking and running it does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    /// Always [`FORMAT`].
    pub format: FormatTag,
    /// What the case shows.
    pub title: String,
    /// The Telos file, relative to the JSON file. With `modules` it is the entry module
    /// `main` of a module graph (§11.5).
    pub source: String,
    /// The other modules of the graph: logical path (as an `import` writes it) to the
    /// Telos file, relative to the JSON file. The runner is the host: it resolves
    /// exactly these paths and nothing else.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub modules: Option<BTreeMap<String, String>>,
    /// The tier of the case's own expectations and the default of its runs.
    pub tier: Tier,
    /// Spec sections or acceptance rows backing it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub spec: Option<Vec<String>>,
    /// For legacy: how a conforming implementation should differ.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub quirk: Option<String>,
    /// Anything else.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Loading the source.
    pub load: LoadOutcome,
    /// Static checker report.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckExpect>,
    /// Entry contracts by entry name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub signatures: Option<BTreeMap<String, Signature>>,
    /// Executions against the one loaded program, in order.
    pub runs: Vec<Run>,
}

/// A case that decodes but breaks a rule of the format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid {
    /// JSON path of the offending part, e.g. `$.runs[2].script[0]`.
    pub path: String,
    /// The rule broken.
    pub rule: &'static str,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.rule)
    }
}

/// Why a case file cannot be used.
#[derive(Debug)]
pub enum CaseError {
    /// Not valid JSON or not the shape of a case.
    Json(serde_json::Error),
    /// Well formed, but breaks the format's rules.
    Invalid(Vec<Invalid>),
}

impl fmt::Display for CaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "{e}"),
            Self::Invalid(problems) => {
                let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
                f.write_str(&lines.join("; "))
            }
        }
    }
}

impl std::error::Error for CaseError {}

impl Case {
    /// Decode and [validate](Self::validate) a case file's text.
    ///
    /// # Errors
    ///
    /// When the text is not a well-formed, valid case.
    pub fn from_json(text: &str) -> Result<Self, CaseError> {
        let case: Self = serde_json::from_str(text).map_err(CaseError::Json)?;
        let problems = case.validate();
        if problems.is_empty() { Ok(case) } else { Err(CaseError::Invalid(problems)) }
    }

    /// The tier of run `run` (its own, or the case's).
    #[must_use]
    pub fn run_tier(&self, run: &Run) -> Tier {
        run.tier.unwrap_or(self.tier)
    }

    /// Rules beyond the JSON shape. Empty when the case is valid.
    #[must_use]
    pub fn validate(&self) -> Vec<Invalid> {
        let mut out = Vec::new();
        let mut bad = |path: String, rule: &'static str| out.push(Invalid { path, rule });
        if self.source.is_empty() {
            bad("$.source".into(), "the source path is empty");
        }
        for (path, file) in self.modules.iter().flatten() {
            let at = format!("$.modules.{path}");
            let identifier = |s: &str| {
                s.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
                    && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            };
            if !path.split('/').all(identifier) {
                bad(at.clone(), "a module path is lower-case identifiers separated by /");
            }
            if path == ENTRY_MODULE {
                bad(at.clone(), "the entry is the module main");
            }
            if file.is_empty() {
                bad(at, "the module's file path is empty");
            }
        }
        if matches!(self.load, LoadOutcome::Failure(_)) {
            if !self.runs.is_empty() {
                bad("$.runs".into(), "a source that does not load has no runs");
            }
            if self.signatures.is_some() {
                bad("$.signatures".into(), "a source that does not load has no signatures");
            }
        }
        for (i, run) in self.runs.iter().enumerate() {
            let at = format!("$.runs[{i}]");
            if run.mode == Mode::Call {
                if run.script.is_some() {
                    bad(format!("{at}.script"), "a call has no script");
                }
                if run.capabilities.is_some() {
                    bad(format!("{at}.capabilities"), "a call has no capabilities");
                }
                if matches!(run.expect, Outcome::Cancelled | Outcome::Pending(_)) {
                    bad(format!("{at}.expect"), "a call completes or fails");
                }
            } else if run.script.is_none() {
                bad(format!("{at}.script"), "a start run has a script (possibly empty)");
            }
            let mut token = false;
            let mut ended = false;
            for (j, step) in run.script.iter().flatten().enumerate() {
                let at = format!("{at}.script[{j}]");
                match step {
                    Exchange::Reuse { reuse, answer, expect } => {
                        if !token {
                            bad(at.clone(), "a reuse step follows a resume or cancel step");
                        }
                        if *reuse == ReuseKind::Cancel && answer.is_some() {
                            bad(format!("{at}.answer"), "a reused cancel takes no answer");
                        }
                        if expect.kind != FailureKind::Host {
                            bad(format!("{at}.expect.kind"), "reusing a token is a host failure");
                        }
                    }
                    Exchange::Resume { .. } | Exchange::Cancel { .. } => {
                        if ended {
                            bad(at, "no request follows a cancel");
                        }
                        token = true;
                        ended |= matches!(step, Exchange::Cancel { .. });
                    }
                }
            }
            if ended && !matches!(run.expect, Outcome::Cancelled) {
                bad(format!("{at}.expect"), "a cancelled execution ends cancelled");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_text_accepts_decimal_forms_and_compares_values() {
        let f = |t: &str| FloatText::new(t).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(f("0.5"), f("5e-1"));
        assert_eq!(f("3"), f("3.0"));
        assert_eq!(f("0.30000000000000004"), FloatText::finite(0.1 + 0.2).expect("finite"));
        assert_ne!(f("0.3"), FloatText::finite(0.1 + 0.2).expect("finite"));
        assert_ne!(f("-0.0"), f("0.0"));
        assert_eq!(f("2.5E+300").get(), 2.5e300);
        assert_eq!(f("1e-7").to_string(), "1e-7");
        assert_eq!(f("3").to_string(), "3.0");
        assert_eq!(f("-0.0").to_string(), "-0.0");
        // The shortest round-trip form reads back to the same value.
        for t in ["0.1", "1e300", "-123.456", "5e-324", "1.7976931348623157e308"] {
            assert_eq!(f(&f(t).to_string()), f(t), "{t}");
        }
    }

    #[test]
    fn float_text_rejects_other_text_and_non_finite_values() {
        for t in [
            "", "-", ".5", "1.", "01", "+1", "1e", "1e+", "1.5.2", "NaN", "inf", "-inf", "1e400",
            "-1e400", "0x10", " 1", "1_0",
        ] {
            assert!(FloatText::new(t).is_err(), "{t:?}");
        }
        assert!(FloatText::finite(f64::NAN).is_none());
        assert!(FloatText::finite(f64::INFINITY).is_none());
    }

    #[test]
    fn float_and_list_values_round_trip_through_json() {
        let v: Value = serde_json::from_str(r#"{ "list": [{ "float": "0.25" }, { "list": [] }] }"#)
            .expect("v");
        assert_eq!(
            v,
            Value::List(vec![
                Value::Float(FloatText::finite(0.25).expect("finite")),
                Value::List(vec![])
            ])
        );
        assert_eq!(
            serde_json::to_string(&v).expect("json"),
            r#"{"list":[{"float":"0.25"},{"list":[]}]}"#
        );
    }

    #[test]
    fn range_values_are_two_decimal_bounds() {
        let text = r#"{"range":{"first":"-5","last":"3"}}"#;
        let v: Value = serde_json::from_str(text).expect("v");
        assert_eq!(v, Value::Range { first: IntText::from(-5_i64), last: IntText::from(3_i64) });
        assert_eq!(serde_json::to_string(&v).expect("json"), text);
        for bad in [
            r#"{"range":{"first":"1"}}"#,
            r#"{"range":{"first":1,"last":"3"}}"#,
            r#"{"range":{"first":"01","last":"3"}}"#,
            r#"{"range":{"first":"1","last":"3","step":"1"}}"#,
        ] {
            assert!(serde_json::from_str::<Value>(bad).is_err(), "{bad}");
        }
    }
}
