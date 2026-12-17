//! Requirement-row inference (§5): which implicit implementations a body needs.
//!
//! Every function, closure, `impl` and machine body is a [`ReqFrame`]. Performing
//! `E.Op` adds `E` to the frame's body row; calling a function adds the callee's row
//! (for a callback parameter, a row that call sites fill in); `given h` removes `h`'s
//! effect from its body and adds what `h` needs; a closure that reads or writes a
//! captured `mut` cell adds that cell's token. When the frame ends its body row flows
//! into its own row, minus the cells it owns: private state is discharged (§5.1)
//! unless a closure over it escapes through the result, an assignment to an outer
//! cell, or an operation argument, in which case the frame requires `Heap` for the
//! creation and the escaping closure keeps the token for its invocations (§5.2).

use std::collections::BTreeSet;

use telos_core::Span;

use super::{Binding, Checker};
use crate::codes;
use crate::requirements::{FORKED, HEAP, ReqId};
use crate::types::Ty;

/// A `mut` cell, for diagnostics about closures capturing it (§5.2).
#[derive(Clone, Debug)]
pub(super) struct CellSite {
    /// The binding's name.
    pub(super) name: String,
    /// The first read or write of it from a closure deeper than its declaration.
    pub(super) captured: Option<Span>,
}

/// The requirement state of one body being checked.
#[derive(Debug)]
pub(super) struct ReqFrame {
    /// What the body requires, before discharging its own cells.
    body: ReqId,
    /// The row callers see (the function type's row, or a handler's dependencies).
    sig: ReqId,
    /// The closure depth of the frame (see [`super::Scope::depth`]).
    depth: usize,
    /// Cell tokens of the `mut` bindings declared in this body.
    owned: Vec<String>,
    /// A closure over one of `owned` may outlive the body.
    escaped: bool,
}

