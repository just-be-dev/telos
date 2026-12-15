//! What the host needs to know about entry functions before running one: parameter
//! names and annotations, and whether the entry's requirements are known to be empty.
//!
//! `telos-check` does not infer requirement rows yet (its `COVERAGE.md`), so this crate
//! cannot compute an entry's requirements in general. It can prove the common case
//! exactly: an entry that, through every top-level function it names, never names an
//! `effect`, `impl` or `machine` declaration (or an inline machine effect) performs no
//! operation and installs no handler, so its requirement row is empty (§10, "Start").
//! The analysis is over identifier tokens inside each function's span, so it is
//! conservative: a local variable that shadows such a declaration makes the entry
//! [`Requirements::Unknown`], never wrongly pure. Unknown entries are reported as
//! unsupported, not run.

use std::collections::{BTreeSet, HashMap, HashSet};

use telos_core::Source;
use telos_syntax::ast::{self, Decl};
use telos_syntax::lexer::{Token, TokenKind};

/// What is known about an entry's requirement row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirements {
    /// Proven empty: the entry is pure and runs with `call`.
    None,
    /// Not established: the entry may perform effects.
    Unknown,
}

/// One top-level function as the host sees it.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) params: Vec<ast::Param>,
    pub(crate) requirements: Requirements,
}

/// The entries of a program and the effects it declares.
#[derive(Clone, Debug, Default)]
pub(crate) struct Entries {
    pub(crate) functions: HashMap<String, Entry>,
    /// Effect names a host may grant: `effect` declarations and inline machine effects.
    pub(crate) effects: BTreeSet<String>,
}

impl Entries {
    /// Analyse `program`, whose source tokenizes to `tokens`.
    pub(crate) fn of(source: &Source, tokens: &[Token], program: &ast::Program) -> Self {
        let mut effects = BTreeSet::new();
        let mut effectful: HashSet<&str> = HashSet::new();
        for decl in &program.decls {
            match decl {
                Decl::Effect(e) => {
                    effects.insert(e.name.name.clone());
                    effectful.insert(e.name.as_str());
                }
                Decl::Machine(m) => {
                    if let Some(effect) = &m.inline_effect {
                        effects.insert(effect.name.name.clone());
                        effectful.insert(effect.name.as_str());
                    }
                    effectful.insert(m.name.as_str());
                }
                Decl::Impl(i) => {
                    effectful.insert(i.name.as_str());
                }
                Decl::Fn(_) | Decl::Error(_) => {}
            }
        }
        let fns: Vec<&ast::FnDecl> = program
            .decls
            .iter()
            .filter_map(|d| match d {
                Decl::Fn(f) => Some(f),
                _ => None,
            })
            .collect();
        let fn_names: HashSet<&str> = fns.iter().map(|f| f.name.as_str()).collect();
        // Per function: whether it names an effectful declaration, and the functions it names.
        let mut direct: HashMap<&str, bool> = HashMap::new();
        let mut calls: HashMap<&str, Vec<&str>> = HashMap::new();
        for f in &fns {
            let mut names_effect = false;
            let mut callees = Vec::new();
            let inside = tokens
                .iter()
                .filter(|t| t.span.start >= f.span.start && t.span.end <= f.span.end)
                .filter(|t| matches!(t.kind, TokenKind::Ident | TokenKind::Upper));
            for token in inside {
                let Some(name) = source.slice(token.span) else { continue };
                if effectful.contains(name) {
                    names_effect = true;
                } else if fn_names.contains(name) {
                    callees.push(name);
                }
            }
            direct.insert(f.name.as_str(), names_effect);
            calls.insert(f.name.as_str(), callees);
        }
        // Propagate along calls to a fixed point.
        let mut impure: HashSet<&str> =
            direct.iter().filter(|(_, e)| **e).map(|(name, _)| *name).collect();
        loop {
            let before = impure.len();
            for (name, callees) in &calls {
                if !impure.contains(name) && callees.iter().any(|c| impure.contains(c)) {
                    impure.insert(name);
                }
            }
            if impure.len() == before {
                break;
            }
        }
        let functions = fns
            .iter()
            .map(|f| {
                let requirements = if impure.contains(f.name.as_str()) {
                    Requirements::Unknown
                } else {
                    Requirements::None
                };
                (f.name.name.clone(), Entry { params: f.params.clone(), requirements })
            })
            .collect();
        Self { functions, effects }
    }
}
