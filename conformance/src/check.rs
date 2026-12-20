//! `telos-check` behind the runner's seams: the [`Checker`] and the semantic load gate.
//!
//! # Load: static rejection, not the prototype's runtime failure
//!
//! The canonical spec checks a program when it loads: the TypeScript snapshot's lack of
//! load-time type checking is one of its "Not implemented" bullets (extension feature
//! `load-time-checking`). [`CheckedLoad`] therefore loads a parsed program through the
//! `telos` embedding façade ([`telos::Program::from_parsed`]), which admits it with
//! `telos-check` and then loads it into the runtime with the checker's elaboration:
//!
//! - **rejected**: the load fails with kind `runtime` (the kind both corpora use for
//!   load rejections) at the first error diagnostic, with its message;
//! - **incomplete**: the checker could not establish the program, so the load is
//!   [`Pending`] (component `checker`), never `ok`;
//! - **refused by the runtime**: a construct the runtime does not implement is
//!   [`Pending`] (component `runtime`); any other runtime load error fails the load;
//! - **verified** (warnings allowed): the load is `ok` with the program the runtime
//!   loaded ([`telos::embed::Program`]).
//!
//! With `--artifacts` ([`CheckedLoad::artifacts`]) a verified program instead goes
//! through the runtime-only path a host without the compiler takes: compiled to an
//! artifact ([`telos::Compiled`]), its bytes loaded by
//! [`telos::embed::Program::load`]. The corpus then pins that a checked artifact runs
//! exactly as the program loaded from source.
//!
//! This differs from the core corpus wherever the prototype loads a program and fails
//! only when it runs, or loads it and leaves rejection to its opt-in checker: those
//! cases expect `"load": "ok"` and observe a static rejection. `conformance/README.md`
//! lists them. Runs of a loaded program go to [`crate::runtime::TelosRuntime`].
//!
//! # Check
//!
//! [`TelosChecker`] parses the source and reports [`telos_check::check`] as it is:
//! status, every diagnostic with its code, severity and byte span, and the declaration
//! types (informative).

use telos::{LoadError, Unestablished};
use telos_check::Status;
use telos_core::Source;
use telos_syntax::{ParseOptions, ast};

use crate::adapter::{CheckDiagnostic, CheckReport, Checker, Component, Failed, Pending, Step};
use crate::format::{CheckStatus, FailureKind};
use crate::syntax::{SemanticLoad, SyntaxParser, failed_of, parse};

/// What [`CheckedLoad`] reports as pending for an incomplete check.
pub const CHECK_INCOMPLETE: &str = "semantic load: check incomplete";

/// The syntax gate followed by [`CheckedLoad`].
#[must_use]
pub fn checked_parser() -> SyntaxParser<CheckedLoad> {
    SyntaxParser::new().with_semantics(CheckedLoad::default())
}

/// The semantic load gate: the `telos` façade's checked load of a parsed program.
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckedLoad {
    artifacts: bool,
}

impl CheckedLoad {
    /// Load every verified program through its artifact, as a runtime-only host does.
    #[must_use]
    pub const fn artifacts() -> Self {
        Self { artifacts: true }
    }
}

impl SemanticLoad for CheckedLoad {
    type Program = telos::embed::Program;

    fn load_parsed(
        &mut self,
        source: &Source,
        parsed: ast::Program,
    ) -> Step<Result<telos::embed::Program, Failed>> {
        if !self.artifacts {
            return match telos::Program::from_parsed(source, parsed) {
                Ok(program) => Ok(Ok(program.into_runtime())),
                Err(error) => load_error(&error),
            };
        }
        let compiled = match telos::Compiled::from_parsed(source, parsed) {
            Ok(compiled) => compiled,
            Err(error) => return load_error(&error),
        };
        // A compiled artifact always loads: a refusal here is a fault of the format.
        Ok(telos::embed::Program::load(compiled.artifact()).map_err(|e| Failed {
            kind: FailureKind::Runtime,
            span: None,
            message: Some(format!("artifact: {e}")),
        }))
    }
}

