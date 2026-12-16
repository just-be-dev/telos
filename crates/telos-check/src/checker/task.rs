//! `Task.scope`, `Task.Fork` and `handle.Join` (spec §9, §9.1; provisional typing).
//!
//! The task API is not final (§9.1). This checker types it as follows:
//!
//! - `Task.scope(fn() { ... })` and `Task.scope(fn(tasks) { ... })` run the callback in
//!   a new scope. The scope's outcome is a result: `Result<A, E>` where `A` is the
//!   callback's payload and `E` joins the callback's own errors with the outer errors
//!   of every child forked into the scope. A scope whose children cannot fail and
//!   whose callback cannot fail has the empty error set, so `Task.scope(...)!` adds
//!   nothing to the caller (§8.2, `Result<A, Never>`).
//! - `Task.Fork(f)` and `tasks.Fork(f)` fork `f`, a zero-argument callback, into the
//!   innermost lexically enclosing scope and give a `Task<T>` handle, where `T` is the
//!   callback's result. `Task.Fork` outside a `Task.scope` callback is rejected.
//! - `handle.Join` waits for the child and gives `T`, including its outer result
//!   layer when the child is fallible (§9.1: `handle.Join!` propagates it).
//!
//! `actor(implementation, fn() { ... })` (§9.4) runs the callback under the
//! implementation, served by an owner task: it is typed as `f() given implementation`
//! is. The implementation must return its answers: one with explicit continuation clauses
//! or a completion clause is rejected (§9.4.2), as is a live reference.
//!
//! The callbacks' requirements are the call's, as for `boundary`: a child inherits
//! the handler context of the fork site (§9 rule 2). The capture and lifetime checks
//! of children (§9, §9.2) are in the ownership pass.

use telos_core::Span;
use telos_syntax::ast::{Arg, Expr, ExprKind};

use super::Checker;
use crate::codes;
use crate::requirements::ReqId;
use crate::types::Ty;

/// The nominal name of a task handle type, `Task<T>`.
pub(super) const TASK: &str = "Task";
/// The nominal name of the scope a `Task.scope` callback receives.
pub(super) const TASK_SCOPE: &str = "TaskScope";

