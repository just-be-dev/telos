//! Static capture, lifetime, ownership and affine-use checks (spec §5.2, §6.3–6.4, §7).
//!
//! A separate pass over the AST, run after type checking. It computes for every value
//! the *tracked roots* it can retain ([`value::Val`]): scoped instances
//! (`given h as c`), `mut` cells and one-shot continuations. Each move of a value into
//! a place that outlives a root is checked:
//!
//! - an instance must not outlive its installation (§6.3): `capture`;
//! - a cell must stay inside its declaring frame (§5.2): `capture`;
//! - a continuation must stay in its clause and be consumed at most once on every
//!   path (§7): `affine`.
//!
//! Functions get summaries ([`value::Callable`]): which parameters their result may
//! retain, which they keep, and which they may use more than once, computed to a
//! fixed point over the whole program. Unknown callees are treated conservatively:
//! their result may retain every argument and they may use an argument many times.
//!
mod affine;
mod value;
mod walk;

use telos_core::{Code, Diagnostic};
use telos_syntax::ast::Program;

use crate::codes;

/// What the ownership pass found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ownership {
    /// Errors: `capture` and `affine`.
    pub diagnostics: Vec<Diagnostic>,
}

/// Run the pass over `program`, which should have type checked.
#[must_use]
pub fn analyze(program: &Program) -> Ownership {
    analyze_with_plans(program, &Default::default())
}

pub(crate) fn analyze_with_plans(program: &Program, plans: &crate::provisions::Plans) -> Ownership {
    let found = walk::Analyzer::new(program).with_provisions(plans).run(program);
    let mut diagnostics = found.diagnostics;
    diagnostics.sort_by_key(|d| d.span.map(|s| (s.start, s.end)));
    Ownership { diagnostics }
}

fn codes_for(kind: &str) -> Code {
    match kind {
        "affine" => codes::AFFINE,
        _ => codes::CAPTURE,
    }
}
