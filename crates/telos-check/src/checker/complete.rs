//! Completion of normally completing tails (§8.3.2) and inference of the outer shape of
//! an unannotated return (§8.3.3).
//!
//! A destination (function, closure, returning operation clause) collects its tails:
//! the final expression of its body, through blocks and the arms of paired conditionals and
//! `match`. With a declared type each tail is checked on its own: the type unchanged
//! first (result error sets may widen), then `Some(x)` or `Ok(x)`, then `Ok(Some(x))`,
//! as the outer layers permit. Without one, the layers are inferred from all tails and
//! failures together. Every insertion is recorded for the runtime.

use telos_core::Span;

use super::{Boundary, Checker, Deferred, SiteKind, Tail, TailSite};
use crate::codes;
use crate::report::{Insertion, Target, Wrap};
use crate::types::Ty;

impl Checker<'_> {
    pub(super) fn insert(&mut self, span: Span, wrap: Wrap, target: Target) {
        self.insertions.push(Insertion { span, wrap, target });
    }

    /// The type a call of this destination returns. `what` names it in diagnostics.
    /// `body` is the destination's body, where findings about the destination as a
    /// whole are located: a body whose value is its only tail, and an undecidable
    /// completion (whose remedy is the declaration's return type).
    pub(super) fn complete(
        &mut self,
        boundary: Boundary,
        declared: Option<&Ty>,
        what: &str,
        target: Target,
        body: Option<Span>,
    ) -> Ty {
        if let Some(d) = declared {
            for tail in &boundary.tails {
                let at = if tail.sites.is_empty() { body.unwrap_or(tail.span) } else { tail.span };
                self.complete_tail(tail, d, &format!("{what} returns"), target, at);
            }
            return d.clone();
        }
        self.infer_completion(&boundary, what, target, body)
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
        let mark = self.store.reassume(&tail.equations);
        self.complete_tail_under(tail, declared, context, target, at);
        self.store.forget(mark);
    }

    fn complete_tail_under(
        &mut self,
        tail: &Tail,
        declared: &Ty,
        context: &str,
        target: Target,
        at: Span,
    ) {
        let t = self.store.prune(&tail.ty);
        if matches!(self.store.prune(declared), Ty::Unit)
            && !matches!(t, Ty::Unit | Ty::Never | Ty::Var(_) | Ty::Unknown)
        {
            if self.discards_result(&t) {
                self.error(
                    codes::UNUSED_RESULT,
                    "Handle the discarded result, propagate it with !, or write let _ = ..."
                        .to_owned(),
                    at,
                );
            } else {
                self.insert(tail.span, Wrap::Discard, target);
            }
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
    fn infer_completion(
        &mut self,
        boundary: &Boundary,
        what: &str,
        target: Target,
        body: Option<Span>,
    ) -> Ty {
        let tails: Vec<(Span, Ty)> =
            boundary.tails.iter().map(|t| (t.span, self.store.prune(&t.ty))).collect();
        // The sites of the last tail that contributed to `payload`.
        let mut previous: Option<&[TailSite]> = None;
        let normal = |t: &Ty| !matches!(t, Ty::Never | Ty::Unknown);
        let absent = !boundary.absence_sites.is_empty();
        let any_result = tails.iter().any(|(_, t)| matches!(t, Ty::Result(..)));
        let any_plain = tails.iter().any(|(_, t)| normal(t) && !matches!(t, Ty::Result(..)));
        let result_layer =
            boundary.capture || boundary.fallible || (any_result && (any_plain || absent));
        // A forwarded Result<T?, E> supplies the option layer for plain siblings.
        // Its own payload must stay intact, even when another path exits via `?`.
        let any_option = tails.iter().any(|(_, t)| match t {
            Ty::Option(_) => true,
            Ty::Result(ok, _) if result_layer => matches!(self.store.prune(ok), Ty::Option(_)),
            _ => false,
        });
        let any_bare =
            tails.iter().any(|(_, t)| normal(t) && !matches!(t, Ty::Option(_) | Ty::Result(..)));
        // A capturing block has only the result layer (§8.4): an option is a payload.
        let option_layer = !boundary.capture && (absent || (any_option && any_bare));
        if result_layer {
            for &span in &boundary.absence_sites {
                self.insert(span, Wrap::Ok, Target::Absence);
            }
        }
        let mut payload = Ty::Never;
        for ((span, t), tail) in tails.iter().zip(&boundary.tails) {
            let (span, t) = (*span, t.clone());
            let contributes = match &t {
                Ty::Never | Ty::Unknown => continue,
                Ty::Result(ok, row) if result_layer => {
                    if absent && !matches!(self.store.prune(ok), Ty::Option(_) | Ty::Unknown) {
                        self.error(
                            codes::ABSENCE,
                            "This result needs an optional success type because `?` can exit with None. Use `!` to propagate the error and return the payload.",
                            span,
                        );
                    }
                    let context = format!("{what} forwards");
                    let r = self.store.flow_row(*row, boundary.row);
                    self.check(codes::UNDECLARED_ERROR, span, &context, r);
                    (**ok).clone()
                }
                Ty::Var(_) if result_layer || option_layer => {
                    // §8.3.3: decided at the generic definition with rigid parameters, a
                    // generic payload is wrapped like any plain one (an identity at
                    // abstract `T` returns its argument). The decision stands only if the
                    // variable is still generic when the group is generalized.
                    self.deferred_generic.push(Deferred {
                        ty: t.clone(),
                        message: format!(
                            "{what} returns a value of a generic type here; whether it is wrapped or forwarded is not decided, annotate the return type"
                        ),
                        at: body.unwrap_or(span),
                    });
                    if option_layer {
                        let wrap = if result_layer { Wrap::OkSome } else { Wrap::Some };
                        self.insert(span, wrap, target);
                        Ty::option(t.clone())
                    } else {
                        self.insert(span, Wrap::Ok, target);
                        t.clone()
                    }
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
                    // Located at the innermost conditional or `match` arm whose branches
                    // disagree, as a non-tail expression would report it.
                    let site = previous.and_then(|p| common_site(p, &tail.sites));
                    let (at, context) = match site {
                        Some(TailSite { at, kind: SiteKind::If, .. }) => {
                            (at, "The conditional branches disagree".to_owned())
                        }
                        Some(TailSite { at, kind: SiteKind::Arm, .. }) => {
                            (at, "This match arm disagrees with the earlier arms".to_owned())
                        }
                        None => {
                            (span, format!("{what}: this result disagrees with the earlier ones"))
                        }
                    };
                    self.check(codes::TYPE_MISMATCH, at, &context, Err(m));
                }
            }
            previous = Some(&tail.sites);
        }
        if option_layer && matches!(self.store.prune(&payload), Ty::Never) {
            payload = Ty::option(self.store.fresh());
        }
        if boundary.capture && !boundary.fallible && !any_result {
            // Nothing reaches this boundary: `Result<T, Never>`.
            self.store.fix_row(boundary.row);
        }
        if result_layer { Ty::result(payload, boundary.row) } else { payload }
    }
}

/// The innermost site two tails both pass through.
fn common_site(a: &[TailSite], b: &[TailSite]) -> Option<TailSite> {
    let mut site = None;
    for (x, y) in a.iter().zip(b) {
        if x.key != y.key {
            break;
        }
        site = Some(*y);
        if x.at != y.at {
            break;
        }
    }
    site
}