impl Checker<'_> {
    /// Start the requirement frame of a body whose callers see `sig`.
    pub(super) fn push_req_frame(&mut self, sig: ReqId) {
        let body = self.store.req();
        let depth = self.scope.depth;
        self.req_frames.push(ReqFrame { body, sig, depth, owned: Vec::new(), escaped: false });
    }

    /// End the innermost frame. `results` are the types of values leaving the body
    /// normally (its result, or the answers of handler clauses).
    pub(super) fn pop_req_frame(&mut self, results: &[Ty]) {
        let mut frame = self.req_frames.pop().expect("a requirement frame was pushed");
        if !frame.owned.is_empty() && results.iter().any(|t| self.carries(t, &frame.owned)) {
            frame.escaped = true;
        }
        if frame.escaped {
            self.store.reqs.add(frame.body, [HEAP.to_owned()]);
        }
        let owned: BTreeSet<String> = frame.owned.into_iter().collect();
        self.store.reqs.edge(frame.body, frame.sig, owned);
    }

    /// The current body row.
    pub(super) fn current_req(&self) -> Option<ReqId> {
        self.req_frames.last().map(|f| f.body)
    }

    /// The body here requires `effect` (§5).
    pub(super) fn require(&mut self, effect: &str) {
        if let Some(r) = self.current_req() {
            self.store.reqs.add(r, [effect.to_owned()]);
        }
    }

    /// The body here requires everything `row` requires (a call).
    pub(super) fn require_row(&mut self, row: ReqId) {
        if let Some(r) = self.current_req() {
            self.store.reqs.flow(row, r);
        }
    }

    /// Check `body` with a fresh body row; its requirements other than `handled` flow
    /// to the enclosing row (a `given` installation).
    pub(super) fn scoped_req<T>(
        &mut self,
        handled: Option<&str>,
        body: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.installed_req(handled, None, body)
    }

    /// [`Self::scoped_req`] for a `given` of `installed`: when it keeps `mut` state,
    /// tasks forked in the body must not perform its effect (§9.2), which is checked
    /// once the rows are complete.
    pub(super) fn installed_req<T>(
        &mut self,
        handled: Option<&str>,
        installed: Option<(String, Span)>,
        body: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let Some(outer) = self.current_req() else { return body(self) };
        let inner = self.store.req();
        if let Some(f) = self.req_frames.last_mut() {
            f.body = inner;
        }
        let out = body(self);
        if let Some(f) = self.req_frames.last_mut() {
            f.body = outer;
        }
        // An installation also discharges the interfaces its effect includes (§5.6.5),
        // for its own body and for the children forked there.
        let mut except: BTreeSet<String> = BTreeSet::new();
        if let Some(h) = handled {
            except.insert(h.to_owned());
            if let Some(included) = self.store.includes.get(h) {
                except.extend(included.iter().cloned());
            }
            let forked: Vec<String> = except.iter().map(|e| format!("{FORKED}{e}")).collect();
            except.extend(forked);
            if let Some((name, span)) = installed
                && self.stateful_impl(&name)
            {
                self.shared_installs.push((inner, h.to_owned(), name, span));
            }
        }
        self.store.reqs.edge(inner, outer, except);
        out
    }

    /// Check `body` against a row bounded to nothing (`origin` names it in a violation);
    /// what it requires still flows to the enclosing row.
    pub(super) fn pure_req<T>(
        &mut self,
        origin: crate::requirements::Origin,
        body: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let Some(outer) = self.current_req() else { return body(self) };
        let level = self.store.level;
        let inner = self.store.reqs.bounded(BTreeSet::new(), origin, level);
        if let Some(f) = self.req_frames.last_mut() {
            f.body = inner;
        }
        let out = body(self);
        if let Some(f) = self.req_frames.last_mut() {
            f.body = outer;
        }
        self.store.reqs.edge(inner, outer, BTreeSet::new());
        out
    }

    /// A `mut` binding: a fresh cell owned by the innermost frame.
    pub(super) fn define_cell(&mut self, name: &str, ty: Ty) {
        self.cells += 1;
        let token = format!("{HEAP}#{}", self.cells);
        self.cell_sites.insert(token.clone(), CellSite { name: name.to_owned(), captured: None });
        if let Some(f) = self.req_frames.last_mut() {
            f.owned.push(token.clone());
        }
        let depth = self.scope.depth;
        self.scope.bind(
            name,
            Binding { ty, mutable: true, cell: Some(token), depth, needs: None, instance: None },
        );
    }

    /// A read or write of `binding`: from a closure deeper than the cell, the closure's
    /// invocations touch persistent state.
    pub(super) fn touch(&mut self, binding: &Binding, at: Span) {
        if let Some(token) = &binding.cell
            && binding.depth < self.scope.depth
        {
            let token = token.clone();
            if let Some(site) = self.cell_sites.get_mut(&token) {
                site.captured.get_or_insert(at);
            }
            self.require(&token);
        }
    }

    /// A value of type `ty` is stored where it outlives the frames deeper than
    /// `depth` (an assignment to an outer cell, an operation argument): closures over
    /// their cells escape.
    pub(super) fn escape(&mut self, ty: &Ty, depth: Option<usize>) {
        let mut rows = Vec::new();
        self.store.req_rows(ty, &mut rows);
        if rows.is_empty() {
            return;
        }
        for i in 0..self.req_frames.len() {
            let frame = &self.req_frames[i];
            if frame.escaped || frame.owned.is_empty() || depth.is_some_and(|d| frame.depth <= d) {
                continue;
            }
            let owned = frame.owned.clone();
            if rows.iter().any(|r| owned.iter().any(|t| self.store.reqs.raw(*r).contains(t))) {
                self.req_frames[i].escaped = true;
            }
        }
    }

    /// Whether a value of type `t` holds a closure over one of `cells`.
    fn carries(&self, t: &Ty, cells: &[String]) -> bool {
        let mut rows = Vec::new();
        self.store.req_rows(t, &mut rows);
        rows.iter().any(|r| cells.iter().any(|c| self.store.reqs.raw(*r).contains(c)))
    }

    /// Whether the implementation `name` declares a `mut` in its setup.
    fn stateful_impl(&self, name: &str) -> bool {
        self.program.decls.iter().any(|d| match d {
            telos_syntax::ast::Decl::Impl(i) if i.name.name == name => i
                .init
                .iter()
                .any(|s| matches!(&s.kind, telos_syntax::ast::StmtKind::Let { mutable: true, .. })),
            _ => false,
        })
    }

    /// Report each `given` of an implementation with `mut` state whose body forks
    /// tasks that perform its effect (§9.2: the handler is not shared across tasks).
    pub(super) fn report_shared_installs(&mut self) {
        for (inner, effect, name, span) in std::mem::take(&mut self.shared_installs) {
            if self.store.reqs.raw(inner).contains(&format!("{FORKED}{effect}")) {
                let message = format!(
                    "{name} keeps `mut` state, but tasks forked inside this `given` perform {effect} and would share it; install it inside each child or serve it with an actor (§9.2, §9.4)"
                );
                self.error(codes::CAPTURE, message, span);
            }
        }
    }

    /// Report the bounds exceeded so far (§5: a declared row bounds the inferred one).
    pub(super) fn report_violations(&mut self) {
        for v in self.store.reqs.take_violations() {
            // A captured cell: report where the closure captures it (§5.2).
            if let Some(site) = self.cell_sites.get(&v.name)
                && let Some(captured) = site.captured
            {
                let message = format!(
                    "This closure captures `{}`, a `mut` declared outside it, so calling it requires Heap (§5.2), outside the declared requirements of {}",
                    site.name,
                    match v.origin.owner.as_str() {
                        o @ ("callable type" | "closure") => format!("the {o}"),
                        o => o.replacen("This ", "this ", 1),
                    },
                );
                self.error(codes::REQUIREMENTS, message, captured);
                continue;
            }
            let message = if v.origin.owner.starts_with("Argument ") {
                format!(
                    "{} requires {}, outside the requirements its parameter's callable type declares",
                    v.origin.owner, v.effect
                )
            } else {
                format!(
                    "{} requires {} outside its declared requirements",
                    v.origin.owner, v.effect
                )
            };
            self.error(codes::REQUIREMENTS, message, v.origin.span);
        }
    }

    /// A row for a closure: bounded by its `requires` clause, if written.
    pub(super) fn closure_row(
        &mut self,
        requires: Option<&telos_syntax::ast::Requires>,
        span: Span,
    ) -> ReqId {
        // The type arguments it writes (`requires Default<Int>`) are the closure's
        // keys (spec §5.6.1): resolved into `effect_args_here` like a declaration's.
        if let Some(r) = requires {
            self.at_site(span, |this| this.written_effects(r, &mut Vec::new()));
        }
        self.declared_row(requires, "closure".to_owned(), span)
    }
}