/// A refused load as the runner judges it.
fn load_error(error: &LoadError) -> Step<Result<telos::embed::Program, Failed>> {
    match error {
        LoadError::Rejected(rejected) => {
            let first = rejected.causes().next();
            Ok(Err(Failed {
                kind: FailureKind::Runtime,
                span: first.and_then(|d| d.span),
                message: Some(first.map_or_else(|| rejected.message(), |d| d.message.clone())),
            }))
        }
        LoadError::Incomplete { reason: Unestablished::Check, .. } => {
            let feature = match error.diagnostic() {
                Some(d) => format!("{CHECK_INCOMPLETE} ({})", d.message),
                None => CHECK_INCOMPLETE.to_owned(),
            };
            Err(Pending::new(Component::Checker, feature))
        }
        LoadError::Unsupported(d) => {
            Err(Pending::new(Component::Runtime, format!("load: {}", d.message)))
        }
        LoadError::Syntax(d) | LoadError::Runtime(d) => Ok(Err(failed_of(d))),
    }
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

    /// `telos-check` on the linked graph; a linking error is a rejection with the
    /// linker's diagnostics. Spans are entry-local ([`crate::modules::entry_span`]);
    /// `types` lists the entry's own declarations.
    fn check_modules(
        &mut self,
        source: &Source,
        modules: &[(String, Source)],
    ) -> Step<CheckReport> {
        let entry_diagnostic = |sources: &telos_core::SourceMap, d: &telos_core::Diagnostic| {
            CheckDiagnostic { span: crate::modules::entry_span(sources, d.span), ..d.into() }
        };
        let linked = match crate::modules::link(source, modules) {
            Ok(linked) => linked,
            Err(rejected) => {
                if rejected.diagnostics.iter().any(crate::modules::is_parse_error) {
                    return Err(Pending::new(Component::Parser, "check: a module does not parse"));
                }
                return Ok(CheckReport {
                    status: CheckStatus::Rejected,
                    diagnostics: rejected
                        .diagnostics
                        .iter()
                        .map(|d| entry_diagnostic(&rejected.sources, d))
                        .collect(),
                    types: None,
                });
            }
        };
        let report = telos_check::check(&linked.program);
        Ok(CheckReport {
            status: match report.status {
                Status::Verified => CheckStatus::Verified,
                Status::Incomplete => CheckStatus::Incomplete,
                Status::Rejected => CheckStatus::Rejected,
            },
            diagnostics: report
                .diagnostics
                .iter()
                .map(|d| entry_diagnostic(&linked.sources, d))
                .collect(),
            types: Some(report.types.into_iter().filter(|(name, _)| !name.contains('@')).collect()),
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
    fn explicit_rows_are_checked_at_load() {
        let effect = "effect Counter =\n    | Next -> Int\n";
        let row = src(&format!("{effect}fn f() -> Int requires Counter {{ Counter.Next }}\n"));
        assert!(matches!(checked_parser().load(&row), Ok(Ok(_))));
        // A body that needs more than its written row is rejected, not admitted.
        let narrow = src(&format!("{effect}fn f() -> Int requires {{}} {{ Counter.Next }}\n"));
        let Ok(Err(f)) = checked_parser().load(&narrow) else { panic!("expected a rejection") };
        assert_eq!(f.kind, FailureKind::Runtime);
        let inferred = src(&format!("{effect}fn f() -> Int requires _ {{ Counter.Next }}\n"));
        assert!(matches!(checked_parser().load(&inferred), Ok(Ok(_))));
        // No effect is declared, so the empty row cannot be violated.
        let empty = src("fn f() -> Int requires {} { 1 }\n");
        assert!(matches!(checked_parser().load(&empty), Ok(Ok(_))));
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
