//! The load gate: the only way to obtain a [`Loaded`] program, so a host that runs only
//! `Loaded` programs cannot run one the checker rejected. It does not depend on the
//! runtime; [`Loaded::into_checked`] compiles a `Loaded` program to the
//! [`telos_ir::CheckedProgram`] the runtime runs.

use std::fmt;

use telos_core::{Diagnostic, Severity, Source};
use telos_syntax::ast::Program;

use crate::report::{CheckReport, Elaboration, Status};

/// Which reports the gate accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LoadPolicy {
    /// Only [`Status::Verified`]. The default, as `loadChecked` in TypeScript.
    #[default]
    RequireVerified,
    /// Also [`Status::Incomplete`]: no errors, but parts the checker did not establish.
    /// The incomplete diagnostics stay in the report.
    AllowIncomplete,
}

impl LoadPolicy {
    /// Whether a report with this status passes.
    #[must_use]
    pub const fn admits(self, status: Status) -> bool {
        match status {
            Status::Verified => true,
            Status::Incomplete => matches!(self, Self::AllowIncomplete),
            Status::Rejected => false,
        }
    }
}

/// A program that passed the gate, with the report that admitted it.
#[derive(Clone, Debug)]
pub struct Loaded {
    program: Program,
    report: CheckReport,
}

impl Loaded {
    /// The checked syntax tree.
    #[must_use]
    pub const fn program(&self) -> &Program {
        &self.program
    }

    /// The report (warnings and, under [`LoadPolicy::AllowIncomplete`], incompletes).
    #[must_use]
    pub const fn report(&self) -> &CheckReport {
        &self.report
    }

    /// The completions the runtime must apply.
    #[must_use]
    pub const fn elaboration(&self) -> &Elaboration {
        &self.report.elaboration
    }

    /// The tree and the report.
    #[must_use]
    pub fn into_parts(self) -> (Program, CheckReport) {
        (self.program, self.report)
    }
}

/// Why the gate refused a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError {
    /// [`Status::Rejected`] (a syntax or type error) or [`Status::Incomplete`].
    pub status: Status,
    /// Every diagnostic: the syntax error alone, or the whole check report.
    pub diagnostics: Vec<Diagnostic>,
}

impl LoadError {
    /// The diagnostics that caused the refusal: errors when rejected, incompletes otherwise.
    pub fn causes(&self) -> impl Iterator<Item = &Diagnostic> {
        let wanted =
            if self.status == Status::Rejected { Severity::Error } else { Severity::Incomplete };
        self.diagnostics.iter().filter(move |d| d.severity == wanted)
    }

    /// The summary line `TelosTypeError` uses, e.g.
    /// `Type check failed with 2 error(s); first: Unknown name x`.
    #[must_use]
    pub fn message(&self) -> String {
        let count = self.causes().count();
        let first =
            self.causes().next().map(|d| format!("; first: {}", d.message)).unwrap_or_default();
        if self.status == Status::Rejected {
            format!("Type check failed with {count} error(s){first}")
        } else {
            format!("Type check incomplete: {count} part(s) not checked{first}")
        }
    }

    /// Every cause rendered with its position, one per line.
    #[must_use]
    pub fn render(&self, source: &Source) -> String {
        self.causes().map(|d| d.render(source)).collect::<Vec<_>>().join("\n")
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for LoadError {}

/// Admit a parsed program: link the library it uses
/// ([`telos_syntax::library::link`]: `File.open`), check it and apply the policy.
/// The admitted program is the linked, lifted one.
///
/// # Errors
///
/// A [`LoadError`] when the report's status is not admitted by `policy`.
pub fn admit(mut program: Program, policy: LoadPolicy) -> Result<Loaded, LoadError> {
    // Link the library first, so its lowering (`File.open` to `bracket`) is lifted
    // and checked like the program's own code; the runtime loads the desugared
    // program the report describes.
    telos_syntax::library::link(&mut program);
    let (program, report) = crate::check_lifted(crate::lift::lift(&program));
    if policy.admits(report.status) {
        let program = crate::lift::install_canonical(program, &report.elaboration.canonical);
        let program = crate::labels::specialize(program, &report.elaboration.labels);
        Ok(Loaded { program, report })
    } else {
        Err(LoadError { status: report.status, diagnostics: report.diagnostics })
    }
}

/// Parse, check and admit a source text.
///
/// # Errors
///
/// A [`LoadError`] with the syntax diagnostic, or as [`admit`].
pub fn load(source: &Source, policy: LoadPolicy) -> Result<Loaded, LoadError> {
    let program = telos_syntax::parse(source)
        .map_err(|d| LoadError { status: Status::Rejected, diagnostics: vec![d] })?;
    admit(program, policy)
}
