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
mod compile;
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
pub use compile::prepare;
pub use gate::{LoadError, LoadPolicy, Loaded, admit, load};
pub use report::{
    CanonicalWrap, CheckReport, DeclKind, Elaboration, EvidenceLayer, EvidenceSource, Insertion,
    MemberRow, RowEvidence, RowShape, Signature, Status, Target, Wrap,
};

/// Check a parsed program without running it.
#[must_use]
pub fn check(program: &Program) -> CheckReport {
    check_lifted(lift::lift(program)).1
}

/// Check a desugared program ([`lift`]); returns it with its report.
pub(crate) fn check_lifted(lifted: lift::Lifted) -> (Program, CheckReport) {
    let (mut program, report, plans, members) = check_rows(lifted);
    members.remove_templates(&mut program);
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
        return prepare_constructors(result);
    }
    let (program, report, plans, members) = check_rows(lift::lift(&result));
    if program.decls.iter().any(|d| d.name().name.starts_with("#members:")) {
        result = program;
    }
    members.remove_templates(&mut result);
    if report.status == Status::Rejected
        && let Some(d) =
            report.diagnostics.into_iter().find(|d| d.severity == telos_core::Severity::Error)
    {
        return Err(d);
    }
    members.apply(&mut result);
    provisions::lower(&mut result, &plans);
    prepare_constructors(result)
}

fn prepare_constructors(mut program: Program) -> Result<Program, telos_core::Diagnostic> {
    let mut errors = Vec::new();
    lift::constructors::expand(&mut program, &mut errors);
    if let Some(error) = errors.into_iter().next() {
        return Err(error);
    }
    Ok(program)
}

fn check_rows(
    mut out: lift::Lifted,
) -> (Program, CheckReport, provisions::Plans, checker::members::Expansion) {
    // The normal case is one pass. Specialization can uncover another
    // direct call, so check to a fixed point before lowering any evidence.
    for depth in 0..=64 {
        let (mut report, plans, members) = checker::Checker::new(&out.program)
            .with_lift(
                out.diagnostics.clone(),
                out.includes.clone(),
                out.library.clone(),
                out.members.clone(),
            )
            .run();
        if depth == 64 {
            report.status = Status::Rejected;
            report.diagnostics.push(lift::error(
                codes::PATTERN,
                "Member expansion exceeded its depth limit",
                out.program.decls[0].name().span,
            ));
        } else if out.diagnostics.is_empty() && members.specialize_rows(&mut out) {
            if out.diagnostics.is_empty() {
                continue;
            }
            report.diagnostics.append(&mut out.diagnostics);
            report.status = Status::Rejected;
        }
        return (out.program, report, plans, members);
    }
    unreachable!()
}
