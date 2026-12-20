//! The compile side's product: a [`CheckedProgram`] for the runtime, built from the
//! checker's elaborated tree and report. The runtime depends on `telos-ir` only, so
//! everything here that needs the checker's types (the completion and row
//! decisions, the requirement rows, the elaboration of direct provision lists)
//! happens before the runtime sees the program.

use std::collections::{BTreeMap, BTreeSet};

use telos_ir::{CheckedProgram, Completion, elaboration as ir};
use telos_syntax::ast::Program;

use crate::gate::Loaded;
use crate::report::{CheckReport, Elaboration, RowShape, Target, Wrap};

/// The runtime operation every runtime provides; never a host capability (§5.1).
const HEAP: &str = "Heap";

impl Loaded {
    /// The executable checked program: the checked tree with exactly the checker's
    /// completions (§8.3.2), row decisions (§5.8.1) and requirement rows.
    #[must_use]
    pub fn checked(&self) -> CheckedProgram {
        compile(self.program().clone(), self.report())
    }

    /// [`Loaded::checked`], keeping the report.
    #[must_use]
    pub fn into_checked(self) -> (CheckedProgram, CheckReport) {
        let (program, report) = self.into_parts();
        (compile(program, &report), report)
    }
}

/// Prepare `program` for the runtime without the checker gate: elaborate its direct
/// provision lists, members and constructor sugar (which need the checker's
/// analysis) and leave completion to the runtime's own rule
/// ([`Completion::Inferred`]). For the runtime's tests and the evaluation corpus;
/// hosts load through [`load`](crate::load) or [`admit`](crate::admit) and
/// [`Loaded::into_checked`].
///
/// # Errors
///
/// As [`prepare_provisions`](crate::prepare_provisions).
pub fn prepare(program: &Program) -> Result<CheckedProgram, telos_core::Diagnostic> {
    Ok(CheckedProgram::new(crate::prepare_provisions(program)?, Completion::Inferred))
}

fn compile(program: Program, report: &CheckReport) -> CheckedProgram {
    let e = &report.elaboration;
    CheckedProgram::new(program, Completion::Checked(e.insertions.iter().map(insertion).collect()))
        .with_rows(rows(e))
        .with_requirements(requirements(report))
}

/// The host-facing requirement row of every function: a written row in its written
/// order (§5.7.1, "Declared contract"), otherwise the inferred row, sorted; `Heap` left
/// out.
fn requirements(report: &CheckReport) -> BTreeMap<String, Vec<String>> {
    report
        .signatures
        .iter()
        .map(|(name, signature)| {
            let row = signature.declared.as_ref().unwrap_or(&signature.requires);
            let mut seen = BTreeSet::new();
            let row = row
                .iter()
                .filter(|r| r.as_str() != HEAP && seen.insert(r.as_str()))
                .cloned()
                .collect();
            (name.clone(), row)
        })
        .collect()
}

const fn wrap(w: Wrap) -> ir::Wrap {
    match w {
        Wrap::Ok => ir::Wrap::Ok,
        Wrap::Some => ir::Wrap::Some,
        Wrap::OkSome => ir::Wrap::OkSome,
        Wrap::Discard => ir::Wrap::Discard,
    }
}

/// One completion in the runtime's terms.
pub(crate) const fn insertion(i: &crate::report::Insertion) -> ir::Insertion {
    ir::Insertion {
        span: i.span,
        wrap: wrap(i.wrap),
        target: match i.target {
            Target::Value => ir::Target::Value,
            Target::Reply => ir::Target::Reply,
            Target::Recovery => ir::Target::Recovery,
            Target::Absence => ir::Target::Absence,
        },
    }
}

/// The full-row decisions in the runtime's terms.
fn rows(e: &Elaboration) -> ir::Rows {
    ir::Rows {
        functions: e.row_functions.iter().cloned().collect(),
        evidence: e
            .evidence
            .iter()
            .map(|ev| {
                let arg = match ev.shape {
                    RowShape::Known(w) => ir::RowArg::Known(w.map(wrap)),
                    RowShape::Inherited => ir::RowArg::Inherited,
                };
                (ev.span, arg)
            })
            .collect(),
        tails: e.row_tails.iter().copied().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertions_convert_field_for_field() {
        let span = telos_core::Span::new(3, 9);
        let i = insertion(&crate::report::Insertion {
            span,
            wrap: Wrap::OkSome,
            target: Target::Reply,
        });
        assert_eq!(i, ir::Insertion { span, wrap: ir::Wrap::OkSome, target: ir::Target::Reply });
    }

    #[test]
    fn a_checked_program_carries_the_decisions_and_requirement_rows() {
        let source = telos_core::Source::new(
            "t.telos",
            "effect Log =\n    | Info(m: String) -> Unit\nerror Zero\n\
             fn div(a: Int, b: Int) -> Result<Int, Zero> {\n  b == 0 ? Zero ?? a\n}\n\
             fn note() { Log.Info(\"x\") }\n",
        )
        .expect("small source");
        let loaded = crate::load(&source, crate::LoadPolicy::RequireVerified).expect("verified");
        let checked = loaded.checked();
        let Completion::Checked(insertions) = checked.completion() else { panic!("checked") };
        assert_eq!(insertions.len(), loaded.elaboration().insertions.len());
        assert_eq!(checked.requirements("note"), ["Log"]);
        assert!(checked.requirements("div").is_empty());
        assert_eq!(checked.program(), loaded.program());
    }
}
