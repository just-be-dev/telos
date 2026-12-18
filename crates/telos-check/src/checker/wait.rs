//! Selective waiting (spec §9.5, provisional): the prelude `Wait` effect's built-in
//! combinators under `describe`.
//!
//! - `describe Wait.Choose(requests)`: `requests: List<Effect<Wait, A>>` gives
//!   `Effect<Wait, A>`.
//! - `describe Wait.Map(request, transform)`: `request: Effect<Wait, A>` and a pure
//!   `transform: fn(A) -> B` give `Effect<Wait, B>`. The transform runs in the waiting
//!   task only if its branch wins, so it may not require effects.
//!
//! Building a description needs no `Wait` evidence; `Effect.perform` of one requires
//! `Wait`, as for any described operation.

use telos_core::Span;
use telos_syntax::ast::{Arg, ExprKind};

use super::{Checker, Global};
use crate::codes;
use crate::types::Ty;

/// The effect the combinators belong to.
const WAIT: &str = "Wait";

impl Checker<'_> {
    /// Whether `effect` is the prelude `Wait` (the program declares none).
    pub(super) fn is_prelude_wait(&self, effect: &str) -> bool {
        effect == WAIT
            && matches!(self.decls.get(WAIT), Some(Global::Effect(d))
                if std::ptr::eq(*d, telos_syntax::prelude::wait()))
    }

    /// `describe Wait.Choose(...)` or `describe Wait.Map(...)`.
    pub(super) fn wait_combinator(&mut self, name: &str, args: &[Arg], at: Span) -> Ty {
        let exprs: Vec<_> = args
            .iter()
            .filter_map(|a| match a {
                Arg::Expr(x) => Some(x),
                Arg::Hole(span) => {
                    self.error(
                        codes::HANDLER,
                        "describe takes no holes; supply every argument",
                        *span,
                    );
                    None
                }
            })
            .collect();
        let want = if name == "Choose" { 1 } else { 2 };
        if exprs.len() != want || args.len() != want {
            let message =
                format!("Wait.{name} takes {want} argument(s) but describe gives {}", args.len());
            self.error(codes::ARITY, message, at);
            for x in exprs {
                self.expr(x);
            }
            return Ty::Unknown;
        }
        let answer = self.store.fresh();
        let request =
            Ty::Request(Box::new(Ty::Interface(WAIT.to_owned(), vec![])), Box::new(answer.clone()));
        if name == "Choose" {
            let t = self.expr(exprs[0]);
            let expected = Ty::list(request);
            self.flow(
                codes::TYPE_MISMATCH,
                exprs[0].anchor(),
                "The requests of Wait.Choose",
                &t,
                &expected,
            );
            return Ty::Request(
                Box::new(Ty::Interface(WAIT.to_owned(), vec![])),
                Box::new(self.store.prune(&answer)),
            );
        }
        let t = self.expr(exprs[0]);
        self.flow(codes::TYPE_MISMATCH, exprs[0].anchor(), "The request of Wait.Map", &t, &request);
        let mapped = self.store.fresh();
        let expected = self.store.pure_fn(vec![answer], mapped.clone());
        if matches!(exprs[1].kind, ExprKind::Lambda(_)) {
            self.lambda_hint = Some(expected.clone());
        }
        let f = self.expr(exprs[1]);
        self.flow(
            codes::TYPE_MISMATCH,
            exprs[1].anchor(),
            "The transform of Wait.Map",
            &f,
            &expected,
        );
        Ty::Request(
            Box::new(Ty::Interface(WAIT.to_owned(), vec![])),
            Box::new(self.store.prune(&mapped)),
        )
    }
}
