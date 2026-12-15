//! `telos-check` behind the runner's seams: the [`Checker`] and the semantic load gate.
//!
//! # Load: static rejection, not the prototype's runtime failure
//!
//! The canonical spec checks a program when it loads: the TypeScript snapshot's lack of
//! load-time type checking is one of its "Not implemented" bullets (extension feature
//! `load-time-checking`). [`CheckedLoad`] therefore admits a parsed program through
//! [`telos_check::admit`]:
//!
//! - **rejected**: the load fails with kind `runtime` (the kind both corpora use for
//!   load rejections) at the first error diagnostic, with its message;
//! - **incomplete**: the checker could not establish the program, so the load is
//!   [`Pending`] (component `checker`), never `ok`;
//! - **verified** (warnings allowed): the load is `ok` with the [`Loaded`] program, unless
//!   the source has an explicit `requires` row. `telos-check` does not check requirement
//!   rows yet (its `COVERAGE.md`, "Not yet ported"), while the reference rejects row
//!   violations at load, so such a load stays [`Pending`].
//!
//! This differs from the core corpus wherever the prototype loads a program and fails
//! only when it runs, or loads it and leaves rejection to its opt-in checker: those
//! cases expect `"load": "ok"` and observe a static rejection. `conformance/README.md`
//! lists them. Nothing here runs Telos code: signatures and runs of a loaded program go
//! to the runtime, which does not exist yet.
//!
//! # Check
//!
//! [`TelosChecker`] parses the source and reports [`telos_check::check`] as it is:
//! status, every diagnostic with its code, severity and byte span, and the declaration
//! types (informative).

use telos_check::{LoadPolicy, Loaded, Status};
use telos_core::Source;
use telos_syntax::lexer::{Keyword, TokenKind, tokenize};
use telos_syntax::{ParseOptions, ast};

use crate::adapter::{CheckDiagnostic, CheckReport, Checker, Component, Failed, Pending, Step};
use crate::format::{CheckStatus, FailureKind};
use crate::syntax::{SemanticLoad, SyntaxParser, parse};

/// What [`CheckedLoad`] reports as pending for an incomplete check.
pub const CHECK_INCOMPLETE: &str = "semantic load: check incomplete";

/// What [`CheckedLoad`] reports as pending for a verified program with a `requires` row.
pub const REQUIREMENT_ROWS: &str = "semantic load: requirement rows not checked";

/// The syntax gate followed by [`CheckedLoad`].
#[must_use]
pub fn checked_parser() -> SyntaxParser<CheckedLoad> {
    SyntaxParser::new().with_semantics(CheckedLoad)
}

/// The semantic load gate: `telos-check`'s verdict on a parsed program.
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckedLoad;

impl SemanticLoad for CheckedLoad {
    type Program = Loaded;

    fn load_parsed(
        &mut self,
        source: &Source,
        parsed: ast::Program,
    ) -> Step<Result<Loaded, Failed>> {
        let loaded = match telos_check::admit(parsed, LoadPolicy::AllowIncomplete) {
            Ok(loaded) => loaded,
            Err(error) => {
                // `admit` refuses only a rejected report under `AllowIncomplete`.
                let first = error.causes().next();
                return Ok(Err(Failed {
                    kind: FailureKind::Runtime,
                    span: first.and_then(|d| d.span),
                    message: Some(first.map_or_else(|| error.message(), |d| d.message.clone())),
                }));
            }
        };
        if loaded.report().status == Status::Incomplete {
            let first = loaded.report().incompletes().next().map(|d| d.message.as_str());
            let feature = match first {
                Some(message) => format!("{CHECK_INCOMPLETE} ({message})"),
                None => CHECK_INCOMPLETE.to_owned(),
            };
            return Err(Pending::new(Component::Checker, feature));
        }
        if has_requirement_row(source) {
            return Err(Pending::new(Component::Checker, REQUIREMENT_ROWS));
        }
        Ok(Ok(loaded))
    }
}

/// Whether `source` writes an explicit `requires` row (anything but `requires _`).
fn has_requirement_row(source: &Source) -> bool {
    let Ok(tokens) = tokenize(source) else { return false };
    tokens.windows(2).any(|pair| {
        matches!(pair[0].kind, TokenKind::Keyword(Keyword::Requires))
            && source.slice(pair[1].span) != Some("_")
    })
}

/// The static checker: `telos-check` on the parsed source.
#[derive(Clone, Copy, Debug, Default)]
pub struct TelosChecker;

impl Checker for TelosChecker {
    fn check(&mut self, source: &Source) -> Step<CheckReport> {
        let Ok(program) = parse(source, ParseOptions::default()) else {
            // The runner checks only sources the reference parses; a parse failure here
            // is already judged by the load item.
            return Err(Pending::new(Component::Parser, "check: source does not parse"));
        };
        let report = telos_check::check(&program);
        Ok(CheckReport {
            status: match report.status {
                Status::Verified => CheckStatus::Verified,
                Status::Incomplete => CheckStatus::Incomplete,
                Status::Rejected => CheckStatus::Rejected,
            },
            diagnostics: report.diagnostics.iter().map(CheckDiagnostic::from).collect(),
            types: Some(report.types),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::Parser;
    use crate::loc::loc_of_span;

    fn src(text: &str) -> Source {
        Source::new("t.telos", text).expect("small source")
    }

    #[test]
    fn a_rejection_fails_the_load_at_the_first_error() {
        let s = src("fn main() {\n  x\n}\nfn f() { y }\n");
        let Ok(Err(f)) = checked_parser().load(&s) else { panic!("expected a rejection") };
        assert_eq!(f.kind, FailureKind::Runtime);
        assert_eq!(f.message.as_deref(), Some("Unknown name x"));
        let loc = loc_of_span(&s, f.span.expect("located"));
        assert_eq!((loc.line, loc.col), (2, 3));
    }

    #[test]
    fn a_verified_program_loads() {
        let loaded = checked_parser().load(&src("fn main() {\n  1\n}\n"));
        assert!(matches!(loaded, Ok(Ok(_))), "{loaded:?}");
    }

    #[test]
    fn only_explicit_requirement_rows_keep_the_load_pending() {
        let effect = "effect Log { fn Say(s: String) -> () }\n";
        let row = src(&format!("{effect}fn f() requires Log {{\n  Log.Say(\"a\")\n}}\n"));
        assert!(has_requirement_row(&row));
        let inferred = src(&format!("{effect}fn f() requires _ {{\n  Log.Say(\"a\")\n}}\n"));
        assert!(!has_requirement_row(&inferred));
    }

    #[test]
    fn the_checker_reports_codes_and_spans() {
        let s = src("fn main() { x }");
        let report = TelosChecker.check(&s).expect("parses");
        assert_eq!(report.status, CheckStatus::Rejected);
        let [d] = report.diagnostics.as_slice() else { panic!("{report:?}") };
        assert_eq!(d.code, "unknown-name");
        assert_eq!(s.slice(d.span.expect("located")), Some("x"));
    }
}
