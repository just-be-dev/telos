//! Loading and compiling through the checker gate.

use std::ops::Deref;

use telos_check::{CheckReport, LoadPolicy, Status};
use telos_core::{Diagnostic, Phase, Source};
use telos_ir::CheckedProgram;
use telos_runtime::codes;
use telos_syntax::ast;

use crate::error::{LoadError, Unestablished};

/// A program that passed the syntax gate, the checker gate and the runtime's load:
/// the only thing this crate runs. It is a [`telos_embed::Program`] (every host
/// method, through `Deref`) with the checker's report.
#[derive(Clone, Debug)]
pub struct Program {
    runtime: telos_embed::Program,
    report: CheckReport,
}

/// Parse, check and load `source`.
///
/// # Errors
///
/// A [`LoadError`]: syntax, a checker rejection, an incomplete check, or a runtime
/// load refusal.
pub fn load(source: &Source) -> Result<Program, LoadError> {
    let parsed = telos_syntax::parse(source).map_err(LoadError::Syntax)?;
    Program::from_parsed(source, parsed)
}

/// Check `parsed` and compile it to a [`CheckedProgram`]: only a
/// [`Status::Verified`] report (warnings allowed) is admitted.
fn checked(parsed: ast::Program) -> Result<(CheckedProgram, CheckReport), LoadError> {
    // `AllowIncomplete` keeps the report of an incomplete program for the error.
    let loaded =
        telos_check::admit(parsed, LoadPolicy::AllowIncomplete).map_err(LoadError::Rejected)?;
    let (checked, report) = loaded.into_checked();
    if report.status == Status::Incomplete {
        return Err(LoadError::Incomplete {
            reason: Unestablished::Check,
            report: Box::new(report),
        });
    }
    Ok((checked, report))
}

impl Program {
    /// Check and load `parsed`, the tree of `source` (for hosts that parse with their
    /// own options). Only a [`Status::Verified`] report (warnings allowed) is admitted;
    /// the checker compiles it to a [`CheckedProgram`] and the runtime loads that
    /// through [`telos_embed::Program::from_checked`], applying exactly the checker's
    /// completions (§8.3.2).
    ///
    /// # Errors
    ///
    /// As [`load`], without the syntax case.
    pub fn from_parsed(_source: &Source, parsed: ast::Program) -> Result<Self, LoadError> {
        let (checked, report) = checked(parsed)?;
        let runtime =
            telos_embed::Program::from_checked(&checked).map_err(LoadError::from_embedded)?;
        Ok(Self { runtime, report })
    }

    /// The checker's report: warnings, declaration types and the elaboration.
    #[must_use]
    pub const fn report(&self) -> &CheckReport {
        &self.report
    }

    /// The loaded program without the report: what a runtime-only host runs.
    #[must_use]
    pub const fn runtime(&self) -> &telos_embed::Program {
        &self.runtime
    }

    /// [`Program::runtime`], dropping the report.
    #[must_use]
    pub fn into_runtime(self) -> telos_embed::Program {
        self.runtime
    }
}

impl Deref for Program {
    type Target = telos_embed::Program;

    fn deref(&self) -> &telos_embed::Program {
        &self.runtime
    }
}

/// A checked artifact of a program and the checker's report about it: what
/// `telos compile` writes and [`telos_embed::Program::load`] runs without the
/// compiler (`docs/artifacts.md`).
#[derive(Clone, Debug)]
pub struct Compiled {
    artifact: Vec<u8>,
    report: CheckReport,
}

/// Parse, check and compile `source` to an artifact.
///
/// # Errors
///
/// As [`load`]: a program is compiled only if it would load.
pub fn compile(source: &Source) -> Result<Compiled, LoadError> {
    let parsed = telos_syntax::parse(source).map_err(LoadError::Syntax)?;
    Compiled::from_parsed(source, parsed)
}

impl Compiled {
    /// Check `parsed`, the tree of `source`, and compile it to an artifact. It passes
    /// the same gates as [`Program::from_parsed`], the runtime's load included, so an
    /// artifact this returns loads in a runtime of the same build.
    ///
    /// # Errors
    ///
    /// As [`Program::from_parsed`].
    pub fn from_parsed(_source: &Source, parsed: ast::Program) -> Result<Self, LoadError> {
        let (checked, report) = checked(parsed)?;
        telos_embed::Program::from_checked(&checked).map_err(LoadError::from_embedded)?;
        let artifact = telos_ir::artifact::encode(&checked).map_err(|e| {
            LoadError::Runtime(Diagnostic::error(Phase::Runtime, codes::INTERNAL, e.to_string()))
        })?;
        Ok(Self { artifact, report })
    }

    /// The artifact's bytes.
    #[must_use]
    pub fn artifact(&self) -> &[u8] {
        &self.artifact
    }

    /// The artifact's bytes, without the report.
    #[must_use]
    pub fn into_artifact(self) -> Vec<u8> {
        self.artifact
    }

    /// The checker's report: warnings, declaration types and the elaboration.
    #[must_use]
    pub const fn report(&self) -> &CheckReport {
        &self.report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallError, HostValue};

    fn program(text: &str) -> Program {
        let source = Source::new("t.telos", text).expect("small source");
        load(&source).expect("loads")
    }

    #[test]
    fn signatures_list_checked_requirement_rows() {
        let p = program(
            "effect Counter =\n    | Next -> Int\neffect Log =\n    | Info(m: String) -> Unit\n\
             fn draw() { Counter.Next }\n\
             fn both() requires { Log, Counter } { draw() }\n\
             fn pure(n: Int) { n + 1 }\n",
        );
        let sig = |name| p.signature(name).expect("signature").requirements;
        assert_eq!(sig("draw"), ["Counter"]);
        // A written row is the advertised contract, in its written order.
        assert_eq!(sig("both"), ["Log", "Counter"]);
        assert!(sig("pure").is_empty());
        assert_eq!(
            p.call("pure", &[HostValue::Int(telos_runtime::Int::from(1))]),
            Ok(HostValue::Int(telos_runtime::Int::from(2)))
        );
        assert!(matches!(p.call("draw", &[]), Err(CallError::Host(_))));
        assert!(matches!(p.start("draw", &[], &[]), Err(CallError::Host(_))));
    }

    #[test]
    fn a_row_violation_is_rejected_at_load() {
        let source = Source::new(
            "t.telos",
            "effect Counter =\n    | Next -> Int\nfn f() requires {} { Counter.Next }\n",
        )
        .expect("small source");
        assert!(matches!(load(&source), Err(LoadError::Rejected(_))));
    }
}
