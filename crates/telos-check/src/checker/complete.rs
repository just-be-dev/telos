//! Completion of normally completing tails (§8.3.2) and inference of the outer shape of
//! an unannotated return (§8.3.3).
//!
//! A destination (function, closure, returning operation clause) collects its tails:
//! the final expression of its body, through blocks and the arms of tail `if` and
//! `match`. With a declared type each tail is checked on its own: the type unchanged
//! first (result error sets may widen), then `Some(x)` or `Ok(x)`, then `Ok(Some(x))`,
//! as the outer layers permit. Without one, the layers are inferred from all tails and
//! failures together. Every insertion is recorded for the runtime.

use telos_core::Span;

use super::{Boundary, Checker, Tail};
use crate::codes;
use crate::report::{Insertion, Target, Wrap};
use crate::types::Ty;

impl Checker<'_> {
    fn insert(&mut self, span: Span, wrap: Wrap, target: Target) {
        self.insertions.push(Insertion { span, wrap, target });
    }

    /// The type a call of this destination returns. `what` names it in diagnostics.
    pub(super) fn complete(
        &mut self,
        boundary: Boundary,
        declared: Option<&Ty>,
        what: &str,
        target: Target,
    ) -> Ty {
        if let Some(d) = declared {
            for tail in &boundary.tails {
                self.complete_tail(tail, d, &format!("{what} returns"), target, tail.span);
            }
            return d.clone();
        }
        self.infer_completion(&boundary, what, target)
    }

    /// Check one tail against a declared destination, recording the insertion it needs.
    pub(super) fn complete_tail(
        &mut self,
        tail: &Tail,
        declared: &Ty,
        context: &str,
        target: Target,
        at: Span,
    ) {
        let t = self.store.prune(&tail.ty);
        if matches!(t, Ty::Never | Ty::Unknown) {
            return;
        }
        let mut attempts: Vec<(Option<Wrap>, Ty)> = vec![(None, declared.clone())];
        match self.store.prune(declared) {
            Ty::Result(ok, _) => {
                attempts.push((Some(Wrap::Ok), (*ok).clone()));
                if let Ty::Option(item) = self.store.prune(&ok) {
                    attempts.push((Some(Wrap::OkSome), (*item).clone()));
                }
            }
            Ty::Option(item) => attempts.push((Some(Wrap::Some), (*item).clone())),
            _ => {}
        }
        if attempts.len() > 1 {
            for (wrap, expected) in &attempts {
                let saved = self.store.clone();
                if self.store.flow(&t, expected).is_ok() {
                    if let Some(wrap) = wrap {
                        self.insert(tail.span, *wrap, target);
                    }
                    return;
                }
                self.store = saved;
            }
        }
        self.flow(codes::TYPE_MISMATCH, at, context, &t, declared);
    }

    /// §8.3.3: the least outer shape that admits every tail and failure of a destination
    /// without a declared type.
    fn infer_completion(&mut self, boundary: &Boundary, what: &str, target: Target) -> Ty {
        let tails: Vec<(Span, Ty)> =
            boundary.tails.iter().map(|t| (t.span, self.store.prune(&t.ty))).collect();
        let concrete = |t: &Ty| !matches!(t, Ty::Never | Ty::Unknown | Ty::Var(_));
        let any_result = tails.iter().any(|(_, t)| matches!(t, Ty::Result(..)));
        let any_plain = tails.iter().any(|(_, t)| concrete(t) && !matches!(t, Ty::Result(..)));
        let result_layer = boundary.fallible || (any_result && any_plain);
        let payload_tails: Vec<&(Span, Ty)> =
            tails.iter().filter(|(_, t)| !(result_layer && matches!(t, Ty::Result(..)))).collect();
        let any_option = payload_tails.iter().any(|(_, t)| matches!(t, Ty::Option(_)));
        let any_bare =
            payload_tails.iter().any(|(_, t)| concrete(t) && !matches!(t, Ty::Option(_)));
        let option_layer = any_option && any_bare;
        let mut payload = Ty::Never;
        for (span, t) in &tails {
            let (span, t) = (*span, t.clone());
            let contributes = match &t {
                Ty::Never | Ty::Unknown => continue,
                Ty::Result(ok, row) if result_layer => {
                    let context = format!("{what} forwards");
                    let r = self.store.flow_row(*row, boundary.row);
                    self.check(codes::UNDECLARED_ERROR, span, &context, r);
                    (**ok).clone()
                }
                Ty::Var(_) if result_layer || option_layer => {
                    self.incomplete(
                        format!(
                            "{what} returns a value of a generic type here; whether it is wrapped or forwarded is not decided, annotate the return type"
                        ),
                        span,
                    );
                    continue;
                }
                Ty::Option(_) if option_layer => {
                    if result_layer {
                        self.insert(span, Wrap::Ok, target);
                    }
                    t.clone()
                }
                _ if option_layer => {
                    self.insert(span, if result_layer { Wrap::OkSome } else { Wrap::Some }, target);
                    Ty::option(t.clone())
                }
                _ => {
                    if result_layer {
                        self.insert(span, Wrap::Ok, target);
                    }
                    t.clone()
                }
            };
            match self.store.join(&payload, &contributes) {
                Ok(joined) => payload = joined,
                Err(m) => {
                    let context = format!("{what}: this result disagrees with the earlier ones");
                    self.check(codes::TYPE_MISMATCH, span, &context, Err(m));
                }
            }
        }
        if result_layer {
            if option_layer && matches!(self.store.prune(&payload), Ty::Never) {
                payload = Ty::option(self.store.fresh());
            }
            Ty::result(payload, boundary.row)
        } else {
            payload
        }
    }
}
