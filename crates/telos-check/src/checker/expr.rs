//! Statements and expressions.

use telos_core::Span;
use telos_syntax::ast::{
    Arg, BinaryOp, Block, Else, Expr, ExprKind, If, Lambda, Match, Stmt, StmtKind, With,
};

use super::coverage::{self, format_pattern};
use super::{Checker, Global, SiteKind, Tail, TailSite};
use crate::codes;
use crate::report::Target;
use crate::types::{ConfigTy, RowId, Ty};

impl Checker<'_> {
    // --- statements and blocks ------------------------------------------------------------------

    /// A block. In tail position its final expression is a tail of the current
    /// destination, and the returned type is not meaningful.
    pub(super) fn block(&mut self, block: &Block, tail: bool) -> Ty {
        self.scope.push();
        let mut result = Ty::Unit;
        let mut diverged = false;
        let last = block.stmts.len().saturating_sub(1);
        for (i, stmt) in block.stmts.iter().enumerate() {
            let is_last = i == last;
            if is_last && tail && !diverged {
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
            b.tails.push(Tail { span, ty, sites: self.tail_sites.clone() });
        }
    }

    /// An expression in return position (§8.3.2): blocks and the arms of `if` and
    /// `match` pass it on; anything else is a tail.
    pub(super) fn tail(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Block(b) => {
                self.block(b, true);
            }
            ExprKind::If(i) if i.otherwise.is_some() => {
                self.if_(i, true);
            }
            ExprKind::Match(m) => {
                self.match_(m, e.span, true);
            }
            _ => {
                let t = self.expr(e);
                self.push_tail(e.span, t);
            }
        }
    }

    /// One statement; returns its value type (`()` for bindings, `Never` when it cannot
    /// complete). `discarded` statements must not drop a `Result` (§8.2).
    pub(super) fn stmt(&mut self, stmt: &Stmt, discarded: bool) -> Ty {
        match &stmt.kind {
            StmtKind::Let { name, mutable, ty, init } => {
                let mut t = self.expr(init);
                if let Some(ty) = ty {
                    let declared = self.at_site(stmt.span, |c| c.resolve(ty));
                    let context = format!("let {}", name.name);
                    self.flow(codes::TYPE_MISMATCH, init.anchor(), &context, &t, &declared);
                    if !matches!(self.store.prune(&t), Ty::Never) {
                        t = declared;
                    }
                }
                let never = matches!(self.store.prune(&t), Ty::Never);
                if *mutable {
                    self.define_cell(&name.name, t);
                } else {
                    self.scope.define(&name.name, t, false);
                }
                if never { Ty::Never } else { Ty::Unit }
            }
            StmtKind::Assign { name, value } => {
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
                        self.touch(&cell);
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
                if discarded && matches!(self.store.prune(&t), Ty::Result(..)) {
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

    fn expr_in(&mut self, e: &Expr, capture: bool) -> Ty {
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
                let t = self.var(name, e.span);
                self.raise_if_error(t, e.span, capture)
            }
            ExprKind::Block(b) => self.block(b, false),
            ExprKind::Lambda(l) => self.lambda(l, e.span),
            ExprKind::If(i) => self.if_(i, false),
            ExprKind::Negate(x) => {
                let t = self.expr(x);
                self.flow(codes::TYPE_MISMATCH, e.anchor(), "Negation", &t, &Ty::Int);
                Ty::Int
            }
            ExprKind::Binary { op, left, right, .. } => self.binary(*op, left, right, e.anchor()),
            ExprKind::Member { object, name } => self.member(object, &name.name, e.anchor()),
            ExprKind::Propagate { operand, .. } => self.propagate(operand, e.anchor()),
            ExprKind::Call { callee, args, .. } => self.call(callee, args, e.anchor(), capture),
            ExprKind::With(w) => self.with(w),
            ExprKind::Match(m) => self.match_(m, e.span, false),
            ExprKind::Record(entries) => self.record(entries, e.anchor()),
            ExprKind::Absent { operand, .. } => self.absent(operand, e.span, e.anchor()),
            ExprKind::OptionalMember { object, name, .. } => {
                self.optional_member(object, &name.name, e.anchor())
            }
            ExprKind::Coalesce { value, fallback, .. } => {
                self.coalesce(value, fallback, e.anchor())
            }
        }
    }

    fn var(&mut self, name: &str, span: Span) -> Ty {
        if let Some(local) = self.scope.lookup(name).cloned() {
            self.touch(&local);
            return local.ty;
        }
        if let Some(scheme) = self.globals.get(name).cloned() {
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
        let params = self.at_site(span, |c| c.param_types(&l.params));
        let req = self.closure_row(l.requires.as_ref(), span);
        self.scope.push();
        self.scope.depth += 1;
        self.push_req_frame(req);
        for (p, ty) in l.params.iter().zip(&params) {
            self.scope.define(&p.name.name, ty.clone(), false);
        }
        let declared = l.ret.as_ref().map(|t| self.at_site(span, |c| c.resolve(t)));
        let opts = self.fn_boundary_opts("This closure", declared.as_ref());
        self.push_boundary(opts);
        self.block(&l.body, true);
        let boundary = self.pop_boundary();
        let ret = self.complete(
            boundary,
            declared.as_ref(),
            "This closure",
            Target::Value,
            Some(l.body.span),
        );
        self.pop_req_frame(std::slice::from_ref(&ret));
        self.scope.depth -= 1;
        self.scope.pop();
        Ty::func(params, ret, req)
    }

    fn if_(&mut self, i: &If, tail: bool) -> Ty {
        let cond = self.expr(&i.cond);
        self.flow(codes::TYPE_MISMATCH, i.cond.anchor(), "if condition", &cond, &Ty::Bool);
        let Some(otherwise) = &i.otherwise else {
            let then = self.block(&i.then, false);
            self.flow(
                codes::IF_WITHOUT_ELSE,
                i.span,
                "An if without else yields () when the condition is false, so its branch must be ()",
                &then,
                &Ty::Unit,
            );
            return Ty::Unit;
        };
        if tail {
            self.tail_sites.push(TailSite { key: i.span, at: i.span, kind: SiteKind::If });
            self.block(&i.then, true);
            match otherwise {
                Else::Block(b) => {
                    self.block(b, true);
                }
                Else::If(inner) if inner.otherwise.is_some() => {
                    self.if_(inner, true);
                }
                Else::If(inner) => {
                    let t = self.if_(inner, false);
                    self.push_tail(inner.span, t);
                }
            }
            self.tail_sites.pop();
            return Ty::Never;
        }
        let then = self.block(&i.then, false);
        let other = match otherwise {
            Else::Block(b) => self.block(b, false),
            Else::If(inner) => self.if_(inner, false),
        };
        match self.store.join(&then, &other) {
            Ok(t) => t,
            Err(m) => {
                self.check(
                    codes::TYPE_MISMATCH,
                    i.span,
                    "The branches of this if disagree",
                    Err(m),
                );
                Ty::Unknown
            }
        }
    }

    fn binary(&mut self, op: BinaryOp, left: &Expr, right: &Expr, at: Span) -> Ty {
        let l = self.expr(left);
        let r = self.expr(right);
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
                } else if self.store.contains_var(&l) {
                    self.deferred_compare.push((l, at));
                }
                Ty::Bool
            }
            _ => {
                let context = format!("{sym} operand");
                self.flow(codes::TYPE_MISMATCH, left.anchor(), &context, &l, &Ty::Int);
                self.flow(codes::TYPE_MISMATCH, right.anchor(), &context, &r, &Ty::Int);
                if matches!(op, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul) {
                    Ty::Int
                } else {
                    Ty::Bool
                }
            }
        }
    }

    fn member(&mut self, object: &Expr, name: &str, at: Span) -> Ty {
        if let Some(t) = self.qualified_ctor(object, name, at) {
            return t;
        }
        let o = self.expr(object);
        let o = self.store.prune(&o);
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
                // No effect has this operation: a field of a record (§2.3).
                if candidates.is_empty() {
                    return self.field(&o, name, at);
                }
                let [only] = candidates.as_slice() else {
                    self.incomplete(
                        format!("Cannot tell which effect's {name} this selects; annotate the receiver with its effect"),
                        at,
                    );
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
        let Some(op) = self.effects.get(&effect).and_then(|e| e.op(name)).cloned() else {
            self.error(codes::UNKNOWN_OPERATION, format!("{effect} has no operation {name}"), at);
            return Ty::Unknown;
        };
        // Through the default route the request needs an implementation of the effect;
        // through a live reference it goes to that installation (§5).
        let ambient = matches!(o, Ty::Effect(_)).then_some(effect);
        // An operation without parameters executes when selected.
        if op.params.is_empty() {
            if let Some(effect) = &ambient {
                self.require(effect);
            }
            return op.answer;
        }
        let req = self.store.req();
        if let Some(effect) = ambient {
            self.store.reqs.add(req, [effect]);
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

    fn is_prelude_err(&self, callee: &Expr) -> bool {
        matches!(&callee.kind, ExprKind::Var(n) if n == "Err")
            && self.scope.lookup("Err").is_none()
            && !self.decls.contains_key("Err")
    }

    fn call(&mut self, callee: &Expr, args: &[Arg], at: Span, capture: bool) -> Ty {
        if self.is_prelude_err(callee) {
            return self.err(args, at);
        }
        let c = self.expr(callee);
        let c = self.store.prune(&c);
        let holes = args.iter().filter(|a| matches!(a, Arg::Hole(_))).count();
        let arg_tys: Vec<Option<(Ty, Span)>> = args
            .iter()
            .map(|a| match a {
                Arg::Expr(x) => Some((self.expr(x), x.anchor())),
                Arg::Hole(_) => None,
            })
            .collect();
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
                    answer: h.answer.clone(),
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
        // An operation argument goes to a handler, which may keep it.
        if matches!(callee.kind, ExprKind::Member { .. }) {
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
            self.flow(codes::TYPE_MISMATCH, *span, &context, ty, param);
        }
        if holes > 0 {
            // A partial application runs nothing until it is called.
            let req = req.unwrap_or_else(|| self.store.req());
            return Ty::func(rest, ret, req);
        }
        if let Some(req) = req {
            self.require_row(req);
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

    fn with(&mut self, w: &With) -> Ty {
        let impl_ty = self.expr(&w.implementation);
        let impl_ty = self.store.prune(&impl_ty);
        let at = w.implementation.anchor();
        let (effect, answer) = match &impl_ty {
            Ty::Config(c) => {
                self.require_row(c.deps);
                (Some(c.effect.clone()), c.answer.clone())
            }
            Ty::Handler(h) => {
                self.require_row(h.deps);
                if !h.params.is_empty() {
                    let message = format!(
                        "{} expects {} configuration argument(s); write {}(...)",
                        h.name,
                        h.params.len(),
                        h.name
                    );
                    self.error(codes::HANDLER, message, at);
                }
                (Some(h.effect.clone()), h.answer.clone())
            }
            Ty::Live(effect) => (Some(effect.clone()), None),
            Ty::Never | Ty::Unknown => (None, None),
            Ty::Var(_) => {
                self.incomplete(
                    "The implementation supplied here has a generic type; which effect it handles is not checked",
                    at,
                );
                (None, None)
            }
            other => {
                let message = format!(
                    "with expects a configured implementation or live reference, got {}",
                    self.fmt(other)
                );
                self.error(codes::HANDLER, message, at);
                (None, None)
            }
        };
        self.scope.push();
        if let Some(alias) = &w.alias {
            let ty = effect.clone().map_or(Ty::Unknown, Ty::Live);
            self.scope.define(&alias.name, ty, false);
        }
        let body = self.scoped_req(effect.as_deref(), |this| this.expr(&w.body));
        self.scope.pop();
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

    fn match_(&mut self, m: &Match, span: Span, tail: bool) -> Ty {
        let scrutinee = self.expr(&m.scrutinee);
        let known = self.known_rows(std::slice::from_ref(&scrutinee));
        let mut result = Ty::Never;
        let mut patterns_ok = true;
        for arm in &m.arms {
            self.scope.push();
            patterns_ok &= self.pattern(&arm.pattern, &scrutinee);
            self.check_binders(std::slice::from_ref(&arm.pattern), arm.span);
            if tail {
                let at = arm.body.anchor();
                self.tail_sites.push(TailSite { key: span, at, kind: SiteKind::Arm });
                self.tail(&arm.body);
                self.tail_sites.pop();
            } else {
                let body = self.expr(&arm.body);
                match self.store.join(&result, &body) {
                    Ok(t) => result = t,
                    Err(mm) => {
                        let context = "This match arm disagrees with the earlier arms";
                        self.check(codes::TYPE_MISMATCH, arm.body.anchor(), context, Err(mm));
                    }
                }
            }
            self.scope.pop();
        }
        if patterns_ok && !m.arms.is_empty() {
            let rows: Vec<Vec<&telos_syntax::ast::Pattern>> =
                m.arms.iter().map(|a| vec![&a.pattern]).collect();
            let all: Vec<&telos_syntax::ast::Pattern> = m.arms.iter().map(|a| &a.pattern).collect();
            let ctors = self.typed_ctors(std::slice::from_ref(&scrutinee), &all, span, &known);
            match coverage::analyze(&rows, &ctors, false) {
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
}
