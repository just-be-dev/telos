//! What the host needs to know about entry functions before running one: parameter
//! names and annotations, and the effects the entry requires (§10, "Start").
//!
//! The requirements are the rows the checked program records
//! ([`telos_ir::CheckedProgram::requirements`]): `telos-check` infers every function's
//! requirement row and checks written bounds ([`telos_check::Signature`]); an entry
//! with a written row advertises that row in its written order (§5.4, "Declared
//! contract"); an entry without one advertises its inferred row, sorted. `Heap` is
//! left out: it is a trusted runtime operation the host does not grant (§5.1), and
//! persistent cells are the runtime's to provide.

use std::collections::{BTreeSet, HashMap};

use telos_ir::CheckedProgram;
use telos_syntax::ast::{self, Decl};

/// One top-level function as the host sees it.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) params: Vec<ast::Param>,
    /// The effects the host must grant to start the entry. Empty: a pure entry that
    /// runs with `call`.
    pub(crate) requirements: Vec<String>,
}

/// The entries of a program and the effects it declares.
#[derive(Clone, Debug, Default)]
pub(crate) struct Entries {
    pub(crate) functions: HashMap<String, Entry>,
    /// Effect names a host may grant: `effect` declarations and inline machine effects.
    pub(crate) effects: BTreeSet<String>,
}

impl Entries {
    /// The entries of a checked program.
    pub(crate) fn of(checked: &CheckedProgram) -> Self {
        let program = checked.program();
        let mut effects = BTreeSet::new();
        let mut functions = HashMap::new();
        for decl in &program.decls {
            match decl {
                // The prelude's traversal effects (`Iterate`, `Reverse`, §2.2, §2.3.8)
                // are answered by evidence, never by a host.
                Decl::Effect(e)
                    if [telos_syntax::library::ITERATE, telos_syntax::library::REVERSE]
                        .contains(&e.name.name.as_str()) => {}
                Decl::Effect(e) => {
                    effects.insert(e.name.name.clone());
                }
                Decl::Machine(m) => {
                    if let Some(effect) = &m.inline_effect {
                        effects.insert(effect.name.name.clone());
                    }
                }
                Decl::Fn(f) if f.name.name.starts_with("#members:") => {}
                Decl::Fn(f) => {
                    let requirements = checked.requirements(f.name.as_str()).to_vec();
                    functions.insert(
                        f.name.name.clone(),
                        Entry { params: f.params.clone(), requirements },
                    );
                }
                Decl::Impl(_) | Decl::Error(_) | Decl::ErrorSet(_) | Decl::Type(_) => {}
            }
        }
        // The provisional prelude `Wait` (§9.5), unless the program names its own.
        if !program.decls.iter().any(|d| d.name().as_str() == "Wait") {
            effects.insert(telos_syntax::prelude::wait().name.name.clone());
        }
        Self { functions, effects }
    }
}
