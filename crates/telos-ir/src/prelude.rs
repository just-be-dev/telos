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
//!
//! The declaration is built here as a tree, so the runtime needs no parser;
//! `telos-syntax` checks that it is exactly what parsing [`WAIT`] gives.

use std::sync::LazyLock;

use telos_core::Span;

use crate::ast::{EffectDecl, Ident, OpCase, OpParam, Type, TypeKind};

/// The source text of the prelude `Wait` effect.
pub const WAIT: &str = "effect Wait =
    | Sleep(seconds: Int) -> Unit
    | Receive(source: String) -> String
";

fn ident(name: &str, start: u32) -> Ident {
    let end = start + u32::try_from(name.len()).unwrap_or(0);
    Ident { name: name.into(), span: Span::new(start, end) }
}

fn named(name: &str, start: u32) -> Type {
    let name = ident(name, start);
    Type { span: name.span, kind: TypeKind::Name { name, args: Vec::new() } }
}

/// `| Op(param: Param) -> Answer` at byte `start` (of `Op`) in [`WAIT`].
fn op(name: (&str, u32), param: (&str, u32), ty: (&str, u32), answer: (&str, u32)) -> OpCase {
    let param_name = ident(param.0, param.1);
    let ty = named(ty.0, ty.1);
    let answer = named(answer.0, answer.1);
    let name = ident(name.0, name.1);
    OpCase {
        span: Span::new(name.span.start, answer.span.end),
        name,
        params: vec![OpParam {
            span: Span::new(param_name.span.start, ty.span.end),
            name: Some(param_name),
            ty,
        }],
        answer: Some(answer),
    }
}

static WAIT_DECL: LazyLock<EffectDecl> = LazyLock::new(|| EffectDecl {
    name: ident("Wait", 7),
    type_params: Vec::new(),
    keys: 0,
    cases: vec![
        op(("Sleep", 20), ("seconds", 26), ("Int", 35), ("Unit", 43)),
        op(("Receive", 54), ("source", 62), ("String", 70), ("String", 81)),
    ],
    includes: Vec::new(),
    span: Span::new(0, 87),
});

/// The prelude `Wait` effect: the declaration [`WAIT`] parses to, spans into it.
#[must_use]
pub fn wait() -> &'static EffectDecl {
    &WAIT_DECL
}

/// The combinators of `Wait` the prelude provides outside its declaration.
pub const WAIT_COMBINATORS: [&str; 2] = ["Choose", "Map"];

/// Private evidence slot and intrinsic for performing a request through an
/// abstract effect parameter. The parser cannot produce this identifier.
pub const PERFORM_SLOT: &str = "#perform";
