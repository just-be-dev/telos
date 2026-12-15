//! Diagnostics shared by every phase: parser, checker, interpreter and host boundary.
//!
//! A [`Diagnostic`] is data, not an error type: phases collect them, and adapters turn
//! them into whatever their host expects (a CLI line, a JS `TelosError`, a checker
//! report). Its stable parts are the [`Phase`], the [`Severity`] and the [`Code`]; the
//! message is for people and may change.
//!
//! Codes are kebab-case strings owned by the crate that emits them, declared as
//! constants with [`Code::new`]. Reuse the TypeScript checker's codes
//! (`src/check/diagnostics.ts`) for the same conditions so that reports stay comparable.

use std::fmt;

use crate::source::{Source, Span};

/// A stable, kebab-case diagnostic code such as `type-mismatch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Code(&'static str);

impl Code {
    /// Declare a code. Use it in a `const` so that a malformed code fails to compile:
    ///
    /// ```
    /// use telos_core::Code;
    /// const TYPE_MISMATCH: Code = Code::new("type-mismatch");
    /// assert_eq!(TYPE_MISMATCH.as_str(), "type-mismatch");
    /// ```
    ///
    /// ```compile_fail
    /// const BAD: telos_core::Code = telos_core::Code::new("Type_Mismatch");
    /// ```
    ///
    /// # Panics
    ///
    /// Unless `code` is one or more `-`-separated words of `a`-`z` and `0`-`9`.
    #[must_use]
    pub const fn new(code: &'static str) -> Self {
        let bytes = code.as_bytes();
        assert!(!bytes.is_empty(), "empty diagnostic code");
        assert!(bytes[0] != b'-' && bytes[bytes.len() - 1] != b'-', "code starts or ends with -");
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            assert!(
                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-',
                "diagnostic codes are kebab-case: a-z, 0-9 and -"
            );
            assert!(!(b == b'-' && bytes[i + 1] == b'-'), "code contains --");
            i += 1;
        }
        Self(code)
    }

    /// The code as written.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// How a diagnostic affects the program. The names match the TypeScript checker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// The program is rejected.
    Error,
    /// Accepted, but suspicious.
    Warning,
    /// The phase could not establish this part; the program is not reported as verified.
    Incomplete,
}

impl Severity {
    /// `error`, `warning` or `incomplete`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Incomplete => "incomplete",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The phase that found a problem.
///
/// `Syntax`, `Runtime` and `Host` are the TypeScript reference's `TelosErrorKind`s, so a
/// JS adapter maps them one to one; `Check` is the static checker's report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Phase {
    /// Lexing and parsing, while loading a program.
    Syntax,
    /// Static checking.
    Check,
    /// Executing a program.
    Runtime,
    /// A contract violation at the host boundary (bad answer, missing capability, stale token).
    Host,
}

impl Phase {
    /// `syntax`, `check`, `runtime` or `host`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Syntax => "syntax",
            Self::Check => "check",
            Self::Runtime => "runtime",
            Self::Host => "host",
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One problem found in one [`Source`].
///
/// Build it with [`Diagnostic::new`] (or [`error`](Diagnostic::error)) and
/// [`with_span`](Diagnostic::with_span); fields may be added, so it cannot be built
/// literally outside this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Diagnostic {
    /// The phase that found it.
    pub phase: Phase,
    /// What it means for the program.
    pub severity: Severity,
    /// The stable code.
    pub code: Code,
    /// The human-readable message, without a location.
    pub message: String,
    /// The construct it is about, if any.
    pub span: Option<Span>,
}

impl Diagnostic {
    /// A diagnostic without a span.
    #[must_use]
    pub fn new(phase: Phase, severity: Severity, code: Code, message: impl Into<String>) -> Self {
        Self { phase, severity, code, message: message.into(), span: None }
    }

    /// An [`Severity::Error`] diagnostic without a span.
    #[must_use]
    pub fn error(phase: Phase, code: Code, message: impl Into<String>) -> Self {
        Self::new(phase, Severity::Error, code, message)
    }

    /// The same diagnostic about `span`.
    #[must_use]
    pub fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    /// The `(line, col)` of the span's start as the TypeScript reference reports it
    /// (`Loc`: 1-based line, 1-based UTF-16 column), or `None` without a span.
    #[must_use]
    pub fn js_location(&self, source: &Source) -> Option<(u32, u32)> {
        self.span.map(|span| {
            let p = source.position(span.start);
            (p.line, p.utf16_column)
        })
    }

    /// `name:line:col: severity[code]: message`, or `name: severity[code]: message`
    /// without a span: the format of the TypeScript reference's `formatDiagnostic`,
    /// with the same (UTF-16) column, so native and JS output compare byte for byte.
    #[must_use]
    pub fn render(&self, source: &Source) -> String {
        let (severity, code, message) = (self.severity, self.code, &self.message);
        match self.js_location(source) {
            Some((line, col)) => {
                format!("{}:{line}:{col}: {severity}[{code}]: {message}", source.name())
            }
            None => format!("{}: {severity}[{code}]: {message}", source.name()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNKNOWN_NAME: Code = Code::new("unknown-name");

    #[test]
    fn renders_like_the_typescript_reference() {
        let source = Source::new("main.telos", "let s = \"😀\"\nlet t = nope").expect("small");
        let at = u32::try_from(source.text().rfind("nope").expect("nope")).expect("small");
        let d = Diagnostic::error(Phase::Check, UNKNOWN_NAME, "Unknown name nope")
            .with_span(Span::new(at, at + 4));
        assert_eq!(d.js_location(&source), Some((2, 9)));
        assert_eq!(d.render(&source), "main.telos:2:9: error[unknown-name]: Unknown name nope");

        let first = Diagnostic::error(Phase::Check, UNKNOWN_NAME, "x").with_span(Span::empty(13));
        // Byte 13 is the closing quote, after the 4-byte, 2-unit emoji at byte 9.
        assert_eq!(first.render(&source), "main.telos:1:12: error[unknown-name]: x");

        let bare = Diagnostic::new(Phase::Host, Severity::Warning, UNKNOWN_NAME, "m");
        assert_eq!(bare.render(&source), "main.telos: warning[unknown-name]: m");
    }

    #[test]
    fn stable_strings() {
        assert_eq!(
            [Phase::Syntax, Phase::Check, Phase::Runtime, Phase::Host].map(Phase::as_str),
            ["syntax", "check", "runtime", "host"]
        );
        assert_eq!(
            [Severity::Error, Severity::Warning, Severity::Incomplete].map(Severity::as_str),
            ["error", "warning", "incomplete"]
        );
        assert_eq!(Code::new("a1-b2").to_string(), "a1-b2");
    }

    #[test]
    #[should_panic(expected = "kebab-case")]
    fn rejects_non_kebab_codes() {
        let _ = Code::new("Bad_Code");
    }

    #[test]
    #[should_panic(expected = "--")]
    fn rejects_double_dash() {
        let _ = Code::new("a--b");
    }
}
