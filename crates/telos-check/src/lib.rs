//! Telos static checking: name resolution, scopes, Hindley–Milner inference with error
//! rows, the completions of §8.3.2, and the load gate. A port of `src/check/` that
//! follows the spec where the prototype differs. It never runs Telos code and does not
//! depend on the runtime.
//!
//! ```
//! use telos_check::{LoadPolicy, Status, Wrap, check, load};
//! use telos_core::Source;
//!
//! let text = "error Zero\n\
//!             fn div(a: Int, b: Int) -> Result<Int, Zero> {\n  if b == 0 { Zero } else { a }\n}\n";
//! let source = Source::new("div.telos", text).unwrap();
//! let loaded = load(&source, LoadPolicy::RequireVerified).unwrap();
//! assert_eq!(loaded.report().types["div"], "fn(Int, Int) -> Result<Int, Zero>");
//! // `a` completes the body, so the runtime returns `Ok(a)` (§8.3.2).
//! let [insertion] = loaded.elaboration().insertions.as_slice() else { panic!() };
//! assert_eq!(source.slice(insertion.span), Some("a"));
//! assert_eq!(insertion.wrap, Wrap::Ok);
//!
//! let bad = Source::new("bad.telos", "fn main() { x }").unwrap();
//! let error = load(&bad, LoadPolicy::AllowIncomplete).unwrap_err();
//! assert_eq!(error.status, Status::Rejected);
//! assert_eq!(error.render(&bad), "bad.telos:1:13: error[unknown-name]: Unknown name x");
//! ```
//!
//! - [`check`] returns a [`CheckReport`]: a [`Status`], diagnostics with
//!   [`Phase::Check`](telos_core::Phase::Check), the type of each declaration and the
//!   [`Elaboration`].
//! - [`load`] and [`admit`] are the gate: they return a [`Loaded`] program only when the
//!   [`LoadPolicy`] accepts the report.
//!
//! What is checked, what is reported as incomplete and what is left to later work is
//! listed in `crates/telos-check/COVERAGE.md`.

#![forbid(unsafe_code)]

mod capture;
mod checker;
pub mod codes;
mod gate;
pub mod interface;
mod labels;
mod lift;
mod provisions;
mod report;
mod requirements;
mod types;

use telos_syntax::ast::Program;

pub use capture::{Ownership, Promotion, analyze as analyze_ownership};
pub use gate::{LoadError, LoadPolicy, Loaded, admit, load};
pub use report::{
    CanonicalWrap, CheckReport, DeclKind, Elaboration, EvidenceLayer, EvidenceSource, Insertion,
    RowEvidence, RowShape, Signature, Status, Target, Wrap,
};

/// Check a parsed program without running it.
#[must_use]
pub fn check(program: &Program) -> CheckReport {
    check_lifted(lift::lift(program)).1
}

/// Check a desugared program ([`lift`]); returns it with its report.
pub(crate) fn check_lifted(lifted: lift::Lifted) -> (Program, CheckReport) {
    let lift::Lifted { mut program, diagnostics, includes, library, members } = lifted;
    let (report, plans, members) =
        checker::Checker::new(&program).with_lift(diagnostics, includes, library, members).run();
    members.apply(&mut program);
    provisions::lower(&mut program, &plans);
    (program, report)
}

/// Elaborate direct provision lists for the unchecked runtime entrypoint.
/// Other expressions are left untouched; provision ordering itself needs type
/// and requirement information. Programs without lists bypass checking here.
///
/// # Errors
/// A diagnostic if a list has no statically valid installation plan.
pub fn prepare_provisions(program: &Program) -> Result<Program, telos_core::Diagnostic> {
    let mut result = program.clone();
    if !provisions::has_lists(&mut result) && !checker::members::present(&mut result) {
        return Ok(result);
    }
    let lift::Lifted { program, diagnostics, includes, library, members } = lift::lift(&result);
    let (report, plans, members) =
        checker::Checker::new(&program).with_lift(diagnostics, includes, library, members).run();
    if report.status == Status::Rejected
        && let Some(d) =
            report.diagnostics.into_iter().find(|d| d.severity == telos_core::Severity::Error)
    {
        return Err(d);
    }
    members.apply(&mut result);
    provisions::lower(&mut result, &plans);
    Ok(result)
}
