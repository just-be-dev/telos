//! What the host needs to know about entry functions before running one: parameter
//! names and annotations, and the effects a host may grant.
//!
//! Requirement rows are not known here: `telos-check` does not infer them yet (its
//! `COVERAGE.md`). Until it does, [`crate::Program::signature`] states requirements only
//! for a program that declares no effect (so no entry can perform one), and
//! capabilities are enforced as the run reaches the host: an operation of an effect
//! the host did not grant ends the execution with a host error, as the reference's
//! `Execution` does.

use std::collections::{BTreeSet, HashMap};

use telos_syntax::ast::{self, Decl};

/// One top-level function as the host sees it.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) params: Vec<ast::Param>,
}

/// The entries of a program and the effects it declares.
#[derive(Clone, Debug, Default)]
pub(crate) struct Entries {
    pub(crate) functions: HashMap<String, Entry>,
    /// Effect names a host may grant: `effect` declarations and inline machine effects.
    pub(crate) effects: BTreeSet<String>,
}

impl Entries {
    /// The entries and declared effects of `program`.
    pub(crate) fn of(program: &ast::Program) -> Self {
        let mut effects = BTreeSet::new();
        let mut functions = HashMap::new();
        for decl in &program.decls {
            match decl {
                Decl::Effect(e) => {
                    effects.insert(e.name.name.clone());
                }
                Decl::Machine(m) => {
                    if let Some(effect) = &m.inline_effect {
                        effects.insert(effect.name.name.clone());
                    }
                }
                Decl::Fn(f) => {
                    functions.insert(f.name.name.clone(), Entry { params: f.params.clone() });
                }
                Decl::Impl(_) | Decl::Error(_) => {}
            }
        }
        Self { functions, effects }
    }
}
