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
//! A value whose checked type is owned data (`List<Int>`) retains no cell, whatever
//! the callees that built it did with their arguments ([`OwnedData`]).

mod affine;
mod value;
mod walk;

use telos_core::{Code, Diagnostic};
use telos_syntax::ast::{Expr, Program};

use crate::codes;

/// What the ownership pass found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ownership {
    /// Errors: `capture` and `affine`.
    pub diagnostics: Vec<Diagnostic>,
}

/// Whether the type checker found that an expression's value is owned data, which
/// cannot hold a closure.
pub(crate) type OwnedData<'a> = &'a dyn Fn(&Expr) -> bool;

/// Run the pass over `program`, which should have type checked. Without the checker's
/// types it relies on the function summaries alone; [`crate::check`] supplies them.
#[must_use]
pub fn analyze(program: &Program) -> Ownership {
    analyze_with(program, &Default::default(), None)
}

pub(crate) fn analyze_with(
    program: &Program,
    plans: &crate::provisions::Plans,
    owned_data: Option<OwnedData<'_>>,
) -> Ownership {
    let found =
        walk::Analyzer::new(program).with_provisions(plans).with_types(owned_data).run(program);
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
