//! Static capture, lifetime, ownership and affine-use checks (spec §5.2, §6.3–6.4, §7).
//!
//! A separate pass over the AST, run after type checking. It computes for every value
//! the *tracked roots* it can retain ([`value::Val`]): scoped instances
//! (`given h as c`), `mut` cells and one-shot continuations. Each move of a value into
//! a place that outlives a root is checked:
//!
//! - an instance must not outlive its installation (§6.3): `capture`;
//! - a cell outliving its frame is promoted to a persistent cell, which requires
//!   `Heap` (§5.2). The requirement itself is inferred and checked by the type
//!   checker's row inference; this pass records each promotion and why;
//! - a continuation must stay in its clause and be consumed at most once on every
//!   path (§7): `affine`.
//!
//! Functions get summaries ([`value::Callable`]): which parameters their result may
//! retain, which they keep, and which they may use more than once, computed to a
//! fixed point over the whole program. Unknown callees are treated conservatively:
//! their result may retain every argument and they may use an argument many times.
//!
//! The results are hooks for later phases: [`Ownership::promoted`] lists every cell
//! promoted to the heap and why, which cleanup (finalizing persistent cells) and a
//! concurrency checker (cells shared across tasks) can consume.

mod affine;
mod value;
mod walk;

use std::collections::BTreeMap;

use telos_core::{Code, Diagnostic, Span};
use telos_syntax::ast::Program;

use crate::codes;

/// A `mut` cell that must outlive its frame (§5.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Promotion {
    /// The first place found where a value retaining it leaves its frame.
    pub escape: Span,
    /// Why, for tooling: `the result of this closure retains count`.
    pub reason: String,
}

/// What the ownership pass found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ownership {
    /// Errors: `capture` and `affine`.
    pub diagnostics: Vec<Diagnostic>,
    /// Promoted cells, by the span of the binding's name.
    pub promoted: BTreeMap<Span, Promotion>,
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
    Ownership { diagnostics, promoted: found.promoted }
}

fn codes_for(kind: &str) -> Code {
    match kind {
        "affine" => codes::AFFINE,
        _ => codes::CAPTURE,
    }
}