impl Checker<'_> {
    /// The member of the prelude `Task` that `callee` names, if it names one.
    pub(super) fn task_member<'e>(&self, callee: &'e Expr) -> Option<&'e str> {
        let ExprKind::Member { object, name } = &callee.kind else { return None };
        let prelude =
            matches!(&object.kind, ExprKind::Var(n) if n == "Task") && self.is_prelude("Task");
        prelude.then_some(name.name.as_str())
    }

    /// Whether `callee` is `tasks.Fork` on a scope value.
    pub(super) fn is_scope_fork(&mut self, callee: &Expr) -> bool {
        let ExprKind::Member { object, name } = &callee.kind else { return false };
        if name.name != "Fork" {
            return false;
        }
        let ExprKind::Var(n) = &object.kind else { return false };
        let Some(local) = self.scope.lookup(n).cloned() else { return false };
        matches!(self.store.prune(&local.ty), Ty::Union(u, _) if u == TASK_SCOPE)
    }

    /// Check the callback `x` against `fn(params) -> ret` requiring `req`'s row.
    fn task_callback(&mut self, x: &Expr, params: Vec<Ty>, context: &str) -> (ReqId, Ty) {
        let req = self.store.req();
        let ret = self.store.fresh();
        let expected = Ty::func(params, ret.clone(), req);
        if matches!(x.kind, ExprKind::Lambda(_)) {
            self.lambda_hint = Some(expected.clone());
        }
        let t = self.expr(x);
        self.flow(codes::TYPE_MISMATCH, x.anchor(), context, &t, &expected);
        self.require_row(req);
        let ret = self.store.prune(&ret);
        let _ = t;
        (req, ret)
    }

    fn one_callback<'a>(&mut self, args: &'a [Arg], what: &str, at: Span) -> Option<&'a Expr> {
        if let [Arg::Expr(x)] = args {
            return Some(x);
        }
        let message = format!("{what} takes one callback, written directly");
        self.error(codes::ARITY, message, at);
        for a in args {
            if let Arg::Expr(x) = a {
                self.expr(x);
            }
        }
        None
    }

    /// `Task.scope(callback)`.
    pub(super) fn task_scope(&mut self, args: &[Arg], at: Span) -> Ty {
        let Some(body) = self.one_callback(args, "Task.scope", at) else { return Ty::Unknown };
        let params = match &body.kind {
            ExprKind::Lambda(l) if l.params.len() == 1 => {
                vec![Ty::Union(TASK_SCOPE.to_owned(), Vec::new())]
            }
            _ => Vec::new(),
        };
        self.task_scopes.push(Vec::new());
        let (_, ret) = self.task_callback(body, params, "The callback of Task.scope");
        let children = self.task_scopes.pop().unwrap_or_default();
        let mut out = match ret {
            r @ Ty::Result(..) => r,
            other => {
                let none = self.store.row(std::iter::empty(), true);
                Ty::result(other, none)
            }
        };
        for row in children {
            let Ty::Result(ok, _) = self.store.prune(&out) else { break };
            match self.store.join(&out, &Ty::result(*ok, row)) {
                Ok(t) => out = t,
                Err(m) => {
                    self.check(codes::TYPE_MISMATCH, at, "Task.scope", Err(m));
                    return Ty::Unknown;
                }
            }
        }
        out
    }

    /// `Task.Fork(callback)` or `tasks.Fork(callback)`.
    pub(super) fn task_fork(&mut self, args: &[Arg], at: Span) -> Ty {
        let Some(f) = self.one_callback(args, "Fork", at) else { return Ty::Unknown };
        if self.task_scopes.is_empty() {
            let message = "Task.Fork forks into the enclosing Task.scope; call it inside a Task.scope callback (§9)";
            self.error(codes::CONTROL, message, at);
        }
        let (req, ret) = self.task_callback(f, Vec::new(), "The callback of Fork");
        // The child's effects also reach the fork site as fork tokens (§9.2).
        if let Some(site) = self.current_req() {
            self.store.reqs.fork_edge(req, site);
        }
        if let Ty::Result(_, row) = &ret
            && let Some(children) = self.task_scopes.last_mut()
        {
            children.push(*row);
        }
        Ty::Union(TASK.to_owned(), vec![ret])
    }

    /// `object.name` on a task handle or a scope value, if `o` is one.
    pub(super) fn task_value_member(&mut self, o: &Ty, name: &str, at: Span) -> Option<Ty> {
        let Ty::Union(n, args) = o else { return None };
        match (n.as_str(), name) {
            (TASK, "Join") => Some(args.first().cloned().unwrap_or(Ty::Unknown)),
            (TASK, _) => {
                self.error(
                    codes::UNKNOWN_OPERATION,
                    format!("A task has no member {name}; it has Join"),
                    at,
                );
                Some(Ty::Unknown)
            }
            (TASK_SCOPE, "Fork") => {
                let message = "tasks.Fork must be called directly with one callback";
                self.error(codes::NOT_CALLABLE, message, at);
                Some(Ty::Unknown)
            }
            (TASK_SCOPE, _) => {
                self.error(
                    codes::UNKNOWN_OPERATION,
                    format!("A task scope has no member {name}; it has Fork"),
                    at,
                );
                Some(Ty::Unknown)
            }
            _ => None,
        }
    }

    /// `actor(implementation, callback)`.
    pub(super) fn actor(&mut self, args: &[Arg], at: Span) -> Ty {
        let [Arg::Expr(config), Arg::Expr(body)] = args else {
            let message =
                "actor takes an implementation and a callback: actor(implementation, fn() { ... })";
            self.error(codes::ARITY, message, at);
            for a in args {
                if let Arg::Expr(x) = a {
                    self.expr(x);
                }
            }
            return Ty::Unknown;
        };
        let impl_ty = self.expr(config);
        let impl_ty = self.store.prune(&impl_ty);
        let cat = config.anchor();
        let (effect, name, returns) = match &impl_ty {
            Ty::Config(c) => {
                self.require_row(c.deps);
                self.install_fails(&c.name, cat);
                (Some(c.effect.clone()), c.name.clone(), c.answer.is_none() && c.input.is_none())
            }
            Ty::Handler(h) => {
                self.require_row(h.deps);
                self.install_fails(&h.name, cat);
                if !h.params.is_empty() {
                    let message = format!(
                        "{} expects {} configuration argument(s); write {}(...)",
                        h.name,
                        h.params.len(),
                        h.name
                    );
                    self.error(codes::HANDLER, message, cat);
                }
                (Some(h.effect.clone()), h.name.clone(), h.answer.is_none() && h.input.is_none())
            }
            Ty::Never | Ty::Unknown => (None, String::new(), true),
            other => {
                let message =
                    format!("actor expects a configured implementation, got {}", self.fmt(other));
                self.error(codes::HANDLER, message, cat);
                (None, String::new(), true)
            }
        };
        if !returns {
            let message = format!(
                "actor runs implementations whose clauses return their answers; {name} has an explicit continuation or completion clause (§9.4.2)"
            );
            self.error(codes::HANDLER, message, cat);
        }
        self.scoped_req(effect.as_deref(), |this| {
            this.task_callback(body, Vec::new(), "The callback of actor").1
        })
    }
}
