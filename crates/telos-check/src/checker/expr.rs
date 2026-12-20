//! Statements and expressions.

use telos_core::Span;
use telos_syntax::ast::{
    Arg, BinaryOp, Block, Else, Expr, ExprKind, Ident, If, InterpPart, Lambda, Loop, LoopKind,
    Match, MatchArm, Pattern, PatternKind, Stmt, StmtKind, TRAVERSAL_SOURCE, TRAVERSAL_STATE,
    Traversal, TypeKind, With,
};

use super::body::BoundaryOpts;
use super::coverage::{self, format_pattern};
use super::{Checker, Deferred, DeferredSetup, Global, LoopCtx, Omit, SiteKind, Tail, TailSite};
use crate::codes;
use crate::report::{Insertion, Target, Wrap};
use crate::requirements::Origin;
use crate::types::{ConfigTy, RowId, Ty, ViewTy};

fn dotted(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Var(n) => n.starts_with('.'),
        ExprKind::Call { callee, .. } => dotted(callee),
        _ => false,
    }
}

impl Checker<'_> {
    // --- statements and blocks ------------------------------------------------------------------

    /// A block. In tail position its final expression is a tail of the current
    /// destination, and the returned type is not meaningful.
    pub(super) fn block(&mut self, block: &Block, tail: bool) -> Ty {
        let mut hint = self.context.take();
        self.scope.push();
        let mut result = Ty::Unit;
        let mut diverged = false;
        let last = block.stmts.len().saturating_sub(1);
        for (i, stmt) in block.stmts.iter().enumerate() {
            let is_last = i == last;
            // A final expression after a statement that diverges is still the
            // body's normal result, which must agree with the other tails (§7.1).
            if is_last && tail {
                match &stmt.kind {
                    StmtKind::Expr(e) => {
                        self.tail(e);
                        result = Ty::Never;
                    }
                    _ => {
                        result = self.stmt(stmt, false);
                        self.push_tail(stmt.span, result.clone());
                    }
                }
                continue;
            }
            if is_last && matches!(stmt.kind, StmtKind::Expr(_)) {
                self.context = hint.take();
            }
            result = self.stmt(stmt, !is_last);
            if matches!(self.store.prune(&result), Ty::Never) {
                diverged = true;
            }
        }
        if block.stmts.is_empty() && tail {
            self.push_tail(block.span, Ty::Unit);
        }
        self.scope.pop();
        if diverged { Ty::Never } else { result }
    }

    fn push_tail(&mut self, span: Span, ty: Ty) {
        if let Some(b) = self.boundaries.last_mut() {
            b.tails.push(Tail {
                span,
                ty,
                sites: self.tail_sites.clone(),
                equations: self.store.in_force(),
            });
        }
    }

    /// An expression in return position (§8.3.2): blocks and the arms of paired conditionals and
    /// `match` pass it on; anything else is a tail.
    pub(super) fn tail(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Block(b) => {
                self.block(b, true);
            }
            ExprKind::With(w) if matches!(&w.implementation.kind, ExprKind::Provision(xs) if xs.is_empty()) =>
            {
                self.provision_plans.insert(
                    w.implementation.span,
                    crate::provisions::Plan { order: Vec::new(), effects: Vec::new() },
                );
                self.tail(&w.body);
            }
            ExprKind::If(i) if i.otherwise.is_some() => {
                self.if_(i, true, None);
            }
            ExprKind::Match(m) => {
                self.match_(m, e.span, true, None);
            }
            _ => {
                self.context = self.boundaries.last().and_then(|b| b.expected.clone());
                let t = self.expr(e);
                self.push_tail(e.span, t);
            }
        }
    }

    /// Conditional construction can hide a result under any number of options.
    pub(super) fn discards_result(&mut self, ty: &Ty) -> bool {
        let mut t = self.store.prune(ty);
        while let Ty::Option(inner) = t {
            t = self.store.prune(&inner);
        }
        matches!(t, Ty::Result(..))
    }

    /// One statement; returns its value type (`()` for bindings, `Never` when it cannot
    /// complete). `discarded` statements must not drop a `Result` (§8.2).
    pub(super) fn stmt(&mut self, stmt: &Stmt, discarded: bool) -> Ty {
        match &stmt.kind {
            StmtKind::Let { name, mutable, ty, init } => {
                // An immutable binding follows a function value's generic requirements to
                // its calls (spec §5.6.1); a cell could be reassigned.
                let declared = ty.as_ref().map(|ty| self.at_site(stmt.span, |c| c.resolve(ty)));
                // Use an explicit packed item type before the first element fixes the answer.
                self.context = declared.clone();
                let (mut t, needs) = match (&init.kind, &declared) {
                    (ExprKind::List(items), Some(Ty::List(item)))
                        if matches!(**item, Ty::Packed(_)) =>
                    {
                        self.context = None;
                        (self.list(items, (**item).clone(), Some((**item).clone())), None)
                    }
                    _ if *mutable || matches!(declared, Some(Ty::Fn(..))) => {
                        (self.expr(init), None)
                    }
                    (ExprKind::Var(n), _)
                        if self.scope.lookup(n).is_none() && self.members.rows.contains(n) =>
                    {
                        self.members.rows.callback = Some(init.span);
                        let value = self.consumed(init);
                        self.members.rows.callback = None;
                        if let Ty::Fn(_, _, q) = &value.0 {
                            self.row_call(n, init.span, init.anchor(), *q);
                        }
                        value
                    }
                    _ => self.consumed(init),
                };
                if let Some(declared) = declared {
                    let context = if name.name.starts_with("#binding") {
                        "The annotated pattern".to_string()
                    } else {
                        format!("let {}", name.name)
                    };
                    self.flow(codes::TYPE_MISMATCH, init.anchor(), &context, &t, &declared);
                    if !matches!(self.store.prune(&t), Ty::Never) {
                        t = declared;
                    }
                }
                let never = matches!(self.store.prune(&t), Ty::Never);
                if *mutable {
                    self.define_cell(&name.name, t);
                } else if let ExprKind::Incoming { effect, slot } = &init.kind {
                    let instance = self
                        .site_env
                        .declared
                        .iter()
                        .filter(|(n, _)| n == &effect.name)
                        .nth(*slot)
                        .map(|(_, args)| args.clone());
                    if !self.effects.contains_key(&effect.name) {
                        self.error(
                            codes::REQUIREMENTS,
                            "A named requirement must select a concrete interface",
                            effect.span,
                        );
                    }
                    self.scope.bind(
                        &name.name,
                        super::Binding {
                            ty: t,
                            mutable: false,
                            cell: None,
                            depth: self.scope.depth,
                            needs: None,
                            instance,
                        },
                    );
                } else {
                    self.define_value(&name.name, t, needs.map(|v| v.needs));
                }
                if never { Ty::Never } else { Ty::Unit }
            }
            StmtKind::Assign { name, value } => {
                self.context = self.scope.lookup(&name.name).map(|cell| cell.ty.clone());
                let t = self.expr(value);
                match self.scope.lookup(&name.name).cloned() {
                    None => {
                        let global = self.globals.contains_key(&name.name)
                            || self.decls.contains_key(&name.name);
                        if global {
                            let message =
                                format!("Cannot assign to immutable binding {}", name.name);
                            self.error(codes::IMMUTABLE_ASSIGN, message, stmt.span);
                        } else {
                            self.error(
                                codes::UNKNOWN_NAME,
                                format!("Unknown variable {}", name.name),
                                stmt.span,
                            );
                        }
                    }
                    Some(cell) if !cell.mutable => {
                        let message = format!("Cannot assign to immutable binding {}", name.name);
                        self.error(codes::IMMUTABLE_ASSIGN, message, stmt.span);
                    }
                    Some(cell) => {
                        self.touch(&cell, name.span);
                        self.escape(&t, Some(cell.depth));
                        let context = format!("Assignment to {}", name.name);
                        self.flow(codes::TYPE_MISMATCH, stmt.span, &context, &t, &cell.ty);
                    }
                }
                if matches!(self.store.prune(&t), Ty::Never) { Ty::Never } else { Ty::Unit }
            }
            StmtKind::LetPattern { pattern, init } => self.let_pattern(pattern, init, stmt.span),
            StmtKind::SetField { root, path, value } => {
                self.set_field(root, path, value, stmt.span)
            }
            StmtKind::Expr(e) => {
                let t = self.expr(e);
                if discarded && self.discards_result(&t) {
                    let message = format!(
                        "This {} is discarded; handle it, propagate it with !, or write let _ = ... (§8.2)",
                        self.fmt(&t)
                    );
                    self.error(codes::UNUSED_RESULT, message, stmt.span);
                }
                t
            }
        }
    }

    // --- failures ---------------------------------------------------------------------------------

    /// Record a failure at the nearest boundary (§8.1).
    fn fail(&mut self, row: RowId, span: Span) {
        // A block `catch` inside the current boundary receives it first (§8.4).
        if let Some(&(depth, target)) = self.catches.last()
            && depth == self.boundaries.len()
        {
            let r = self.store.flow_row(row, target);
            self.check(codes::UNDECLARED_ERROR, span, "This failure", r);
            return;
        }
        let Some(b) = self.boundaries.last_mut() else { return };
        b.fallible = true;
        if let Some(dynamic) = b.dynamic.clone() {
            if !b.reported_dynamic {
                b.reported_dynamic = true;
                self.incomplete(dynamic, span);
            }
            return;
        }
        if let Some(no_layer) = b.no_layer.clone() {
            let message = format!("{no_layer} (fails with {})", self.store.format_row(row));
            self.error(codes::NO_ERROR_LAYER, message, span);
            return;
        }
        let target = b.row;
        let r = self.store.flow_row(row, target);
        self.check(codes::UNDECLARED_ERROR, span, "This failure", r);
    }

    /// An error occurrence in ordinary position raises it (§8.1): type `Never`.
    fn raise_if_error(&mut self, t: Ty, span: Span, capture: bool) -> Ty {
        match self.store.prune(&t) {
            Ty::Error(row) if !capture => {
                self.fail(row, span);
                Ty::Never
            }
            _ => t,
        }
    }

    // --- expressions --------------------------------------------------------------------------------

    pub(super) fn expr(&mut self, e: &Expr) -> Ty {
        self.expr_in(e, false)
    }

    /// A projected callable gets its slots from its type. A value entering
    /// storage gets a distinct occurrence at which to adapt its slot order.
    fn expr_in(&mut self, e: &Expr, capture: bool) -> Ty {
        let consuming = std::mem::take(&mut self.consuming);
        let t = self.expr_kind(e, capture);
        if self.value_needs.is_none()
            && let Ty::Fn(_, _, q) = self.store.prune(&t)
            && self.store.reqs.layout(q).is_some()
        {
            self.value_needs = Some(super::canonical::ValueNeeds {
                needs: super::canonical::Needs::Stored(q),
                span: e.anchor(),
            });
        }
        if !consuming && let Some(value) = self.value_needs.take() {
            return self.store_value(t, value);
        }
        t
    }

    /// Check `e` where its function value's generic requirements are followed: they
    /// are returned directly to the caller.
    pub(super) fn consumed(&mut self, e: &Expr) -> (Ty, Option<super::canonical::ValueNeeds>) {
        self.consuming = true;
        let t = self.expr(e);
        self.consuming = false;
        (t, self.value_needs.take())
    }

    fn expr_kind(&mut self, e: &Expr, capture: bool) -> Ty {
        // Consume the hint once. Only explicit child positions inherit it.
        let hint = self.context.take().map(|t| self.store.prune(&t));
        // Only an expected description can select an operation. Never
        // search the ambient requirements for an implicit invocation.
        if let Some(Ty::Packed(f) | Ty::Request(f, _)) = &hint
            && let Ty::Interface(owner, _) = self.store.prune(f)
            && let Some(operand) = super::members::request_operand(e, &owner)
        {
            self.members.requests.insert(e.span, owner);
            return self.request(&operand, e.anchor(), true);
        }
        match &e.kind {
            ExprKind::Int(_) => Ty::Int,
            ExprKind::Str(_) => Ty::Str,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Unit => Ty::Unit,
            ExprKind::Tuple(items) => {
                let items: Vec<Ty> = items.iter().map(|i| self.expr(i)).collect();
                if items.iter().any(|t| matches!(self.store.prune(t), Ty::Never)) {
                    Ty::Never
                } else {
                    Ty::tuple(items)
                }
            }
            ExprKind::Var(name) => {
                if let Some(label) = name.strip_prefix('.') {
                    return self.contextual(label, hint, e.span);
                }
                let t = self.var(name, e.span);
                self.raise_if_error(t, e.span, capture)
            }
            ExprKind::Block(b) => {
                self.context = hint;
                self.block(b, false)
            }
            ExprKind::Lambda(l) => self.lambda(l, e.span),
            ExprKind::If(i) => self.if_(i, false, hint),
            ExprKind::Negate(x) => {
                let t = self.expr(x);
                let num =
                    if matches!(self.store.prune(&t), Ty::Float) { Ty::Float } else { Ty::Int };
                self.flow(codes::TYPE_MISMATCH, e.anchor(), "Negation", &t, &num);
                num
            }
            ExprKind::Binary { op, left, right, .. } => self.binary(*op, left, right, e.anchor()),
            ExprKind::Member { object, name } => self.member(object, &name.name, e.anchor()),
            ExprKind::TypePath(..) => {
                self.error(codes::UNKNOWN_TYPE, "A type path must select a constructor", e.span);
                Ty::Unknown
            }
            ExprKind::Request(operand, path) => {
                let at = e.anchor();
                let result = self.request(operand, at, path.is_some());
                if let Some(t) = path {
                    let target = self.resolve(t);
                    match (&result, &target) {
                        (Ty::Request(actual, _), Ty::Packed(expected)) => {
                            self.unify(
                                codes::TYPE_MISMATCH,
                                at,
                                "Request interface",
                                actual,
                                expected,
                            );
                        }
                        _ => {
                            self.unify(
                                codes::TYPE_MISMATCH,
                                at,
                                "Request constructor",
                                &result,
                                &target,
                            );
                        }
                    }
                }
                result
            }
            // Added by the elaboration after checking.
            ExprKind::Evidence(_) => Ty::Unknown,
            ExprKind::Incoming { effect, .. } => Ty::Live(effect.name.clone()),
            // `lift` replaced every implementation expression before checking.
            ExprKind::Impl(d) => {
                self.error(
                    codes::HANDLER,
                    "This implementation expression could not be lifted to a declaration",
                    d.span,
                );
                Ty::Unknown
            }
            ExprKind::Propagate { operand, .. } => self.propagate(operand, e.anchor()),
            ExprKind::Forward { operand, .. } => self.forward(operand, e.anchor()),
            ExprKind::Call { callee, args, .. } => {
                self.extend_site(e.anchor(), e.span);
                self.call(callee, args, e.anchor(), capture, hint)
            }
            ExprKind::Index { object, index, open } => self.index(object, index, *open),
            ExprKind::With(w) => self.with(w, e.span),
            ExprKind::Provision(_) => Ty::Unknown, // checked by with()
            ExprKind::Match(m) => self.match_(m, e.span, false, hint),
            ExprKind::Catch { operand, arms, .. } => self.catch(operand, arms, e.span),
            ExprKind::CausedBy { error, cause, .. } => {
                let t = self.caused_by(error, cause);
                self.raise_if_error(t, e.anchor(), capture)
            }
            ExprKind::Record(entries) => self.record(entries, e.anchor(), hint),
            ExprKind::Absent { operand, .. } => self.absent(operand, e.span, e.anchor()),
            ExprKind::OptionalMember { object, name, .. } => {
                self.optional_member(object, &name.name, e.anchor())
            }
            ExprKind::Coalesce { value, fallback, .. } => {
                self.coalesce(value, fallback, e.anchor())
            }
            ExprKind::Float(_) => Ty::Float,
            ExprKind::Interp(parts) => self.interp(parts),
            ExprKind::List(items) => {
                let item = self.store.fresh();
                let expected = if let Some(Ty::List(t)) = hint { Some(*t) } else { None };
                self.list(items, item, expected)
            }
            ExprKind::Loop(l) => self.loop_(l),
            ExprKind::Break(value) => self.break_(value.as_deref(), e.span),
            ExprKind::Continue => {
                if self.loops.is_empty() {
                    self.error(codes::CONTROL, "continue outside a loop", e.span);
                }
                Ty::Never
            }
            ExprKind::Return(value) => self.return_(value.as_deref(), e.span),
        }
    }

    // --- control transfers, loops, lists and interpolation ------------------------------------------

    /// `"... {path} ..."` (provisional: audit decision P7): each part displays an `Int`,
    /// `Float`, `String` or `Bool`.
    fn interp(&mut self, parts: &[InterpPart]) -> Ty {
        let mut never = false;
        for part in parts {
            let InterpPart::Expr(e) = part else { continue };
            let t = self.expr(e);
            match self.store.prune(&t) {
                Ty::Int | Ty::Float | Ty::Str | Ty::Bool | Ty::Unknown => {}
                Ty::Never => never = true,
                Ty::Var(_) => self.incomplete(
                    "This interpolated value has a generic type; that it displays is not checked",
                    e.anchor(),
                ),
                other => {
                    let message = format!(
                        "Cannot interpolate {}; only Int, Float, String and Bool display",
                        self.fmt(&other)
                    );
                    self.error(codes::TYPE_MISMATCH, message, e.anchor());
                }
            }
        }
        if never { Ty::Never } else { Ty::Str }
    }

    /// `[a, b, ...]`: every item has the list's item type.
    fn list(&mut self, items: &[Expr], item: Ty, expected: Option<Ty>) -> Ty {
        let mut never = false;
        for i in items {
            self.context = expected.clone().or_else(|| Some(item.clone()));
            let t = self.expr(i);
            never |= matches!(self.store.prune(&t), Ty::Never);
            self.flow(codes::TYPE_MISMATCH, i.anchor(), "List item", &t, &item);
        }
        if never { Ty::Never } else { Ty::list(item) }
    }

    /// `object[index]` (§5.3.1): `object` is a `List<T>`, `index` an `Int`; yields `T`.
    fn index(&mut self, object: &Expr, index: &Expr, open: Span) -> Ty {
        let o = self.expr(object);
        let i = self.expr(index);
        let never = [&o, &i].iter().any(|t| matches!(self.store.prune(t), Ty::Never));
        let item = self.store.fresh();
        self.flow(codes::TYPE_MISMATCH, open, "Indexing", &o, &Ty::list(item.clone()));
        self.flow(codes::TYPE_MISMATCH, index.anchor(), "Index", &i, &Ty::Int);
        if never { Ty::Never } else { item }
    }

    /// `loop`, `while` or `for` (§2.2). A `loop` has the type of its breaks (`Never`
    /// without one); `while` and `for` complete with `()`.
    fn loop_(&mut self, l: &Loop) -> Ty {
        self.scope.push();
        match &l.kind {
            LoopKind::Loop => {}
            LoopKind::While(cond) => {
                let t = self.expr(cond);
                self.flow(codes::TYPE_MISMATCH, cond.anchor(), "while condition", &t, &Ty::Bool);
            }
            LoopKind::For { binder, items, traversal } => {
                let t = self.expr(items);
                let item = self.for_item(items, &t, traversal.as_deref());
                self.loop_binder(binder, item);
            }
        }
        let carries_value = matches!(l.kind, LoopKind::Loop);
        self.loops.push(LoopCtx { carries_value, ty: Ty::Never });
        let body = self.block(&l.body, false);
        if self.discards_result(&body) {
            let message = format!(
                "This {} is discarded at the end of the loop body; handle it, propagate it with !, or write let _ = ... (§8.2)",
                self.fmt(&body)
            );
            self.error(codes::UNUSED_RESULT, message, l.body.span);
        }
        let ctx = self.loops.pop().expect("the loop was pushed");
        self.scope.pop();
        if carries_value { ctx.ty } else { Ty::Unit }
    }

    /// The type of the items `for` binds from a source of type `t` (spec §2.2). The
    /// loop's traversal requests are checked as ordinary requests of `Iterate`, in the
    /// environment outside the body: their one resolution site (at the `for` keyword)
    /// selects the evidence, which improves the item type when it is certain now and
    /// is exported from an inferred function otherwise (iteration design D.4).
    fn for_item(&mut self, items: &Expr, t: &Ty, traversal: Option<&Traversal>) -> Ty {
        let pruned = self.store.prune(t);
        // Without a traversal, the items of a list, a range or a view.
        let known = match &pruned {
            Ty::List(item) => Some((**item).clone()),
            Ty::Range => Some(Ty::Int),
            Ty::View(view) => Some(view.item()),
            _ => None,
        };
        match (&pruned, traversal) {
            (Ty::Never | Ty::Unknown, _) => Ty::Unknown,
            (Ty::Str, _) => {
                let message = "for cannot traverse a String: it could mean bytes, Unicode scalar values or grapheme clusters. Write String.scalars(text) for its scalar values";
                self.error(codes::TYPE_MISMATCH, message, items.anchor());
                Ty::Unknown
            }
            (_, Some(traversal)) => {
                self.traversal_sources.insert(traversal.anchor, items.span);
                self.extend_site(traversal.anchor, items.span);
                self.scope.define(TRAVERSAL_SOURCE, t.clone(), false);
                let state = self.expr(&traversal.start);
                self.scope.define(TRAVERSAL_STATE, state.clone(), false);
                let step = self.expr(&traversal.next);
                // The evidence decides the item type, even for a list: a declared
                // `requires Iterate<List<Int>>` answers its own `Item`.
                let item = self.store.fresh();
                let expected = Ty::option(Ty::Tuple(vec![item.clone(), state]));
                self.flow(codes::TYPE_MISMATCH, traversal.anchor, "for", &step, &expected);
                item
            }
            (_, None) => known.unwrap_or_else(|| {
                // Unelaborated: only the built-in traversals.
                let item = self.store.fresh();
                let list = Ty::list(item.clone());
                self.flow(codes::TYPE_MISMATCH, items.anchor(), "for", t, &list);
                item
            }),
        }
    }

    /// `break` or `break value`: leaves the innermost loop of this function.
    fn break_(&mut self, value: Option<&Expr>, span: Span) -> Ty {
        let typed = value.map(|v| (self.expr(v), v.anchor()));
        let Some(ctx) = self.loops.last() else {
            self.error(codes::CONTROL, "break outside a loop", span);
            return Ty::Never;
        };
        if let Some((_, at)) = typed
            && !ctx.carries_value
        {
            self.error(
                codes::CONTROL,
                "Only loop can break with a value; while and for complete with ()",
                at,
            );
            return Ty::Never;
        }
        let (t, at) = typed.unwrap_or((Ty::Unit, span));
        let joined = self.store.join(&ctx.ty.clone(), &t);
        match joined {
            Ok(j) => {
                if let Some(ctx) = self.loops.last_mut() {
                    ctx.ty = j;
                }
            }
            Err(m) => {
                let context = "This break disagrees with the loop's earlier breaks";
                self.check(codes::TYPE_MISMATCH, at, context, Err(m));
            }
        }
        Ty::Never
    }

    /// `return` or `return value`: completes the innermost function or closure like a
    /// tail of its body (§2.2, §8.3.2).
    fn return_(&mut self, value: Option<&Expr>, span: Span) -> Ty {
        let t = value.map_or(Ty::Unit, |v| {
            self.context = self.boundaries.last().and_then(|b| b.expected.clone());
            self.expr(v)
        });
        let at = value.map_or(span, |v| v.span);
        match self.boundaries.last_mut() {
            Some(b) if b.returns => {
                b.tails.push(Tail {
                    span: at,
                    ty: t,
                    sites: Vec::new(),
                    equations: self.store.in_force(),
                });
            }
            _ => self.error(codes::CONTROL, "return outside a function", span),
        }
        Ty::Never
    }

    fn var(&mut self, name: &str, span: Span) -> Ty {
        if let Some(local) = self.scope.lookup(name).cloned() {
            self.touch(&local, span);
            if let Some(needs) = local.needs {
                self.value_needs = Some(super::canonical::ValueNeeds { needs, span });
            }
            return local.ty;
        }
        if let Some(scheme) = self.globals.get(name).cloned() {
            if !self.want_callee_args
                && self.members.rows.callback != Some(span)
                && self.members.rows.contains(name)
            {
                self.error(codes::PATTERN, "Call a member-polymorphic function directly", span);
            }
            if !self.want_callee_args
                && matches!(&scheme.ty, Ty::Fn(params,..) if params.iter().any(super::canonical::has_label))
            {
                self.error(
                    codes::RECORD,
                    "Call a label-polymorphic function directly to determine its field",
                    span,
                );
            }
            if self.full_rows.contains_key(name) && !self.direct_callee {
                let message = format!(
                    "{name} spreads a full row in its result; this prototype passes the row's evidence only to direct calls, so it cannot be used as a value"
                );
                self.error(codes::TYPE_MISMATCH, message, span);
            }
            if std::mem::take(&mut self.want_callee_args) {
                if let Some((sig, tracked, params)) = self.instantiate_tracked(name) {
                    self.callee_req_args = Some(tracked);
                    self.callee_param_needs = params;
                    return sig;
                }
            } else if let Some((sig, tracked, _)) = self.instantiate_tracked(name) {
                // Its generic requirements go with the value.
                let needs = self.generic_needs(tracked);
                if !needs.is_empty() {
                    let needs = super::canonical::Needs::Fixed(needs);
                    self.value_needs = Some(super::canonical::ValueNeeds { needs, span });
                }
                return sig;
            }
            return self.store.instantiate(&scheme);
        }
        match self.decls.get(name).copied() {
            Some(Global::Effect(_)) => return Ty::Effect(name.to_owned()),
            Some(Global::Error(_)) => {
                let fields = self.errors.get(name).cloned().unwrap_or_default();
                let occurrence = Ty::Error(self.store.row([name.to_owned()], false));
                return if fields.is_empty() {
                    occurrence
                } else {
                    self.store.pure_fn(fields, occurrence)
                };
            }
            Some(Global::ErrorSet(_)) => {
                let message = format!(
                    "{name} is a named error set, a type; it cannot be constructed or raised (§8.5)"
                );
                self.error(codes::ERROR_TYPE_POSITION, message, span);
                return Ty::Unknown;
            }
            Some(Global::Checked(_)) => {
                // Groups follow dependencies, so this does not happen for mentioned names.
                self.incomplete(format!("{name} is used before its type is known"), span);
                return Ty::Unknown;
            }
            None => {}
        }
        match name {
            "Ok" => {
                let ok = self.store.fresh();
                let row = self.store.open_row();
                self.store.pure_fn(vec![ok.clone()], Ty::result(ok, row))
            }
            "Err" => {
                let row = self.store.open_row();
                let ok = self.store.fresh();
                self.store.pure_fn(vec![Ty::Error(row)], Ty::result(ok, row))
            }
            "Some" => {
                let item = self.store.fresh();
                self.store.pure_fn(vec![item.clone()], Ty::option(item))
            }
            "None" => Ty::option(self.store.fresh()),
            // Provisional (§9.5): a duration in whole seconds of the host's time.
            "seconds" => self.store.pure_fn(vec![Ty::Int], Ty::Int),
            "actor" => {
                let message = "actor must be called directly: actor(implementation, fn { ... })";
                self.error(codes::NOT_CALLABLE, message, span);
                Ty::Unknown
            }
            "bracket" => {
                let message = "bracket must be called directly: bracket(acquire, release, use)";
                self.error(codes::NOT_CALLABLE, message, span);
                Ty::Unknown
            }
            "boundary" => {
                // fn(fn(fn(T) -> Never) -> T) -> T: the callback's requirements are
                // the call's (provisional: audit decision P6).
                let t = self.store.fresh();
                let exit = self.store.pure_fn(vec![t.clone()], Ty::Never);
                let req = self.store.req();
                let body = Ty::func(vec![exit], t.clone(), req);
                Ty::func(vec![body], t, req)
            }
            _ => {
                if let Some(t) = self.union_ctor(None, name, span) {
                    return t;
                }
                self.error(codes::UNKNOWN_NAME, format!("Unknown name {name}"), span);
                Ty::Unknown
            }
        }
    }

    fn lambda(&mut self, l: &Lambda, span: Span) -> Ty {
        let hint = self.lambda_hint.take().map(|h| self.store.prune(&h));
        let output = match &hint {
            Some(Ty::Fn(_, ty, _)) => Some(*ty.clone()),
            _ => None,
        };
        let mut unit_context = false;
        let params = self.at_site(span, |c| c.param_types(&l.params));
        if let Some(Ty::Fn(expected, result, _)) = hint
            && expected.len() == params.len()
        {
            unit_context = matches!(self.store.prune(&result), Ty::Unit);
            for ((p, ty), e) in l.params.iter().zip(&params).zip(&expected) {
                if p.ty.is_none() {
                    self.unify(codes::TYPE_MISMATCH, p.name.span, "", ty, e);
                }
            }
        }
        let param_needs = std::mem::take(&mut self.param_needs_here);
        let mark = self.effect_args_here.len();
        let req = self.closure_row(l.requires.as_ref(), span);
        // The instances its own `requires` clause writes are the keys of its requests
        // of those effects; the enclosing declaration's apply to the others.
        let written = self.effect_args_here.split_off(mark);
        let outer_args = self.effect_args_here.clone();
        let outer_rest = outer_args.iter().filter(|(e, _)| !written.iter().any(|(w, _)| w == e));
        self.effect_args_here = written.iter().cloned().chain(outer_rest.cloned()).collect();
        // A closure runs where it is called: the installations around it here are not
        // its evidence (§5.6.1). What it leaves unresolved, its callers supply.
        let closure = self.new_closure();
        let declared = super::canonical::requirements(l.requires.as_ref(), &written);
        self.closures[closure] = declared
            .iter()
            .filter(|(e, _)| self.generic_effect(e))
            .map(|(e, a)| (e.clone(), a.clone(), span))
            .collect();
        let saved_env = std::mem::replace(
            &mut self.site_env,
            super::canonical::SiteEnv {
                kind: super::canonical::BodyKind::Closure,
                written: l.requires.as_ref().is_some_and(|r| r.effects.is_some()),
                declared,
                entry: Some(l.body.span),
                closure: Some(closure),
                ..Default::default()
            },
        );
        self.scope.push();
        self.scope.depth += 1;
        self.push_req_frame(req);
        for (i, (p, ty)) in l.params.iter().zip(&params).enumerate() {
            let needs = param_needs.get(i).cloned().flatten();
            self.define_value(&p.name.name, ty.clone(), needs.map(super::canonical::Needs::Fixed));
        }
        let declared = l
            .ret
            .as_ref()
            .map(|t| self.at_site(span, |c| c.resolve(t)))
            .or_else(|| unit_context.then_some(Ty::Unit));
        let opts = self.fn_boundary_opts("This closure", declared.as_ref());
        self.push_boundary(BoundaryOpts { returns: true, ..opts });
        self.boundaries.last_mut().expect("just pushed a return boundary").expected =
            declared.clone().or(output);
        // A transfer does not cross a function (§2.2).
        let loops = std::mem::take(&mut self.loops);
        self.block(&l.body, true);
        self.loops = loops;
        let boundary = self.pop_boundary();
        let ret = self.complete(
            boundary,
            declared.as_ref(),
            "This closure",
            Target::Value,
            Some(l.body.span),
        );
        self.pop_req_frame(std::slice::from_ref(&ret));
        self.site_env = saved_env;
        self.effect_args_here = outer_args;
        self.scope.depth -= 1;
        self.scope.pop();
        let needs = super::canonical::Needs::Closure(closure);
        self.value_needs = Some(super::canonical::ValueNeeds { needs, span });
        Ty::func(params, ret, req)
    }

    fn if_(&mut self, i: &If, tail: bool, hint: Option<Ty>) -> Ty {
        let cond = self.expr(&i.cond);
        self.flow(codes::TYPE_MISMATCH, i.cond.anchor(), "conditional predicate", &cond, &Ty::Bool);
        let Some(otherwise) = &i.otherwise else {
            if let Some(Ty::Option(t)) = hint {
                self.context = Some(*t);
            }
            let value = self.block(&i.then, false);
            return Ty::option(value);
        };
        if tail {
            self.tail_sites.push(TailSite { key: i.span, at: i.span, kind: SiteKind::If });
            self.block(&i.then, true);
            match otherwise {
                Else::Block(b) => {
                    self.block(b, true);
                }
                Else::If(inner) if inner.otherwise.is_some() => {
                    self.if_(inner, true, None);
                }
                Else::If(inner) => {
                    let t = self.if_(inner, false, None);
                    self.push_tail(inner.span, t);
                }
            }
            self.tail_sites.pop();
            return Ty::Never;
        }
        self.context = hint.clone();
        let then = self.block(&i.then, false);
        let other = match otherwise {
            Else::Block(b) => {
                self.context = hint;
                self.block(b, false)
            }
            Else::If(inner) => self.if_(inner, false, hint),
        };
        match self.store.join(&then, &other) {
            Ok(t) => t,
            Err(m) => {
                self.check(
                    codes::TYPE_MISMATCH,
                    i.span,
                    "The conditional branches disagree",
                    Err(m),
                );
                Ty::Unknown
            }
        }
    }

    fn binary(&mut self, op: BinaryOp, left: &Expr, right: &Expr, at: Span) -> Ty {
        let comparison = matches!(op, BinaryOp::Eq | BinaryOp::NotEq);
        let (l, r) = if comparison && dotted(left) {
            let r = self.expr(right);
            self.context = Some(r.clone());
            (self.expr(left), r)
        } else {
            let l = self.expr(left);
            if comparison {
                self.context = Some(l.clone());
            }
            (l, self.expr(right))
        };
        let sym = op.as_str();
        match op {
            BinaryOp::And | BinaryOp::Or => {
                let context = format!("{sym} operand");
                self.flow(codes::TYPE_MISMATCH, left.anchor(), &context, &l, &Ty::Bool);
                self.flow(codes::TYPE_MISMATCH, right.anchor(), &context, &r, &Ty::Bool);
                Ty::Bool
            }
            BinaryOp::Eq | BinaryOp::NotEq => {
                if matches!(self.store.prune(&l), Ty::Never)
                    || matches!(self.store.prune(&r), Ty::Never)
                {
                    return Ty::Bool;
                }
                if !self.unify(
                    codes::TYPE_MISMATCH,
                    at,
                    &format!("Cannot compare with {sym}"),
                    &l,
                    &r,
                ) {
                    return Ty::Bool;
                }
                if let Some(bad) = self.store.incomparable(&l) {
                    let message =
                        format!("{} values cannot be compared with {sym}", self.fmt(&bad));
                    self.error(codes::NOT_COMPARABLE, message, at);
                } else {
                    self.store.require_comparable(&l);
                    if self.store.contains_var(&l) {
                        self.deferred_compare.push((l, at));
                    }
                }
                Ty::Bool
            }
            BinaryOp::Range => {
                // Both bounds are Int (spec §2.3.7).
                let context = format!("{sym} bound");
                self.flow(codes::TYPE_MISMATCH, left.anchor(), &context, &l, &Ty::Int);
                self.flow(codes::TYPE_MISMATCH, right.anchor(), &context, &r, &Ty::Int);
                Ty::Range
            }
            _ => {
                // Both operands are Int, or (except for %) both Float (provisional:
                // audit decision P9). An undetermined operand defaults to Int.
                let float = op != BinaryOp::Rem
                    && [&l, &r].iter().any(|t| matches!(self.store.prune(t), Ty::Float));
                let num = if float { Ty::Float } else { Ty::Int };
                let context = format!("{sym} operand");
                self.flow(codes::TYPE_MISMATCH, left.anchor(), &context, &l, &num);
                self.flow(codes::TYPE_MISMATCH, right.anchor(), &context, &r, &num);
                if matches!(
                    op,
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem
                ) {
                    num
                } else {
                    Ty::Bool
                }
            }
        }
    }

    fn constructor_member(&mut self, t: &telos_syntax::ast::Type, name: &str, at: Span) -> Ty {
        let result = self.resolve(t);
        self.selected_constructor(result, name, at)
    }

    fn contextual(&mut self, name: &str, hint: Option<Ty>, at: Span) -> Ty {
        let result = match hint {
            Some(Ty::Fn(_, ret, _)) => self.store.prune(&ret),
            Some(t) => t,
            None => Ty::Unknown,
        };
        let owner = match &result {
            Ty::Union(n, _) => n.clone(),
            Ty::Option(_) => "Option".to_owned(),
            Ty::Result(..) => "Result".to_owned(),
            _ => {
                self.error(
                    codes::UNKNOWN_NAME,
                    format!(".{name} needs a known constructor family. Qualify it with its type"),
                    at,
                );
                return Ty::Unknown;
            }
        };
        self.members.select(at, owner, name);
        self.selected_constructor(result, name, at)
    }

    fn selected_constructor(&mut self, result: Ty, name: &str, at: Span) -> Ty {
        let fields = match (&result, name) {
            (Ty::Union(owner, args), _) => self
                .store
                .instantiate_alternatives(owner, args)
                .into_iter()
                .find(|a| a.name == name)
                .map(|a| a.fields),
            (Ty::Option(x), "Some") | (Ty::Result(x, _), "Ok") => Some(vec![*x.clone()]),
            (Ty::Option(_), "None") => Some(vec![]),
            (Ty::Result(_, row), "Err") => Some(vec![Ty::Error(*row)]),
            _ => None,
        };
        let Some(fields) = fields else {
            self.error(
                codes::UNKNOWN_NAME,
                format!("{} has no constructor {name}", self.fmt(&result)),
                at,
            );
            return Ty::Unknown;
        };
        if fields.is_empty() { result } else { self.store.pure_fn(fields, result) }
    }

    fn member(&mut self, object: &Expr, name: &str, at: Span) -> Ty {
        let op_callee = std::mem::take(&mut self.op_callee);
        // A qualified operation fixes the key before ambient evidence is
        // considered. Route it through the ordinary operation checks below.
        let explicit = if let ExprKind::TypePath(t, owner) = &object.kind {
            if let Some(Global::Effect(_)) = self.decls.get(owner)
                && let TypeKind::Name { args, .. } = &t.kind
            {
                Some((owner, self.effect_args_omitting(owner, args, t.span, Omit::Fresh)))
            } else {
                return self.constructor_member(t, name, at);
            }
        } else {
            None
        };
        if let Some(t) = self.qualified_ctor(object, name, at) {
            return t;
        }
        if matches!(&object.kind, ExprKind::Var(n) if n == "List") && self.is_prelude("List") {
            return self.list_function(name, at);
        }
        if matches!(&object.kind, ExprKind::Var(n) if n == "Range") && self.is_prelude("Range") {
            if name == "by" {
                let stepped = Ty::View(ViewTy::Stepped);
                return self.store.pure_fn(vec![Ty::Range, Ty::Int], stepped);
            }
            self.error(
                codes::UNKNOWN_NAME,
                format!("Range has no function {name}; it has Range.by(range, step)"),
                at,
            );
            return Ty::Unknown;
        }
        if matches!(&object.kind, ExprKind::Var(n) if n == "String") && self.is_prelude("String") {
            if name == "scalars" {
                return self.store.pure_fn(vec![Ty::Str], Ty::View(ViewTy::Scalars));
            }
            self.error(
                codes::UNKNOWN_NAME,
                format!("String has no function {name}; it has String.scalars(text)"),
                at,
            );
            return Ty::Unknown;
        }
        if matches!(&object.kind, ExprKind::Var(n) if n == "Effect") && self.is_prelude("Effect") {
            let message = if name == "perform" {
                "Effect.perform must be called directly with one request description".to_owned()
            } else {
                format!("Effect has no function {name}; it has Effect.perform(request)")
            };
            self.error(codes::UNKNOWN_NAME, message, at);
            return Ty::Unknown;
        }
        let o = match &explicit {
            Some((owner, _)) => Ty::Effect((*owner).clone()),
            None => self.expr(object),
        };
        let o = self.store.prune(&o);
        if let Some(t) = self.task_value_member(&o, name, at) {
            return t;
        }
        let effect = match &o {
            Ty::Effect(effect) | Ty::Live(effect) => effect.clone(),
            Ty::Never | Ty::Unknown => return o,
            Ty::Record(..) => return self.field(&o, name, at),
            Ty::Var(_) => {
                let candidates: Vec<String> = self
                    .effects
                    .values()
                    .filter(|s| s.op(name).is_some())
                    .map(|s| s.name.clone())
                    .collect();
                if candidates.is_empty() {
                    // With no candidate operation, a lowercase name selects a field.
                    if !name.starts_with(char::is_uppercase) {
                        return self.field(&o, name, at);
                    }
                    let message = format!("No effect declares an operation {name}");
                    self.error(codes::UNKNOWN_OPERATION, message, at);
                    return Ty::Unknown;
                }
                let [only] = candidates.as_slice() else {
                    // Decided at the end of the group: still undetermined there, it is
                    // ambiguous (an error); determined later, it was not checked.
                    self.deferred_receivers.push(Deferred {
                        ty: o.clone(),
                        message: format!(
                            "Cannot tell which effect's {name} this selects; annotate the receiver with its effect"
                        ),
                        at,
                    });
                    return Ty::Unknown;
                };
                let only = only.clone();
                self.unify(codes::TYPE_MISMATCH, at, "", &o, &Ty::Live(only.clone()));
                only
            }
            _ => {
                let message = format!("Cannot select .{name} from {}", self.fmt(&o));
                self.error(codes::NOT_CALLABLE, message, at);
                return Ty::Unknown;
            }
        };
        let found = match explicit {
            Some((_, args)) => self.selected_signature(&effect, &args, at),
            None => self.effect_here_args(&effect, at),
        };
        let Some((op, args)) = found.and_then(|(e, args)| Some((e.op(name).cloned()?, args)))
        else {
            self.error(codes::UNKNOWN_OPERATION, format!("{effect} has no operation {name}"), at);
            return Ty::Unknown;
        };
        // A live reference's type names its effect without the type arguments (§5.6):
        // they are known only for a `with ... as` alias. Elsewhere the request would
        // check against arguments nothing constrains.
        if !matches!(o, Ty::Effect(_)) && self.generic_effect(&effect) {
            let instance = match &object.kind {
                ExprKind::Var(n) => self.scope.lookup(n).and_then(|b| b.instance.clone()),
                _ => None,
            };
            match instance {
                Some(written) if written.len() == args.len() => {
                    for (w, a) in written.iter().zip(&args) {
                        self.unify(codes::TYPE_MISMATCH, at, "", a, w);
                    }
                }
                _ => {
                    let message = format!(
                        "This reference to the generic effect {effect} does not say which instance it is; this prototype checks {name} through a reference only on the alias a `with ... as` binds"
                    );
                    self.incomplete(message, at);
                }
            }
        }
        // Through the default route the request needs an implementation of the effect;
        // through a live reference it goes to that installation (§5).
        let ambient = matches!(o, Ty::Effect(_)).then_some(effect);
        // A request of an effect with canonical implementations finds its evidence by
        // its type arguments (§5.6.1), decided at the end of the group.
        let tracked = ambient.as_ref().is_some_and(|e| self.tracked_effect(e));
        // An operation without parameters executes when selected.
        if op.params.is_empty() {
            if let Some(effect) = &ambient {
                if tracked {
                    self.require_at(effect, args, at);
                } else {
                    self.require(effect);
                }
            }
            return op.answer;
        }
        let req = self.store.req();
        if let Some(effect) = ambient {
            if tracked && op_callee {
                self.pending_ambient = Some((effect, args));
            } else {
                // The request's instance goes with the value.
                if self.generic_effect(&effect) {
                    let needs = super::canonical::Needs::Fixed(vec![(effect.clone(), args)]);
                    self.value_needs = Some(super::canonical::ValueNeeds { needs, span: at });
                }
                self.store.reqs.add(req, [effect]);
            }
        }
        Ty::func(op.params, op.answer, req)
    }

    fn propagate(&mut self, operand: &Expr, at: Span) -> Ty {
        let t = self.expr(operand);
        match self.store.prune(&t) {
            t @ (Ty::Never | Ty::Unknown) => t,
            Ty::Var(_) => {
                let ok = self.store.fresh();
                let row = self.store.open_row();
                self.unify(codes::TYPE_MISMATCH, at, "", &t, &Ty::result(ok.clone(), row));
                self.fail(row, at);
                ok
            }
            Ty::Result(ok, row) => {
                // A statically infallible result (`Result<A, Never>`) still unwraps.
                if !(self.store.row_fixed(row) && self.store.row_names(row).is_empty()) {
                    self.fail(row, at);
                }
                *ok
            }
            other => {
                let message = format!("! expects a Result, got {}", self.fmt(&other));
                self.error(codes::PROPAGATE_NON_RESULT, message, at);
                Ty::Unknown
            }
        }
    }

    /// `operand*` (spec §5.8.2): consume the completion projection of an execution
    /// checked against the full row of the enclosing function, keeping the payload.
    /// Its transfers go to that function's return, which re-adds them as its own.
    fn forward(&mut self, operand: &Expr, at: Span) -> Ty {
        let t = self.expr(operand);
        let (payload, row) = match self.store.prune(&t) {
            t @ (Ty::Never | Ty::Unknown) => return t,
            Ty::Full(payload, row) if self.store.rigid_of(&row).is_some() => (*payload, *row),
            other => {
                let message = format!(
                    "* propagates an execution whose result spreads a full row variable (spec §5.8.2); for {} use !, ? or !?",
                    self.fmt(&other)
                );
                self.error(codes::PROPAGATE_NON_RESULT, message, at);
                return Ty::Unknown;
            }
        };
        let Some(own) = self.current_full.clone() else {
            let message = "* transfers to the enclosing function's return, whose signature spreads no full row (write -> B ..R)";
            self.error(codes::CONTROL, message, at);
            return payload;
        };
        if self.scope.depth > 0 {
            let message = "* inside a closure is not supported by this prototype; its transfers would cross the closure";
            self.error(codes::CONTROL, message, at);
            return payload;
        }
        if self.store.rigid_of(&own) != self.store.rigid_of(&row) {
            let message = format!(
                "* forwards the row {}, but the enclosing function's return spreads {}",
                self.fmt(&row),
                self.fmt(&own)
            );
            self.error(codes::TYPE_MISMATCH, message, at);
        }
        payload
    }

    /// No binding or declaration hides the prelude name `name`.
    pub(super) fn is_prelude(&self, name: &str) -> bool {
        self.scope.lookup(name).is_none()
            && !self.decls.contains_key(name)
            && !self.globals.contains_key(name)
    }

    /// `List.each` and `List.map` (provisional: audit decision P6), whose callback's
    /// requirements are the call's, and `List.filled`, `List.get` and `List.length`
    /// (§5.3.1).
    fn list_function(&mut self, name: &str, at: Span) -> Ty {
        let item = self.store.fresh();
        let req = self.store.req();
        match name {
            "each" => {
                let f = Ty::func(vec![item.clone()], Ty::Unit, req);
                Ty::func(vec![Ty::list(item), f], Ty::Unit, req)
            }
            "map" => {
                let out = self.store.fresh();
                let f = Ty::func(vec![item.clone()], out.clone(), req);
                Ty::func(vec![Ty::list(item), f], Ty::list(out), req)
            }
            // §5.3.1: both require nothing.
            "filled" => Ty::func(vec![Ty::Int, item.clone()], Ty::list(item), req),
            "get" => Ty::func(vec![Ty::list(item.clone()), Ty::Int], Ty::option(item), req),
            "length" => Ty::func(vec![Ty::list(item)], Ty::Int, req),
            _ => {
                self.error(codes::UNKNOWN_NAME, format!("List has no function {name}"), at);
                Ty::Unknown
            }
        }
    }

    /// `List.each` or `List.map` of the prelude (not a user `List`).
    fn is_list_function(&self, callee: &Expr) -> bool {
        matches!(&callee.kind, ExprKind::Member { object, .. }
            if matches!(&object.kind, ExprKind::Var(n) if n == "List"))
            && self.is_prelude("List")
    }

    fn is_effect_perform(&self, callee: &Expr) -> bool {
        matches!(&callee.kind, ExprKind::Member { object, name }
            if name.name == "perform" && matches!(&object.kind, ExprKind::Var(n) if n == "Effect"))
            && self.is_prelude("Effect")
    }

    /// `Effect<F>.Name(args)` (spec §5.9): evaluates the
    /// arguments once and builds an `Effect<F, A>` without dispatching. Only a fully
    /// supplied operation named through its effect qualifies: no explicit instance
    /// receiver, no holes, no other call. Building it requires nothing of F.
    fn request(&mut self, operand: &Expr, at: Span, explicit: bool) -> Ty {
        let (object, name, args) = match &operand.kind {
            ExprKind::Member { object, name } => (object, name, None),
            ExprKind::Call { callee, args, .. } => match &callee.kind {
                ExprKind::Member { object, name } => (object, name, Some(args)),
                _ => return self.invalid_request(at),
            },
            _ => return self.invalid_request(at),
        };
        let effect = match &object.kind {
            ExprKind::Var(n) => match self.scope.lookup(n).map(|b| self.store.prune(&b.ty)) {
                Some(Ty::Live(_)) => {
                    let message = format!("Expected an interface type, found instance {n}");
                    self.error(codes::HANDLER, message, at);
                    return Ty::Unknown;
                }
                None if matches!(self.decls.get(n), Some(Global::Effect(_))) => n.clone(),
                _ => return self.invalid_request(at),
            },
            _ => return self.invalid_request(at),
        };
        if self.is_prelude_wait(&effect)
            && telos_syntax::prelude::WAIT_COMBINATORS.contains(&name.name.as_str())
        {
            return self.wait_combinator(&name.name, args.map_or(&[][..], |a| a.as_slice()), at);
        }
        let Some((op, keys)) =
            (if explicit { self.effect_sig(&effect) } else { self.description_args(&effect, at) })
                .and_then(|(e, keys)| Some((e.op(&name.name)?.clone(), keys)))
        else {
            let message = format!("{effect} has no operation {}", name.name);
            self.error(codes::UNKNOWN_OPERATION, message, at);
            return Ty::Unknown;
        };
        let args = args.map_or(&[][..], |a| a.as_slice());
        if args.is_empty() && !op.params.is_empty() {
            let message = format!(
                "Supply every argument of {effect}.{}; it takes {}",
                op.name,
                op.params.len()
            );
            self.error(codes::ARITY, message, at);
            return Ty::Unknown;
        }
        if args.len() != op.params.len() {
            let message = format!(
                "{effect}.{} takes {} argument(s) but the constructor received {}",
                op.name,
                op.params.len(),
                args.len()
            );
            self.error(codes::ARITY, message, at);
            return Ty::Unknown;
        }
        for (arg, param) in args.iter().zip(&op.params) {
            match arg {
                Arg::Expr(a) => {
                    self.context = Some(param.clone());
                    let t = self.expr(a);
                    let context = format!("An argument of {effect}.{}", op.name);
                    self.flow(codes::TYPE_MISMATCH, a.anchor(), &context, &t, param);
                }
                Arg::Hole(span) => {
                    self.error(codes::HANDLER, "A request constructor needs every argument", *span);
                }
            }
        }
        Ty::Request(Box::new(Ty::Interface(effect, keys)), Box::new(op.answer))
    }

    fn invalid_request(&mut self, at: Span) -> Ty {
        self.error(codes::HANDLER, "Expected a request constructor Effect<F>.Name", at);
        Ty::Unknown
    }

    /// `Effect.perform(request)`: performs the stored operation under the current evidence
    /// for its effect, which it therefore requires; answers `A`.
    fn effect_perform(&mut self, args: &[Arg], at: Span) -> Ty {
        let [Arg::Expr(request)] = args else {
            self.error(codes::ARITY, "Effect.perform takes one request description", at);
            return Ty::Unknown;
        };
        let t = self.expr(request);
        match self.store.prune(&t) {
            Ty::Request(effect, answer) => {
                match self.store.prune(&effect) {
                    Ty::Interface(n, args) => {
                        self.require_at(telos_syntax::ast::row_family(&n).0, args, at)
                    }
                    Ty::Var(v) => {
                        self.require_at(telos_syntax::prelude::PERFORM_SLOT, vec![Ty::Var(v)], at)
                    }
                    _ => {}
                }
                *answer
            }
            Ty::Never | Ty::Unknown => Ty::Unknown,
            Ty::Packed(_) => {
                self.error(codes::TYPE_MISMATCH, "The answer type is hidden. Match the operation and perform its typed alias instead", request.anchor());
                Ty::Unknown
            }
            Ty::Var(_) => {
                self.incomplete(
                    "Effect.perform of a request whose effect is not known here; its requirement is not checked",
                    at,
                );
                Ty::Unknown
            }
            other => {
                let message = format!(
                    "Effect.perform expects a request description Effect<F, A>, got {}",
                    self.fmt(&other)
                );
                self.error(codes::TYPE_MISMATCH, message, request.anchor());
                Ty::Unknown
            }
        }
    }

    /// `bracket(acquire, release, use)` (provisional: audit decision P4): `acquire`
    /// gives the resource `R`, or `Result<R, E1>` when it can fail (then neither
    /// `use` nor `release` runs); `release(r)` gives `()` or `Result<(), E2>`;
    /// `use(r)` gives `B`. The call gives `B`, or a result whose error set adds `E1`
    /// and `E2` when either can fail. The callbacks' requirements are the call's.
    /// The built-in start (`#iterate_start(source) -> Int`) or step
    /// (`#iterate_step(source, state) -> (Item, Int)?`) of a standard traversal, and
    /// their reverse counterparts (`#reverse_start`, `#reverse_step`), reachable only
    /// from the standard implementations of the traversal prelude: the source is a
    /// list, a range or a traversal view, and the state an `Int`.
    fn standard_traversal(&mut self, step: bool, args: &[Arg], at: Span) -> Ty {
        let exprs: Vec<&Expr> =
            args.iter().filter_map(|a| if let Arg::Expr(x) = a { Some(x) } else { None }).collect();
        let types: Vec<Ty> = exprs.iter().map(|x| self.expr(x)).collect();
        let item = match types.first().map(|t| self.store.prune(t)) {
            Some(Ty::List(item)) => *item,
            Some(Ty::Range) => Ty::Int,
            Some(Ty::View(view)) => view.item(),
            _ => {
                self.error(codes::TYPE_MISMATCH, "not a standard traversal source", at);
                return Ty::Unknown;
            }
        };
        if let Some(state) = types.get(1) {
            self.flow(codes::TYPE_MISMATCH, at, "Traversal state", state, &Ty::Int);
        }
        if step { Ty::option(Ty::Tuple(vec![item, Ty::Int])) } else { Ty::Int }
    }

    fn bracket(&mut self, args: &[Arg], at: Span) -> Ty {
        let [Arg::Expr(acquire), Arg::Expr(release), Arg::Expr(body)] = args else {
            self.error(codes::ARITY, "bracket takes acquire, release and use, written out", at);
            for a in args {
                if let Arg::Expr(x) = a {
                    self.expr(x);
                }
            }
            return Ty::Unknown;
        };
        let req = self.store.req();
        let callback = |c: &mut Self, x: &Expr, params: Vec<Ty>, context: &str| {
            let ret = c.store.fresh();
            let expected = Ty::func(params, ret.clone(), req);
            if matches!(x.kind, ExprKind::Lambda(_)) {
                c.lambda_hint = Some(expected.clone());
            }
            let t = c.expr(x);
            c.flow(codes::TYPE_MISMATCH, x.anchor(), context, &t, &expected);
            c.store.prune(&ret)
        };
        let acquired = callback(self, acquire, vec![], "The acquire of bracket");
        let (resource, mut fails) = match acquired {
            Ty::Result(ok, row) => (*ok, vec![row]),
            Ty::Var(_) => {
                let message = "The result of bracket's acquire must be known here (a resource, or a Result when acquiring can fail); annotate it";
                self.error(codes::TYPE_MISMATCH, message, acquire.anchor());
                (Ty::Unknown, vec![])
            }
            other => (other, vec![]),
        };
        let released = callback(self, release, vec![resource.clone()], "The release of bracket");
        match released {
            Ty::Result(ok, row) => {
                self.flow(
                    codes::TYPE_MISMATCH,
                    release.anchor(),
                    "The release of bracket",
                    &ok,
                    &Ty::Unit,
                );
                fails.push(row);
            }
            Ty::Never | Ty::Unknown => {}
            other => {
                self.flow(
                    codes::TYPE_MISMATCH,
                    release.anchor(),
                    "The release of bracket",
                    &other,
                    &Ty::Unit,
                );
            }
        }
        let used = callback(self, body, vec![resource], "The use of bracket");
        self.require_row(req);
        let mut out = used;
        for row in fails {
            let ok = match self.store.prune(&out) {
                Ty::Result(ok, _) => *ok,
                other => other,
            };
            let wrapped = match self.store.prune(&out) {
                r @ Ty::Result(..) => r,
                other => Ty::result(other, self.store.open_row()),
            };
            let joined = self.store.join(&wrapped, &Ty::result(ok, row));
            match joined {
                Ok(t) => out = t,
                Err(m) => {
                    self.check(codes::TYPE_MISMATCH, at, "bracket", Err(m));
                    return Ty::Unknown;
                }
            }
        }
        out
    }

    fn is_prelude_err(&self, callee: &Expr) -> bool {
        matches!(&callee.kind, ExprKind::Var(n) if n == "Err")
            && self.scope.lookup("Err").is_none()
            && !self.decls.contains_key("Err")
    }

    /// Project a constructor hint through a callee's explicit E<M> requirement.
    /// Never bind M here: the ordinary argument and evidence checks still decide
    /// whether the call is valid. In particular, do not pick a family by case name.
    fn requirement_hint(&self, param: &mut Ty, needs: &super::canonical::Tracked) {
        let mut slot = match param {
            Ty::Fn(_, result, _) => result.as_mut(),
            other => other,
        };
        if let Ty::Option(inner) = slot {
            slot = inner;
        }
        let Ty::Var(id) = self.store.prune(slot) else { return };
        let mut family = None;
        for (effect, args) in needs {
            for (index, arg) in args.iter().enumerate() {
                if !matches!(self.store.prune(arg), Ty::Var(v) if v == id) {
                    continue;
                }
                if self.site_env.withs.iter().any(|w| w.effect == *effect) {
                    return;
                }
                for (_, written) in self.effect_args_here.iter().filter(|(e, _)| e == effect) {
                    let Some(candidate) = written.get(index) else { return };
                    if family
                        .is_some_and(|prev| !super::canonical::same(&self.store, prev, candidate))
                    {
                        return;
                    }
                    family = Some(candidate);
                }
            }
        }
        if let Some(t) = family.map(|t| self.store.prune(t))
            && matches!(t, Ty::Union(..) | Ty::Option(_) | Ty::Result(..))
        {
            *slot = t;
        }
    }

    fn call(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        at: Span,
        capture: bool,
        hint: Option<Ty>,
    ) -> Ty {
        if self.is_prelude_err(callee) {
            return self.err(args, at);
        }
        if self.is_effect_perform(callee) {
            return self.effect_perform(args, at);
        }
        match self.task_member(callee) {
            Some("scope") => return self.task_scope(args, at),
            Some("Fork") => return self.task_fork(args, at),
            _ => {}
        }
        if self.is_scope_fork(callee) {
            if let ExprKind::Member { object, .. } = &callee.kind {
                self.expr(object);
            }
            return self.task_fork(args, at);
        }
        if matches!(&callee.kind, ExprKind::Var(n) if n == "actor") && self.is_prelude("actor") {
            return self.actor(args, at);
        }
        if matches!(&callee.kind, ExprKind::Var(n) if n == "bracket") && self.is_prelude("bracket")
        {
            return self.bracket(args, at);
        }
        if let ExprKind::Var(n) = &callee.kind
            && let Some(step) = standard_native(n)
        {
            return self.standard_traversal(step, args, at);
        }
        let direct = matches!(&callee.kind, ExprKind::Var(n)
            if self.full_rows.contains_key(n.as_str()) && self.scope.lookup(n).is_none());
        self.direct_callee = direct;
        self.op_callee = matches!(callee.kind, ExprKind::Member { .. });
        self.want_callee_args =
            matches!(&callee.kind, ExprKind::Var(n) if self.scope.lookup(n).is_none());
        self.callee_param_needs.clear();
        // A called function value's generic requirements are resolved at this call.
        if dotted(callee) {
            self.context = hint.clone();
        }
        let (c, callee_needs) = self.consumed(callee);
        self.direct_callee = false;
        self.op_callee = false;
        self.want_callee_args = false;
        let ambient = self.pending_ambient.take();
        let mut tracked = self.callee_req_args.take();
        let param_needs = std::mem::take(&mut self.callee_param_needs);
        let mut closure = None;
        match callee_needs.as_ref().map(|v| &v.needs) {
            Some(super::canonical::Needs::Fixed(needs)) => tracked = Some(needs.clone()),
            Some(n) => closure = Some(n.clone()),
            None => {}
        }
        let c = self.store.prune(&c);
        if direct
            && let Ty::Fn(_, ret, _) = &c
            && let Ty::Full(_, row) = &**ret
        {
            let enclosing = self.current_full.clone();
            self.deferred_evidence.push((at, (**row).clone(), enclosing));
        }
        let holes = args.iter().filter(|a| matches!(a, Arg::Hole(_))).count();
        let mut expected = match &c {
            Ty::Fn(params, ret, _) if params.len() == args.len() => {
                let mut hints = params.clone();
                if holes == 0
                    && let Some(needs) = &tracked
                {
                    for (param, arg) in hints.iter_mut().zip(args) {
                        if matches!(arg, Arg::Expr(x) if dotted(x) || matches!(x.kind, ExprKind::Lambda(_)))
                        {
                            self.requirement_hint(param, needs);
                        }
                    }
                }
                // In map-like signatures a callback's output variable also
                // occurs in List<B>. Project the hint without constraining B.
                if let (Ty::List(b), Some(Ty::List(wanted))) = (&**ret, &hint)
                    && let Ty::Var(id) = **b
                {
                    for (param, arg) in hints.iter_mut().zip(args) {
                        if let Ty::Fn(_, out, _) = param
                            && matches!(**out,Ty::Var(v) if v==id)
                            && matches!(arg,Arg::Expr(x) if dotted(x))
                        {
                            out.clone_from(wanted);
                        }
                    }
                }
                Some(hints)
            }
            _ => None,
        };
        // A qualified or stored Err constructor captures its error just like
        // bare Err. Checking the operand as a normal expression would raise it,
        // letting Never bypass the selected Result's error-set constraint.
        let captures_error = matches!(&c, Ty::Fn(ps, ret, _)
            if matches!(ps.as_slice(), [Ty::Error(_)]) && matches!(**ret, Ty::Result(..)));
        if captures_error
            && (holes != 0
                || !matches!(
                    args,
                    [Arg::Expr(Expr { kind: ExprKind::Var(_) | ExprKind::Call { .. }, .. })]
                ))
        {
            self.error(
                codes::ERR_OPERAND,
                "Err expects a direct error construction or bound occurrence",
                at,
            );
        }
        let mut callbacks = Vec::new();
        let mut member_args = Vec::new();
        let arg_tys: Vec<Option<(Ty, Span)>> = args
            .iter()
            .enumerate()
            .map(|(i, a)| match a {
                Arg::Expr(x) => {
                    self.context = expected.as_ref().map(|ps| ps[i].clone());
                    if captures_error {
                        return Some((self.expr_in(x, true), x.anchor()));
                    }
                    if matches!(x.kind, ExprKind::Lambda(_)) {
                        self.lambda_hint = expected.as_ref().map(|ps| ps[i].clone());
                    }
                    // A parameter whose callable type declares generic instances takes
                    // a function value that needs (some of) them.
                    let declared =
                        param_needs.iter().find(|(k, _)| *k == i).map(|(_, n)| n.clone());
                    // A callback row flowing into the call can be solved
                    // once all arguments (including later ones) are known.
                    let inferred = if holes == 0 && ambient.is_none() && closure.is_none() {
                        forwarded_row(&self.store, &c, i)
                    } else {
                        None
                    };
                    // An entirely unused argument never executes its row.
                    // Only a proven unused parameter can discard evidence.
                    if inferred.is_none()
                        && declared.is_none()
                        && matches!(x.kind, ExprKind::Var(_))
                        && let ExprKind::Var(n) = &callee.kind
                        && self.scope.lookup(n).is_none()
                        && let Some(Global::Checked(super::Checked::Fn(d))) = self.decls.get(n)
                        && let Some(p) = d.params.get(i)
                        && p.ty.is_none()
                        && !super::mentions(super::Checked::Fn(d)).contains(&p.name.name)
                    {
                        let (ty, _) = self.consumed(x);
                        return Some((ty, x.anchor()));
                    }
                    if inferred.is_some() || declared.is_some() {
                        self.members.rows.callback = Some(x.span);
                    }
                    if let Some(input) = inferred
                        && declared.is_none()
                    {
                        let (mut t, value) = self.consumed(x);
                        self.members.rows.callback = None;
                        if let Ty::Fn(ps, ret, q) = self.store.prune(&t) {
                            if let ExprKind::Var(n) = &x.kind
                                && self.scope.lookup(n).is_none()
                                && self.members.rows.contains(n)
                            {
                                member_args.push((n.clone(), x.span, q));
                            }
                            if let Some(mut v) = value {
                                // Route keyed instances separately, so discharging
                                // one key never erases a sibling of that effect.
                                let fresh = self.store.req();
                                let except = self
                                    .effects
                                    .values()
                                    .filter(|e| e.generic.is_some())
                                    .map(|e| e.name.clone())
                                    .collect();
                                self.store.reqs.edge(q, fresh, except);
                                v.span = x.anchor();
                                callbacks.push((v, ps.len(), input));
                                t = Ty::Fn(ps, ret, fresh);
                            }
                        } else if let Some(v) = value {
                            t = self.store_value(t, v)
                        }
                        return Some((t, x.anchor()));
                    }
                    let Some(declared) = declared else {
                        let ty = self.expr(x);
                        // List.map / List.each share their element variable with
                        // the callback. Give the lambda the whole item before its
                        // first field access infers a narrower open record.
                        if i == 0
                            && self.is_list_function(callee)
                            && let Some([Ty::List(element), Ty::Fn(inputs, _, _)]) =
                                expected.as_deref_mut()
                            && let [input] = inputs.as_mut_slice()
                            && let Ty::List(item) = self.store.prune(&ty)
                            && super::canonical::same(&self.store, element, input)
                        {
                            *input = *item;
                        }
                        return Some((ty, x.anchor()));
                    };
                    let (t, value) = self.consumed(x);
                    self.members.rows.callback = None;
                    if let (ExprKind::Var(n), Ty::Fn(_, _, q)) = (&x.kind, self.store.prune(&t))
                        && self.scope.lookup(n).is_none()
                        && self.members.rows.contains(n)
                    {
                        member_args.push((n.clone(), x.span, q));
                    }
                    // A callback argument is also a storage boundary. Adapt
                    // this occurrence without changing the producer's layout.
                    let t = if let Some(mut value) = value {
                        value.span = x.anchor();
                        let t = self.store_value(t, value);
                        if let Ty::Fn(_, _, q) = &t {
                            self.store.reqs.set_layout(*q, declared);
                        }
                        t
                    } else {
                        t
                    };
                    Some((t, x.anchor()))
                }
                Arg::Hole(_) => None,
            })
            .collect();
        let mut c = c;
        if let Ty::Fn(ps, ret, _) = &mut c
            && ps.iter().any(super::canonical::has_label)
        {
            let actual: Vec<_> = arg_tys
                .iter()
                .map(|arg| arg.as_ref().map_or(Ty::Unknown, |(t, _)| t.clone()))
                .collect();
            if let ExprKind::Var(owner) = &callee.kind
                && let Some(field) = super::canonical::select_label(&self.store, ps, &actual)
                && !field.starts_with('[')
            {
                super::canonical::replace_label(ret, &field);
                self.labels.push(crate::report::LabelUse {
                    owner: owner.clone(),
                    field,
                    call: Some(callee.span),
                });
            } else {
                self.error(
                    codes::RECORD,
                    "A polymorphic label needs a direct call with a closed, nonempty record",
                    at,
                );
                return Ty::Unknown;
            }
        }
        // The row a call runs: `None` for configuring a handler, which runs nothing.
        let (params, ret, what, req) = match &c {
            Ty::Never | Ty::Unknown => return c,
            Ty::Var(_) => {
                let params: Vec<Ty> = args.iter().map(|_| self.store.fresh()).collect();
                let ret = self.store.fresh();
                let req = self.store.req();
                self.unify(
                    codes::TYPE_MISMATCH,
                    at,
                    "",
                    &c,
                    &Ty::func(params.clone(), ret.clone(), req),
                );
                (params, ret, "this function".to_owned(), Some(req))
            }
            Ty::Fn(params, ret, req) => {
                let what = match &callee.kind {
                    ExprKind::Var(n) => n.clone(),
                    ExprKind::Member { name, .. } => format!("operation {}", name.name),
                    _ => "this function".to_owned(),
                };
                (params.clone(), (**ret).clone(), what, Some(*req))
            }
            Ty::Handler(h) => {
                let ret = Ty::Config(Box::new(ConfigTy {
                    name: h.name.clone(),
                    effect: h.effect.clone(),
                    args: h.args.clone(),
                    answer: h.answer.clone(),
                    input: h.input.clone(),
                    deps: h.deps,
                }));
                (h.params.clone(), ret, h.name.clone(), None)
            }
            other => {
                let message = format!("{} is not callable", self.fmt(other));
                self.error(codes::NOT_CALLABLE, message, at);
                return Ty::Unknown;
            }
        };
        if params.len() != args.len() {
            let message = if holes > 0 {
                "Invalid partial application: account for every parameter".to_owned()
            } else {
                format!("{what} expects {} argument(s), got {}", params.len(), args.len())
            };
            self.error(codes::ARITY, message, at);
            return Ty::Unknown;
        }
        // An operation argument goes to a handler, which may keep it. `List.each` and
        // `List.map` only call their callback during the call: it does not escape.
        if matches!(callee.kind, ExprKind::Member { .. }) && !self.is_list_function(callee) {
            for (ty, _) in arg_tys.iter().flatten() {
                self.escape(ty, None);
            }
        }
        let mut rest = Vec::new();
        let mut diverges = false;
        for (i, (arg, param)) in arg_tys.iter().zip(&params).enumerate() {
            let Some((ty, span)) = arg else {
                rest.push(param.clone());
                continue;
            };
            if matches!(self.store.prune(ty), Ty::Never) {
                diverges = true;
            }
            let context = format!("Argument {} of {what}", i + 1);
            let before = self.store.reqs.violation_count();
            self.flow(codes::TYPE_MISMATCH, *span, &context, ty, param);
            let origin = crate::requirements::Origin { span: *span, owner: context };
            self.store.reqs.relocate_since(before, &origin);
        }
        for (name, span, q) in member_args {
            self.row_call(&name, span, at, q);
        }
        if let ExprKind::Var(n) = &callee.kind
            && self.scope.lookup(n).is_none()
            && let Some(q) = req
        {
            self.row_call(n, callee.span, at, q);
        }
        if holes > 0 {
            // A partial application runs nothing until it is called; its requirements
            // stay in its row and its generic keys go with the value.
            let req = req.unwrap_or_else(|| self.store.req());
            let mut needs = self.generic_needs(tracked.unwrap_or_default());
            if let Some((effect, args)) = ambient {
                if self.generic_effect(&effect) {
                    needs.push((effect.clone(), args));
                }
                self.store.reqs.add(req, [effect]);
            }
            let needs = match closure {
                Some(k) => Some(k),
                None if !needs.is_empty() => Some(super::canonical::Needs::Fixed(needs)),
                None => None,
            };
            if let Some(needs) = needs {
                self.value_needs = Some(super::canonical::ValueNeeds { needs, span: at });
            }
            return Ty::func(rest, ret, req);
        }
        if let (Some(k), Some(req)) = (closure, req) {
            self.invoke_closure(k, req, at);
            if diverges {
                return Ty::Never;
            }
            return self.raise_if_error(ret, at, capture);
        }
        if let Some(req) = req {
            let tracked: Vec<(String, Vec<Ty>)> = tracked
                .unwrap_or_default()
                .into_iter()
                .filter(|(e, _)| self.tracked_effect(e))
                .collect();
            if !callbacks.is_empty()
                && let Some(row) = self.current_req()
            {
                let except = tracked
                    .iter()
                    .map(|(e, _)| {
                        e.strip_prefix(super::canonical::PARAM_SLOT).unwrap_or(e).to_owned()
                    })
                    .collect();
                self.store.reqs.edge(req, row, except);
                self.sites.push(super::canonical::Pending::Callbacks {
                    values: callbacks,
                    callee: req,
                    direct: tracked,
                    row,
                    span: at,
                    env: self.site_env.clone(),
                });
            } else if tracked.is_empty() {
                if let ExprKind::Var(n) = &callee.kind
                    && self.scope.lookup(n).is_none()
                    && self.group_alias.contains_key(n)
                    && let Some(here) = self.current_req()
                {
                    let env = self.site_env.clone();
                    self.group_calls.push((n.clone(), env, at, here));
                }
                self.require_row(req);
            } else if let Some(here) = self.current_req() {
                let except = tracked
                    .iter()
                    .map(|(e, _)| {
                        e.strip_prefix(super::canonical::PARAM_SLOT).unwrap_or(e).to_owned()
                    })
                    .collect();
                self.store.reqs.edge(req, here, except);
                for (effect, args) in tracked {
                    self.require_at(&effect, args, at);
                }
            }
        }
        if let Some((effect, args)) = ambient {
            self.require_at(&effect, args, at);
        }
        if diverges {
            return Ty::Never;
        }
        self.raise_if_error(ret, at, capture)
    }

    /// `Err(e)` captures an error construction or bound occurrence instead of raising it (§8.2).
    fn err(&mut self, args: &[Arg], at: Span) -> Ty {
        let row = self.store.open_row();
        let ok = self.store.fresh();
        let result = Ty::result(ok, row);
        let [Arg::Expr(arg)] = args else {
            self.error(
                codes::ERR_OPERAND,
                "Err takes exactly one error operand, written directly (no partial application)",
                at,
            );
            for a in args {
                if let Arg::Expr(x) = a {
                    self.expr(x);
                }
            }
            return result;
        };
        if !matches!(arg.kind, ExprKind::Var(_) | ExprKind::Call { .. }) {
            self.expr(arg);
            self.error(
                codes::ERR_OPERAND,
                "Err expects an error construction or a bound error, not a computation",
                arg.anchor(),
            );
            return result;
        }
        let t = self.expr_in(arg, true);
        match self.store.prune(&t) {
            Ty::Never | Ty::Unknown => {}
            v @ Ty::Var(_) => {
                self.unify(codes::ERR_OPERAND, arg.anchor(), "", &v, &Ty::Error(row));
            }
            Ty::Error(r) => {
                let res = self.store.unify_rows(r, row);
                self.check(codes::ERR_OPERAND, arg.anchor(), "", res);
            }
            other => {
                let message = format!("Err expects a declared error, got {}", self.fmt(&other));
                self.error(codes::ERR_OPERAND, message, arg.anchor());
            }
        }
        result
    }

    /// Installing `name` runs its setup (and a machine's `initial`) here, before the
    /// handled expression: their failures propagate from this point to the nearest
    /// boundary (§6.1.8, §6.5 "Initialization", §8.3.3).
    pub(super) fn install_fails(&mut self, name: &str, at: Span) {
        let Some(row) = self.setup_fails.get(name).copied() else { return };
        let names = self.store.row_names(row).clone();
        self.deferred_setup.push(DeferredSetup {
            row,
            names: names.clone(),
            message: format!(
                "A failure in the setup of {name} propagates to the function that installs it; that destination is not checked"
            ),
            at,
        });
        if !names.is_empty() {
            let fixed = self.store.row(names, true);
            self.fail(fixed, at);
        }
    }

    fn with_provision(&mut self, w: &With, entries: &[Expr], span: Span) -> Ty {
        let at = w.implementation.span;
        // Evaluate/configure all entries in the enclosing requirement context.
        let types: Vec<_> = entries
            .iter()
            .map(|entry| {
                let t = self.expr(entry);
                self.store.prune(&t)
            })
            .collect();
        let diverges = types.iter().any(|t| matches!(t, Ty::Never));
        let mut survivors: Vec<crate::provisions::Entry> = Vec::new();
        for (i, ty) in types.iter().enumerate() {
            let (effect, args, deps) = match ty {
                Ty::Config(c) => (&c.effect, Some(&c.args), Some(c.deps)),
                Ty::Handler(h) if h.params.is_empty() => (&h.effect, Some(&h.args), Some(h.deps)),
                Ty::Live(e) => (e, None, None),
                Ty::Never => continue,
                _ => {
                    let message = format!(
                        "A provision entry must be a configured implementation or live reference, got {}",
                        self.fmt(ty)
                    );
                    self.error(codes::HANDLER, message, entries[i].anchor());
                    continue;
                }
            };
            // Last entry wins per key. Determined arguments never select a handler.
            let keys = self.key_count(effect).unwrap_or(0);
            if let Some(old) = survivors.iter().position(|(j, e, _)| {
                if e != effect {
                    return false;
                }
                if keys == 0 {
                    return true;
                }
                let prev = match &types[*j] {
                    Ty::Config(c) => &c.args,
                    Ty::Handler(h) => &h.args,
                    _ => return false,
                };
                args.is_some_and(|a| {
                    prev.len() >= keys
                        && a.len() >= keys
                        && prev[..keys]
                            .iter()
                            .zip(a)
                            .all(|(x, y)| super::canonical::same(&self.store, x, y))
                })
            }) {
                survivors.remove(old);
            }
            survivors.push((i, effect.clone(), deps));
        }
        let order = match self.provision_order(&survivors) {
            Ok(order) => order,
            Err(message) => {
                self.error(codes::HANDLER, message, at);
                return self.expr(&w.body);
            }
        };
        let effects = order
            .iter()
            .filter_map(|i| survivors.iter().find(|(j, _, _)| i == j).map(|(_, e, _)| e.clone()))
            .collect();
        let mut keyed: Vec<(String, Vec<Ty>, Span)> = Vec::new();
        for (i, effect, _) in &survivors {
            let keys = self.key_count(effect).unwrap_or(0);
            let args = match &types[*i] {
                Ty::Config(c) => &c.args,
                Ty::Handler(h) => &h.args,
                _ => continue,
            };
            if keys > 0 && args.len() >= keys {
                keyed.push((effect.clone(), args[..keys].to_vec(), entries[*i].anchor()));
            }
        }
        if keyed.iter().enumerate().any(|(i, (e, _, _))| keyed[..i].iter().any(|(o, _, _)| o == e))
        {
            self.provision_keys.push(keyed);
        }
        self.provision_checks.push((at, survivors, order.clone()));
        self.provision_plans.insert(at, crate::provisions::Plan { order: order.clone(), effects });
        // Check the same nesting used by the runtime, using the already
        // evaluated operand types; no setup is checked for overwritten entries.
        self.scope.push();
        for (i, ty) in types.into_iter().enumerate() {
            self.define_value(&crate::provisions::name(at, i), ty, None);
        }
        let body = crate::provisions::body(w, entries, &order, span);
        let result = self.expr(&body);
        self.scope.pop();
        if diverges { Ty::Never } else { result }
    }

    fn provision_order(&self, entries: &[crate::provisions::Entry]) -> Result<Vec<usize>, String> {
        // Distinct effect interfaces must not overlap on this backend: nested
        // scopes dispatch by proximity, unlike the spec's exact-key-first rule.
        let provides = |e: &str, need: &str| {
            e == need || self.store.includes.get(e).is_some_and(|xs| xs.iter().any(|x| x == need))
        };
        for (i, (_, e, _)) in entries.iter().enumerate() {
            for (_, other, _) in &entries[..i] {
                if e == other {
                    continue;
                }
                if provides(e, other)
                    || provides(other, e)
                    || self
                        .store
                        .includes
                        .get(e)
                        .is_some_and(|xs| xs.iter().any(|x| provides(other, x)))
                {
                    return Err("Overlapping effect projections in a provision are not supported yet; use explicit nesting".to_owned());
                }
            }
        }
        let mut remaining: Vec<usize> = (0..entries.len()).collect();
        let mut order = Vec::new();
        while !remaining.is_empty() {
            let ready = remaining.iter().position(|&i| {
                let (_, _, deps) = &entries[i];
                let Some(deps) = deps else { return true };
                let needs = self.store.reqs.effects(*deps);
                !remaining
                    .iter()
                    .any(|&j| i != j && needs.iter().any(|need| provides(&entries[j].1, need)))
            });
            let Some(ready) = ready else {
                return Err("Cyclic implementation dependencies in provision".to_owned());
            };
            order.push(entries[remaining.remove(ready)].0);
        }
        Ok(order)
    }

    /// Requirements in recursive declaration groups can grow after the first
    /// encounter. Never emit a plan that is stale once inference has finished.
    pub(super) fn validate_provisions(&mut self) {
        // Last entry wins per key, decided when the provision was checked. Keys that
        // inference made equal, or that are still open and may be equal, would leave
        // both entries installed, in dependency order rather than written order.
        for keyed in std::mem::take(&mut self.provision_keys) {
            for (i, (effect, keys, at)) in keyed.iter().enumerate() {
                for (other, earlier, _) in &keyed[..i] {
                    if other != effect || earlier.len() != keys.len() {
                        continue;
                    }
                    let equal = earlier
                        .iter()
                        .zip(keys)
                        .all(|(a, b)| super::canonical::same(&self.store, a, b));
                    let mut trial = self.store.clone();
                    let unify = earlier.iter().zip(keys).all(|(a, b)| trial.unify(a, b).is_ok());
                    if !unify {
                        continue;
                    }
                    let shown = format!("{effect}<{}>", self.store.format_many(keys).join(", "));
                    let message = if equal {
                        format!(
                            "Two entries of this provision install {shown}, which is known only after the provision is checked, so the earlier one is not known to be overwritten; annotate the entries' types or remove one of them (spec §5.6.1)"
                        )
                    } else {
                        format!(
                            "Two entries of this provision install {effect} with keys that are not known to differ; annotate the entries' types so that each installs a distinct instance (spec §5.6.1)"
                        )
                    };
                    self.error(codes::HANDLER, message, *at);
                    break;
                }
            }
        }
        for (at, entries, checked) in std::mem::take(&mut self.provision_checks) {
            match self.provision_order(&entries) {
                Ok(order) if order == checked => {}
                Ok(_) => self.error(codes::HANDLER,
                    "Provision dependency order is not known until after recursive inference; annotate dependencies explicitly", at),
                Err(message) => self.error(codes::HANDLER, message, at),
            }
        }
    }

    fn with(&mut self, w: &With, span: Span) -> Ty {
        if let ExprKind::Provision(entries) = &w.implementation.kind {
            return self.with_provision(w, entries, span);
        }
        let impl_ty = self.expr(&w.implementation);
        let impl_ty = self.store.prune(&impl_ty);
        let at = w.implementation.anchor();
        let (effect, (answer, input)) = match &impl_ty {
            Ty::Config(c) => {
                self.require_row(c.deps);
                self.install_fails(&c.name, at);
                (Some(c.effect.clone()), (c.answer.clone(), c.input.clone()))
            }
            Ty::Handler(h) => {
                self.require_row(h.deps);
                self.install_fails(&h.name, at);
                if !h.params.is_empty() {
                    let message = format!(
                        "{} expects {} configuration argument(s); write {}(...)",
                        h.name,
                        h.params.len(),
                        h.name
                    );
                    self.error(codes::HANDLER, message, at);
                }
                (Some(h.effect.clone()), (h.answer.clone(), h.input.clone()))
            }
            Ty::Live(effect) => (Some(effect.clone()), (None, None)),
            Ty::Never | Ty::Unknown => (None, (None, None)),
            Ty::Var(_) => {
                self.incomplete(
                    "The implementation supplied here has a generic type; which effect it handles is not checked",
                    at,
                );
                (None, (None, None))
            }
            other => {
                let message = format!(
                    "given expects a configured implementation or live reference, got {}",
                    self.fmt(other)
                );
                self.error(codes::HANDLER, message, at);
                (None, (None, None))
            }
        };
        self.scope.push();
        let written = match &impl_ty {
            Ty::Config(c) => Some(c.args.clone()),
            Ty::Handler(h) => Some(h.args.clone()),
            _ => None,
        };
        if let Some(alias) = &w.alias {
            let ty = effect.clone().map_or(Ty::Unknown, Ty::Live);
            let depth = self.scope.depth;
            let instance = written.clone();
            let binding =
                super::Binding { ty, mutable: false, cell: None, depth, needs: None, instance };
            self.scope.bind(&alias.name, binding);
        }
        if let Some(e) = &effect {
            self.site_env.withs.push(super::canonical::WithFrame {
                anchor: w.with_span,
                effect: e.clone(),
                args: written,
                outer: self.current_req(),
            });
        }
        let installed = match &impl_ty {
            Ty::Config(c) => Some((c.name.clone(), at)),
            Ty::Handler(h) => Some((h.name.clone(), at)),
            _ => None,
        };
        let body = self.installed_req(effect.as_deref(), installed, |this| this.expr(&w.body));
        if effect.is_some() {
            self.site_env.withs.pop();
        }
        self.scope.pop();
        if let Some(input) = input {
            // The completion clause takes the body's value and produces the answer.
            let context = "The handled body's value does not fit the completion clause";
            self.flow(codes::TYPE_MISMATCH, w.body.anchor(), context, &body, &input);
            return answer.unwrap_or(Ty::Unknown);
        }
        let Some(answer) = answer else { return body };
        match self.store.join(&body, &answer) {
            Ok(t) => t,
            Err(m) => {
                let context = "The handled body and the clauses that do not resume disagree";
                self.check(codes::TYPE_MISMATCH, w.with_span, context, Err(m));
                Ty::Unknown
            }
        }
    }

    fn match_(&mut self, m: &Match, span: Span, tail: bool, hint: Option<Ty>) -> Ty {
        let scrutinee = self.expr(&m.scrutinee);
        let open = self.open_row(m, &scrutinee, span);
        let expanded = if open { None } else { self.expand_members(m, &scrutinee, span) };
        let m = expanded.as_ref().unwrap_or(m);
        let known = self.known_rows(std::slice::from_ref(&scrutinee));
        let mut result = Ty::Never;
        let mut patterns_ok = true;
        for arm in &m.arms {
            self.scope.push();
            let mark = self.store.assumptions();
            let mut subject = scrutinee.clone();
            if let Some((owner, rest)) = &m.selected_row {
                let narrow = *rest == Some(arm.pattern.span);
                let (family, i) = telos_syntax::ast::row_family(owner);
                let tail = format!("{family}#row{}", i + 1);
                match self.store.prune(&scrutinee) {
                    Ty::Union(n, args) if &n == owner => {
                        if narrow {
                            subject = Ty::Union(tail, args)
                        }
                    }
                    Ty::Packed(f) if matches!(self.store.prune(&f),Ty::Interface(ref n,_) if n==owner) => {
                        if narrow && let Ty::Interface(_, args) = self.store.prune(&f) {
                            subject = Ty::Packed(Box::new(Ty::Interface(tail, args)));
                        }
                    }
                    _ => self.error(
                        codes::PATTERN,
                        "A bound label must match its own family",
                        arm.span,
                    ),
                }
            }
            if !open || !self.bind_member(arm, &subject) {
                patterns_ok &= self.pattern_refining(&arm.pattern, &subject);
            }
            self.check_binders(std::slice::from_ref(&arm.pattern), arm.span);
            if let Some(guard) = &arm.guard {
                self.guard(guard);
            }
            if tail {
                let at = arm.body.anchor();
                self.tail_sites.push(TailSite { key: span, at, kind: SiteKind::Arm });
                self.tail(&arm.body);
                self.tail_sites.pop();
            } else {
                self.context = hint.clone();
                let body = self.expr(&arm.body);
                match self.store.join(&result, &body) {
                    Ok(t) => result = t,
                    Err(mm) => {
                        let context = "This match arm disagrees with the earlier arms";
                        self.check(codes::TYPE_MISMATCH, arm.body.anchor(), context, Err(mm));
                    }
                }
            }
            self.store.forget(mark);
            self.scope.pop();
        }
        if open && self.has_member(std::slice::from_ref(&result)) {
            self.error(codes::PATTERN, "A hidden member type cannot escape a label match", span);
        }
        if !open && patterns_ok && !m.arms.is_empty() {
            let rows: Vec<Vec<&telos_syntax::ast::Pattern>> =
                m.arms.iter().map(|a| vec![&a.pattern]).collect();
            let guarded: Vec<bool> = m.arms.iter().map(|a| a.guard.is_some()).collect();
            match self.exhaustiveness(
                &rows,
                &guarded,
                std::slice::from_ref(&scrutinee),
                span,
                &known,
                false,
                &m.impossible_operations,
            ) {
                Err(reason) => self.error(codes::PATTERN, reason, span),
                Ok(r) => {
                    if let Some(&first) = r.unreachable.first() {
                        let arm = &m.arms[first];
                        let message = format!(
                            "This match arm {} is unreachable; earlier arms match first",
                            format_pattern(&arm.pattern)
                        );
                        self.error(codes::UNREACHABLE, message, arm.span);
                    }
                    if let Some(missing) = r.missing {
                        let message = format!(
                            "This match does not cover {}; add an arm for it or a catch-all _",
                            missing.join(", ")
                        );
                        self.error(codes::NON_EXHAUSTIVE, message, span);
                    }
                }
            }
        }
        if tail { Ty::Never } else { result }
    }

    // --- guards and recovery ------------------------------------------------------------------------

    /// `if guard` on an arm (provisional: audit decision P1, §2.3.4): a pure, infallible
    /// `Bool`. It requires nothing (a bounded empty requirement row) and may not fail.
    fn guard(&mut self, guard: &Expr) {
        let origin = Origin { span: guard.span, owner: "This guard".to_owned() };
        let t = self.pure_req(origin, |this| {
            let no_layer = "A guard must be a pure, infallible Bool; it cannot fail".to_owned();
            this.push_boundary(BoundaryOpts {
                no_layer: Some(no_layer),
                ..BoundaryOpts::default()
            });
            let t = this.expr(guard);
            this.pop_boundary();
            t
        });
        self.unify(codes::TYPE_MISMATCH, guard.anchor(), "A guard must be a Bool", &t, &Ty::Bool);
    }

    /// `error caused_by cause` (§8.5, Proposed): constructs `error`; the cause, a bound
    /// occurrence, is diagnostic only and enters no error set.
    fn caused_by(&mut self, error: &Expr, cause: &Expr) -> Ty {
        let t = self.expr_in(error, true);
        let c = self.expr_in(cause, true);
        if !matches!(self.store.prune(&c), Ty::Error(_) | Ty::Unknown | Ty::Never) {
            let message = format!("caused_by takes an error occurrence, got {}", self.fmt(&c));
            self.error(codes::TYPE_MISMATCH, message, cause.anchor());
        }
        match self.store.prune(&t) {
            t @ (Ty::Error(_) | Ty::Unknown | Ty::Never) => t,
            other => {
                let message = format!("caused_by constructs an error, got {}", self.fmt(&other));
                self.error(codes::TYPE_MISMATCH, message, error.anchor());
                Ty::Unknown
            }
        }
    }

    /// `operand catch { arms }` (§8.4). A block operand is a failure boundary: its
    /// failures (and the errors of a result-valued tail) are recovered. Any other
    /// operand is a `Result` whose `Err` is inspected. An error whose arms all match
    /// without a guard is removed; the others remain, so a partial recovery is
    /// `Result<T, residual>` (recorded as a [`Target::Recovery`] insertion at `span`).
    fn catch(&mut self, operand: &Expr, arms: &[MatchArm], span: Span) -> Ty {
        let (success, row) = if let ExprKind::Block(b) = &operand.kind {
            let row = self.store.open_row();
            self.catches.push((self.boundaries.len(), row));
            let t = self.block(b, false);
            self.catches.pop();
            match self.store.prune(&t) {
                Ty::Result(ok, r) => {
                    let flowed = self.store.flow_row(r, row);
                    self.check(codes::UNDECLARED_ERROR, b.span, "This result", flowed);
                    (*ok, row)
                }
                t => (t, row),
            }
        } else {
            let t = self.expr(operand);
            match self.store.prune(&t) {
                Ty::Result(ok, row) => (*ok, row),
                Ty::Var(_) => {
                    let ok = self.store.fresh();
                    let row = self.store.open_row();
                    let expected = Ty::result(ok.clone(), row);
                    self.unify(codes::TYPE_MISMATCH, operand.anchor(), "", &t, &expected);
                    (ok, row)
                }
                t @ (Ty::Never | Ty::Unknown) => (t, self.store.open_row()),
                other => {
                    let message = format!("catch expects a Result, got {}", self.fmt(&other));
                    self.error(codes::PROPAGATE_NON_RESULT, message, operand.anchor());
                    (Ty::Unknown, self.store.open_row())
                }
            }
        };
        // The errors the operand raises, before the patterns name any.
        let raised: Vec<String> = self.store.row_names(row).iter().cloned().collect();
        let known = self.store.row_fixed(row) || !raised.is_empty();
        let matched = self.store.row(raised.iter().cloned(), false);
        let occurrence = Ty::Error(matched);
        let mut result = success;
        let mut patterns_ok = true;
        for arm in arms {
            self.scope.push();
            patterns_ok &= self.pattern(&arm.pattern, &occurrence);
            self.check_binders(std::slice::from_ref(&arm.pattern), arm.span);
            if let Some(guard) = &arm.guard {
                self.guard(guard);
            }
            let body = self.expr(&arm.body);
            match self.store.join(&result, &body) {
                Ok(t) => result = t,
                Err(mm) => {
                    let context = "This recovery arm disagrees with the success value";
                    self.check(codes::TYPE_MISMATCH, arm.body.anchor(), context, Err(mm));
                }
            }
            self.scope.pop();
        }
        if !patterns_ok {
            return Ty::Unknown;
        }
        if known {
            let named: Vec<String> = self
                .store
                .row_names(matched)
                .iter()
                .filter(|n| !raised.contains(n))
                .cloned()
                .collect();
            if let Some(name) = named.first() {
                let message = format!(
                    "This catch recovers {name}, which its operand does not raise ({})",
                    if raised.is_empty() {
                        "it raises nothing".to_owned()
                    } else {
                        raised.join(" | ")
                    }
                );
                self.error(codes::UNREACHABLE, message, span);
                return Ty::Unknown;
            }
        }
        let Some((residual, open)) =
            self.recovery_residual(arms, &occurrence, &raised, known, span)
        else {
            return Ty::Unknown;
        };
        if residual.is_empty() && !open {
            return result;
        }
        let residual_row =
            if open { self.store.open_row() } else { self.store.row(residual, true) };
        self.insertions.push(Insertion { span, wrap: Wrap::Ok, target: Target::Recovery });
        Ty::result(result, residual_row)
    }

    /// The raised errors no unguarded arm fully recovers, in order, and whether an
    /// unknown error set (`known` false) stays open (no unguarded arm catches
    /// everything); `None` after a reported coverage error.
    fn recovery_residual(
        &mut self,
        arms: &[MatchArm],
        occurrence: &Ty,
        raised: &[String],
        known: bool,
        span: Span,
    ) -> Option<(Vec<String>, bool)> {
        let matched = match self.store.prune(occurrence) {
            Ty::Error(r) => r,
            _ => return Some((Vec::new(), false)),
        };
        let all: Vec<&Pattern> = arms.iter().map(|a| &a.pattern).collect();
        let columns = [occurrence.clone()];
        let ctors = self.typed_ctors(&columns, &all, span, &[(matched, known)]);
        let guarded: Vec<bool> = arms.iter().map(|a| a.guard.is_some()).collect();
        // Each raised error, and for an unknown set any error at all.
        let mut probes: Vec<(Option<String>, Pattern)> = raised
            .iter()
            .map(|name| {
                let arity = self.errors.get(name).map_or(0, Vec::len);
                let wild = Pattern { kind: PatternKind::Wild, span };
                let ident = Ident { name: name.clone(), span };
                let kind = PatternKind::Ctor { name: ident, args: vec![wild; arity] };
                (Some(name.clone()), Pattern { kind, span })
            })
            .collect();
        if !known {
            probes.push((None, Pattern { kind: PatternKind::Wild, span }));
        }
        let mut residual = Vec::new();
        let mut open = false;
        let mut first = true;
        for (name, probe) in &probes {
            let mut rows: Vec<Vec<&Pattern>> = all.iter().map(|p| vec![*p]).collect();
            rows.push(vec![probe]);
            match coverage::analyze(&rows, &guarded, &ctors, false) {
                Err(reason) => {
                    self.error(codes::PATTERN, reason, span);
                    return None;
                }
                Ok(r) => {
                    if first {
                        first = false;
                        if let Some(&i) = r.unreachable.iter().find(|&&i| i < arms.len()) {
                            let message = format!(
                                "This recovery arm {} is unreachable; earlier arms match first",
                                format_pattern(&arms[i].pattern)
                            );
                            self.error(codes::UNREACHABLE, message, arms[i].pattern.span);
                            return None;
                        }
                    }
                    if !r.unreachable.contains(&arms.len()) {
                        match name {
                            Some(n) => residual.push(n.clone()),
                            None => open = true,
                        }
                    }
                }
            }
        }
        Some((residual, open))
    }
}

/// Whether `name` is a built-in of the standard traversals: `Some(true)` for a step,
/// `Some(false)` for a start.
fn standard_native(name: &str) -> Option<bool> {
    use telos_syntax::library::{ITERATE_START, ITERATE_STEP, REVERSE_START, REVERSE_STEP};
    match name {
        n if n == ITERATE_START || n == REVERSE_START => Some(false),
        n if n == ITERATE_STEP || n == REVERSE_STEP => Some(true),
        _ => None,
    }
}

/// Only consume evidence at a call when the callback runs in its row and
/// cannot carry that evidence out in a returned function.
fn forwarded_row(
    store: &crate::types::Store,
    c: &Ty,
    i: usize,
) -> Option<crate::requirements::ReqId> {
    let Ty::Fn(ps, ret, row) = c else { return None };
    let t = ps.get(i)?;
    let Ty::Fn(_, _, q) = store.prune(t) else { return None };
    let mut result = vec![];
    store.req_rows(ret, &mut result);
    (!store.reqs.bounded_row(q)
        && store.reqs.reaches(q, *row)
        && !result.iter().any(|r| store.reqs.reaches(q, *r)))
    .then_some(q)
}
