//! Provisional prelude declarations the checker and the runtime add when a program
//! does not declare the name itself.
//!
//! `Wait` (spec §9.5, provisional): the synchronization effect of selective waiting.
//! Its primitive leaves are host requests (the host owns time and message sources):
//! `Wait.Sleep(seconds)` answers `()` when the host fires the timer, and
//! `Wait.Receive(source)` answers the next message of the host source named
//! `source`. `Wait.Choose(requests)` and `Wait.Map(request, transform)` are generic
//! combinators, which an effect declaration cannot express; the checker and the
//! runtime treat them as built in, under `Effect<F>` only.

use std::sync::LazyLock;

use telos_core::Source;

use crate::ast::EffectDecl;

/// The source text of the prelude `Wait` effect.
pub const WAIT: &str = "effect Wait =
    | Sleep(seconds: Int) -> Unit
    | Receive(source: String) -> String
";

static WAIT_DECL: LazyLock<EffectDecl> = LazyLock::new(|| {
    let source = Source::new("prelude", WAIT).expect("small");
    let program = crate::parse(&source).expect("the prelude parses");
    match program.decls.into_iter().next() {
        Some(crate::ast::Decl::Effect(d)) => d,
        _ => unreachable!("the prelude declares Wait"),
    }
});

/// The prelude `Wait` effect.
#[must_use]
pub fn wait() -> &'static EffectDecl {
    &WAIT_DECL
}

/// The combinators of `Wait` the prelude provides outside its declaration.
pub const WAIT_COMBINATORS: [&str; 2] = ["Choose", "Map"];

/// Private evidence slot and intrinsic for performing a request through an
/// abstract effect parameter. The parser cannot produce this identifier.
pub const PERFORM_SLOT: &str = "#perform";
