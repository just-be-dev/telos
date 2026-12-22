//! [`CheckedProgram`]: what the compile side hands the runtime.

use std::collections::BTreeMap;

use crate::ast;
use crate::elaboration::{Completion, Rows};
use crate::fixed::Widths;

/// An executable checked program: the elaborated tree and the checker's decisions
/// about it, everything the runtime needs to load and run it and nothing that needs
/// the parser or the checker to interpret.
///
/// The tree is the one the checker verified, after every compile-side elaboration:
/// the library linked, `for` loops, member expansion and constructor sugar lifted,
/// direct provision lists ordered into installations, canonical evidence and
/// labels installed. [`Widths`] gives the operators and patterns of fixed-width integers
/// their types. [`Completion`] and [`Rows`] say how the runtime completes tails
/// and passes row evidence; [`CheckedProgram::requirements`] is each function's
/// host-facing requirement row.
///
/// The runtime trusts the typing decisions recorded here (it does not re-check
/// them) but still refuses what it cannot load (duplicate declarations,
/// unsupported forms) with a diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedProgram {
    program: ast::Program,
    completion: Completion,
    rows: Rows,
    widths: Widths,
    requirements: BTreeMap<String, Vec<String>>,
}

impl CheckedProgram {
    /// The elaborated `program` completed as `completion`, with no full-row
    /// functions and no recorded requirement rows.
    #[must_use]
    pub fn new(program: ast::Program, completion: Completion) -> Self {
        Self {
            program,
            completion,
            rows: Rows::default(),
            widths: Widths::new(),
            requirements: BTreeMap::new(),
        }
    }

    /// With the checker's full-row decisions (§5.8.1).
    #[must_use]
    pub fn with_rows(mut self, rows: Rows) -> Self {
        self.rows = rows;
        self
    }

    /// With the checker's fixed-width integer types (§2.3.9).
    #[must_use]
    pub fn with_widths(mut self, widths: Widths) -> Self {
        self.widths = widths;
        self
    }

    /// With the host-facing requirement row of each function, by name: the effects a
    /// host must grant to start it (§10, "Start").
    #[must_use]
    pub fn with_requirements(mut self, requirements: BTreeMap<String, Vec<String>>) -> Self {
        self.requirements = requirements;
        self
    }

    /// The elaborated tree.
    #[must_use]
    pub const fn program(&self) -> &ast::Program {
        &self.program
    }

    /// How tails are completed.
    #[must_use]
    pub const fn completion(&self) -> &Completion {
        &self.completion
    }

    /// The full-row decisions.
    #[must_use]
    pub const fn rows(&self) -> &Rows {
        &self.rows
    }

    /// The fixed-width integer types of operators and patterns.
    #[must_use]
    pub const fn widths(&self) -> &Widths {
        &self.widths
    }

    /// The requirement row of function `name`; empty for a pure function and for a
    /// program prepared without the checker.
    #[must_use]
    pub fn requirements(&self, name: &str) -> &[String] {
        self.requirements.get(name).map_or(&[], Vec::as_slice)
    }

    /// Every recorded requirement row, by function name.
    #[must_use]
    pub const fn all_requirements(&self) -> &BTreeMap<String, Vec<String>> {
        &self.requirements
    }
}
