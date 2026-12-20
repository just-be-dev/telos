//! Desugaring the checker applies before it checks, and the runtime loads the result
//! (see [`crate::admit`]):
//!
//! - **Interface inclusion** (spec §5.6.5): an effect's operations are its own plus,
//!   transitively, those of the interfaces it includes, type arguments substituted.
//!   The inclusion graph is kept for projections and row discharge.
//! - **Implementation expressions** (spec §6.1.5–§6.1.7): `impl E { ... }` in
//!   expression position becomes a declaration with a made-up name whose parameters
//!   are the local bindings it captures, and the expression a call to it with those
//!   bindings (a fresh configuration per evaluation, installed freshly by each
//!   `given`). `impl(params) for E { ... }` becomes a reference to the declaration.
//! - **Spreads** (spec §6.1.2): `..base` and `..Effect` before the first clause add, for
//!   each operation without a clause, a clause forwarding the request to `base` or to
//!   the outer `Effect` evidence; the forwarded request is checked like a written one.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use telos_core::{Code, Diagnostic, Phase, Span};
use telos_syntax::ast::{
    Arg, Block, Clause, Decl, EffectDecl, Else, Expr, ExprKind, Ident, ImplDecl, ImplKind,
    LoopKind, OpCase, Param, Pattern, PatternKind, Program, RecordEntry, Selector, Stmt, StmtKind,
    TRAVERSAL_SOURCE, TRAVERSAL_STATE, Traversal, Type, TypeKind,
};

use crate::codes;
pub(crate) mod constructors;
mod rows;

/// A program after [`lift`].
pub(crate) struct Lifted {
    pub(crate) members: crate::checker::members::Expansion,
    pub(crate) program: Program,
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// Each effect's transitively included interfaces (§5.6.5), in expansion order.
    pub(crate) includes: BTreeMap<String, Vec<String>>,
    /// The declarations of the traversal prelude linked into the program.
    pub(crate) library: Vec<String>,
}

/// Desugar `program` (see the module documentation). Idempotent.
pub(crate) fn lift(program: &Program) -> Lifted {
    let mut out = Lifted {
        members: Default::default(),
        program: program.clone(),
        diagnostics: Vec::new(),
        includes: BTreeMap::new(),
        library: Vec::new(),
    };
    out.library = telos_syntax::library::link_iterate(&mut out.program);
    expand_inclusions(&mut out);
    rows::expand(&mut out);
    constructors::expand(&mut out.program, &mut out.diagnostics);
    lift_expressions(&mut out);
    expand_spreads(&mut out);
    out
}

/// The requests of a `for` loop over evidence (spec §2.2): `Iterate.Start(#source)`
/// and `Iterate.Next(#source, #state)`, both anchored at the `for` keyword so the
/// checker records one resolution site for the loop and routes them alike.
fn traversal_requests(keyword: Span) -> Traversal {
    let node = |kind| Expr { kind, span: keyword };
    let var = |n: &str| node(ExprKind::Var(n.to_owned()));
    let request = |op: &str, args: Vec<Expr>| {
        let callee = node(ExprKind::Member {
            object: Box::new(var(telos_syntax::library::ITERATE)),
            name: Ident { name: op.to_owned(), span: keyword },
        });
        node(ExprKind::Call {
            callee: Box::new(callee),
            args: args.into_iter().map(Arg::Expr).collect(),
            open: keyword,
        })
    };
    Traversal {
        anchor: keyword,
        start: request("Start", vec![var(TRAVERSAL_SOURCE)]),
        next: request("Next", vec![var(TRAVERSAL_SOURCE), var(TRAVERSAL_STATE)]),
    }
}

pub(crate) fn error(code: Code, message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::error(Phase::Check, code, message).with_span(span)
}

// --- interface inclusion ------------------------------------------------------

/// An effect's operations after inclusion, each with the interface declaring it.
type Expanded = Vec<(OpCase, String)>;

fn expand_inclusions(out: &mut Lifted) {
    let effects: HashMap<String, EffectDecl> = out
        .program
        .decls
        .iter()
        .filter_map(|d| match d {
            Decl::Effect(e) => Some((e.name.name.clone(), e.clone())),
            _ => None,
        })
        .collect();
    let mut done: HashMap<String, Option<(Expanded, Vec<String>)>> = HashMap::new();
    // Source order, so a cycle is reported from its first declaration.
    let names: Vec<String> = out
        .program
        .decls
        .iter()
        .filter_map(|d| match d {
            Decl::Effect(e) => Some(e.name.name.clone()),
            _ => None,
        })
        .collect();
    for name in names {
        let mut path = Vec::new();
        expand_effect(&name, &effects, &mut done, &mut path, &mut out.diagnostics);
    }
    for decl in &mut out.program.decls {
        let Decl::Effect(e) = decl else { continue };
        if e.includes.is_empty() {
            continue;
        }
        let Some(Some((ops, included))) = done.get(&e.name.name) else { continue };
        e.cases = ops.iter().map(|(c, _)| c.clone()).collect();
        out.includes.insert(e.name.name.clone(), included.clone());
    }
}

// Both paths must start at the same declaration. Substituted arguments
// can be written at different include sites, so their spans need not agree.
fn same_operation(left: &OpCase, right: &OpCase) -> bool {
    fn types(a: &[Type], b: &[Type]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
    }
    fn same(a: &Type, b: &Type) -> bool {
        match (&a.kind, &b.kind) {
            (TypeKind::Name { name: x, args: xs }, TypeKind::Name { name: y, args: ys }) => {
                x.name == y.name && types(xs, ys)
            }
            (TypeKind::Tuple(xs), TypeKind::Tuple(ys))
            | (TypeKind::Union(xs), TypeKind::Union(ys)) => types(xs, ys),
            (
                TypeKind::Record { fields: xs, rest: x },
                TypeKind::Record { fields: ys, rest: y },
            ) => {
                x.as_ref().map(Ident::as_str) == y.as_ref().map(Ident::as_str)
                    && xs.len() == ys.len()
                    && xs
                        .iter()
                        .zip(ys)
                        .all(|(f, g)| f.name.name == g.name.name && same(&f.ty, &g.ty))
            }
            // Keep unresolved holes and computation rows distinct.
            _ => a == b,
        }
    }
    left.name == right.name
        && left.params.len() == right.params.len()
        && left
            .params
            .iter()
            .zip(&right.params)
            .all(|(x, y)| x.name == y.name && same(&x.ty, &y.ty))
        && match (&left.answer, &right.answer) {
            (Some(x), Some(y)) => same(x, y),
            (None, None) => true,
            _ => false,
        }
}

fn expand_effect(
    name: &str,
    effects: &HashMap<String, EffectDecl>,
    done: &mut HashMap<String, Option<(Expanded, Vec<String>)>>,
    path: &mut Vec<String>,
    diags: &mut Vec<Diagnostic>,
) -> Option<(Expanded, Vec<String>)> {
    if let Some(d) = done.get(name) {
        return d.clone();
    }
    let decl = effects.get(name)?;
    path.push(name.to_owned());
    let mut ops: Expanded = decl.cases.iter().map(|c| (c.clone(), name.to_owned())).collect();
    let mut included: Vec<String> = Vec::new();
    let mut failed = false;
    for inc in &decl.includes {
        let target = &inc.name.name;
        if let Some(at) = path.iter().position(|p| p == target) {
            let cycle = path[at..].join(" -> ");
            diags.push(error(
                codes::INCLUSION,
                format!("Interface inclusion is cyclic: {cycle} -> {target} (spec §5.6.5)"),
                inc.span,
            ));
            failed = true;
            continue;
        }
        let Some(inner) = effects.get(target) else {
            diags.push(error(
                codes::UNKNOWN_EFFECT,
                format!("{name} includes unknown effect {target}"),
                inc.name.span,
            ));
            failed = true;
            continue;
        };
        if inner.type_params.len() != inc.args.len() {
            diags.push(error(
                codes::UNKNOWN_TYPE,
                format!(
                    "{target} takes {} type argument(s) but ..{target} gives {}",
                    inner.type_params.len(),
                    inc.args.len()
                ),
                inc.span,
            ));
            failed = true;
            continue;
        }
        let Some((inner_ops, inner_included)) = expand_effect(target, effects, done, path, diags)
        else {
            failed = true;
            continue;
        };
        let subst: HashMap<&str, &Type> =
            inner.type_params.iter().map(|p| p.name.as_str()).zip(inc.args.iter()).collect();
        for (case, origin) in inner_ops {
            let case = OpCase {
                params: case
                    .params
                    .iter()
                    .map(|p| telos_syntax::ast::OpParam {
                        ty: substitute(&p.ty, &subst),
                        ..p.clone()
                    })
                    .collect(),
                answer: case.answer.as_ref().map(|t| substitute(t, &subst)),
                ..case
            };
            match ops.iter().find(|(c, _)| c.name.name == case.name.name) {
                // A diamond: the same nominal operation along two paths.
                Some((c, o)) if *o == origin && same_operation(c, &case) => {}
                Some((_, o)) => {
                    diags.push(error(
                        codes::INCLUSION,
                        format!(
                            "{name} has two operations named {} ({o}.{op} and {origin}.{op}); qualified clauses are not supported by this implementation",
                            case.name.name,
                            op = case.name.name
                        ),
                        inc.span,
                    ));
                    failed = true;
                }
                None => ops.push((case, origin)),
            }
        }
        for e in std::iter::once(target.clone()).chain(inner_included) {
            if !included.contains(&e) {
                included.push(e);
            }
        }
    }
    path.pop();
    let result = (!failed).then_some((ops, included));
    done.insert(name.to_owned(), result.clone());
    result
}

pub(crate) fn substitute(t: &Type, subst: &HashMap<&str, &Type>) -> Type {
    if subst.is_empty() {
        return t.clone();
    }
    let kind = match &t.kind {
        TypeKind::Name { name, args } if args.is_empty() => match subst.get(name.name.as_str()) {
            Some(to) => return (*to).clone(),
            None => t.kind.clone(),
        },
        TypeKind::Name { name, args } => TypeKind::Name {
            name: name.clone(),
            args: args.iter().map(|a| substitute(a, subst)).collect(),
        },
        TypeKind::Tuple(items) => {
            TypeKind::Tuple(items.iter().map(|a| substitute(a, subst)).collect())
        }
        TypeKind::Union(items) => {
            TypeKind::Union(items.iter().map(|a| substitute(a, subst)).collect())
        }
        TypeKind::Record { fields, rest } => TypeKind::Record {
            fields: fields
                .iter()
                .map(|f| telos_syntax::ast::FieldType {
                    name: f.name.clone(),
                    ty: substitute(&f.ty, subst),
                })
                .collect(),
            rest: rest.clone(),
        },
        TypeKind::Fn { params, ret, requires } => TypeKind::Fn {
            params: params.iter().map(|a| substitute(a, subst)).collect(),
            ret: ret.as_ref().map(|r| Box::new(substitute(r, subst))),
            requires: requires.clone(),
        },
        TypeKind::Full { payload, rows } => {
            TypeKind::Full { payload: Box::new(substitute(payload, subst)), rows: rows.clone() }
        }
        TypeKind::Hole | TypeKind::Spread(_) => t.kind.clone(),
    };
    Type { kind, span: t.span }
}

// --- spreads ------------------------------------------------------------------

fn expand_spreads(out: &mut Lifted) {
    let ops: HashMap<String, Vec<(Ident, usize)>> = out
        .program
        .decls
        .iter()
        .filter_map(|d| match d {
            Decl::Effect(e) => Some((
                e.name.name.clone(),
                e.cases.iter().map(|c| (c.name.clone(), c.params.len())).collect(),
            )),
            _ => None,
        })
        .collect();
    for decl in &mut out.program.decls {
        let Decl::Impl(d) = decl else { continue };
        if d.spreads.is_empty() {
            continue;
        }
        let Some(effect_ops) = ops.get(&d.effect.name) else { continue };
        let spreads = std::mem::take(&mut d.spreads);
        if let Some(s) = spreads.iter().find(|s| s.name.starts_with(char::is_lowercase))
            && !d.params.iter().any(|p| p.name.name == s.name)
        {
            out.diagnostics.push(error(
                codes::UNKNOWN_NAME,
                format!(
                    "..{} spreads {}, which is not a parameter of {}",
                    s.name,
                    s.name,
                    d.display_name()
                ),
                s.span,
            ));
            continue;
        }
        let Some(source) = spreads.first() else { continue };
        if spreads.len() > 1 {
            out.diagnostics.push(error(
                codes::HANDLER,
                format!(
                    "{} spreads more than one source; only one spread is supported by this implementation",
                    d.display_name()
                ),
                spreads[1].span,
            ));
            continue;
        }
        for (op, arity) in effect_ops {
            if d.clauses.iter().any(|c| c.op.name == op.name) {
                continue;
            }
            d.clauses.push(forwarding_clause(source, op, *arity));
        }
    }
}

/// `Op(#0, ...) => source.Op(#0, ...)`, at the spread.
fn forwarding_clause(source: &Ident, op: &Ident, arity: usize) -> Clause {
    let at = source.span;
    let names: Vec<String> = (0..arity).map(|i| format!("#spread{i}")).collect();
    let patterns = names
        .iter()
        .map(|n| Pattern { kind: PatternKind::Bind(Ident { name: n.clone(), span: at }), span: at })
        .collect();
    let member = Expr {
        kind: ExprKind::Member {
            object: Box::new(Expr { kind: ExprKind::Var(source.name.clone()), span: at }),
            name: Ident { name: op.name.clone(), span: at },
        },
        span: at,
    };
    let body = if arity == 0 {
        member
    } else {
        let args = names
            .iter()
            .map(|n| Arg::Expr(Expr { kind: ExprKind::Var(n.clone()), span: at }))
            .collect();
        Expr { kind: ExprKind::Call { callee: Box::new(member), args, open: at }, span: at }
    };
    Clause { op: Ident { name: op.name.clone(), span: at }, patterns, resume: None, body, span: at }
}

// --- implementation expressions ---------------------------------------------

fn lift_expressions(out: &mut Lifted) {
    let decls = std::mem::take(&mut out.program.decls);
    let mut result = Vec::with_capacity(decls.len());

    for mut decl in decls {
        let mut w = Walker::default();
        match &mut decl {
            Decl::Fn(d) => {
                w.type_params.clone_from(&d.type_params);
                w.params(&d.params);
                w.stmts(&mut d.body.stmts);
            }
            Decl::Impl(d) => {
                w.type_params.clone_from(&d.type_params);
                w.impl_body(d);
            }
            Decl::Machine(d) => {
                w.params(&d.params);
                w.stmts(&mut d.init);
                w.expr(&mut d.initial);
                for c in &mut d.clauses {
                    let mark = w.scope.len();
                    w.pattern(&c.state);
                    for p in &c.patterns {
                        w.pattern(p);
                    }
                    w.expr(&mut c.body);
                    w.scope.truncate(mark);
                }
            }
            Decl::Effect(_) | Decl::Error(_) | Decl::ErrorSet(_) | Decl::Type(_) => {}
        }
        result.push(decl);
        result.extend(w.lifted.into_iter().map(Decl::Impl));
        out.diagnostics.append(&mut w.diagnostics);
    }
    out.program.decls = result;
}

#[derive(Default)]
struct Walker {
    /// The enclosing declaration's type parameters.
    type_params: Vec<Ident>,
    /// Local bindings in scope, innermost last, with whether each is `mut`.
    scope: Vec<(String, bool)>,
    /// The names mentioned inside each implementation expression being walked.
    mentions: Vec<HashSet<String>>,
    lifted: Vec<ImplDecl>,
    diagnostics: Vec<Diagnostic>,
}

impl Walker {
    fn bind(&mut self, name: &str, mutable: bool) {
        self.scope.push((name.to_owned(), mutable));
    }

    fn mention(&mut self, name: &str) {
        if let Some(m) = self.mentions.last_mut() {
            m.insert(name.to_owned());
        }
    }

    fn params(&mut self, params: &[Param]) {
        for p in params {
            self.bind(&p.name.name, false);
        }
    }

    fn pattern(&mut self, p: &Pattern) {
        match &p.kind {
            PatternKind::Wild | PatternKind::Lit(_) | PatternKind::Range { .. } => {}
            PatternKind::Bind(n) => self.bind(&n.name, false),
            PatternKind::Ctor { name, args } => {
                if let Some(k) = name.label() {
                    self.bind(k, false);
                }
                for item in args {
                    self.pattern(item);
                }
            }
            PatternKind::Tuple(items) | PatternKind::Request { args: items, .. } => {
                for i in items {
                    self.pattern(i);
                }
            }
            PatternKind::Alias { pattern, name, .. } => {
                self.pattern(pattern);
                self.bind(&name.name, false);
            }
            PatternKind::Or(alts) => {
                if let Some(first) = alts.first() {
                    self.pattern(first);
                }
            }
            PatternKind::Record { fields, rest } => {
                for f in fields {
                    match &f.pattern {
                        Some(p) => self.pattern(p),
                        None => self.bind(&f.name.name, false),
                    }
                }
                if let Some(r) = rest {
                    self.bind(&r.name, false);
                }
            }
        }
    }

    fn stmts(&mut self, stmts: &mut [Stmt]) {
        let mark = self.scope.len();
        for s in stmts {
            match &mut s.kind {
                StmtKind::Let { name, mutable, init, .. } => {
                    self.expr(init);
                    self.bind(&name.name, *mutable);
                }
                StmtKind::LetPattern { pattern, init } => {
                    self.expr(init);
                    self.pattern(pattern);
                }
                StmtKind::Assign { name, value } => {
                    self.mention(&name.name);
                    self.expr(value);
                }
                StmtKind::SetField { root, path, value } => {
                    self.mention(&root.name);
                    for selector in path {
                        if let Selector::Index { index, .. } = selector {
                            self.expr(index);
                        }
                    }
                    self.expr(value);
                }
                StmtKind::Expr(e) => self.expr(e),
            }
        }
        self.scope.truncate(mark);
    }

    fn impl_body(&mut self, d: &mut ImplDecl) {
        let mark = self.scope.len();
        self.params(&d.params);
        for s in &d.spreads {
            self.mention(&s.name);
        }
        // Setup bindings stay in scope for the clauses.
        let init_mark = self.scope.len();
        for s in &mut d.init {
            match &mut s.kind {
                StmtKind::Let { name, mutable, init, .. } => {
                    self.expr(init);
                    self.bind(&name.name, *mutable);
                }
                StmtKind::LetPattern { pattern, init } => {
                    self.expr(init);
                    self.pattern(pattern);
                }
                StmtKind::Assign { name, value } => {
                    self.mention(&name.name);
                    self.expr(value);
                }
                StmtKind::SetField { root, path, value } => {
                    self.mention(&root.name);
                    for selector in path {
                        if let Selector::Index { index, .. } = selector {
                            self.expr(index);
                        }
                    }
                    self.expr(value);
                }
                StmtKind::Expr(e) => self.expr(e),
            }
        }
        debug_assert!(self.scope.len() >= init_mark);
        for c in &mut d.clauses {
            let m = self.scope.len();
            for p in &c.patterns {
                self.pattern(p);
            }
            if let Some(r) = &c.resume
                && r.name != "_"
            {
                self.bind(&r.name, false);
            }
            self.expr(&mut c.body);
            self.scope.truncate(m);
        }
        if let Some(c) = &mut d.completion {
            let m = self.scope.len();
            self.pattern(&c.pattern);
            self.expr(&mut c.body);
            self.scope.truncate(m);
        }
        self.scope.truncate(mark);
    }

    fn block(&mut self, b: &mut telos_syntax::ast::Block) {
        self.stmts(&mut b.stmts);
    }

    fn expr(&mut self, e: &mut Expr) {
        match &mut e.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::TypePath(..)
            | ExprKind::Unit
            | ExprKind::Continue
            | ExprKind::Incoming { .. }
            | ExprKind::Evidence(_) => {}
            ExprKind::Var(name) => {
                let name = name.clone();
                self.mention(&name);
            }
            ExprKind::Interp(parts) => {
                for p in parts {
                    if let telos_syntax::ast::InterpPart::Expr(x) = p {
                        self.expr(x);
                    }
                }
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Provision(items) => {
                for i in items {
                    self.expr(i);
                }
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::Lambda(l) => {
                let mark = self.scope.len();
                self.params(&l.params);
                self.block(&mut l.body);
                self.scope.truncate(mark);
            }
            ExprKind::If(i) => self.if_expr(i),
            ExprKind::Negate(x)
            | ExprKind::Member { object: x, .. }
            | ExprKind::Propagate { operand: x, .. }
            | ExprKind::Forward { operand: x, .. }
            | ExprKind::Absent { operand: x, .. }
            | ExprKind::OptionalMember { object: x, .. }
            | ExprKind::Request(x, _) => self.expr(x),
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index { object: left, index: right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Coalesce { value, fallback, .. } => {
                self.expr(value);
                self.expr(fallback);
            }
            ExprKind::Call { callee, args, .. } => {
                self.expr(callee);
                for a in args {
                    if let Arg::Expr(a) = a {
                        self.expr(a);
                    }
                }
            }
            ExprKind::With(w) => {
                self.expr(&mut w.implementation);
                let mark = self.scope.len();
                if let Some(a) = &w.alias {
                    self.bind(&a.name, false);
                }
                self.expr(&mut w.body);
                self.scope.truncate(mark);
            }
            ExprKind::Match(m) => {
                self.expr(&mut m.scrutinee);
                self.arms(&mut m.arms);
            }
            ExprKind::Catch { operand, arms, .. } => {
                self.expr(operand);
                self.arms(arms);
            }
            ExprKind::CausedBy { error, cause, .. } => {
                self.expr(error);
                self.expr(cause);
            }
            ExprKind::Record(entries) => {
                for entry in entries {
                    match entry {
                        RecordEntry::Field { value, .. } | RecordEntry::Spread(value) => {
                            self.expr(value);
                        }
                    }
                }
            }
            ExprKind::Loop(l) => {
                let mark = self.scope.len();
                let keyword = Span::new(e.span.start, e.span.start.saturating_add(3));
                match &mut l.kind {
                    LoopKind::Loop => {}
                    LoopKind::While(c) => self.expr(c),
                    LoopKind::For { binder, items, traversal } => {
                        self.expr(items);
                        if traversal.is_none() {
                            *traversal = Some(Box::new(traversal_requests(keyword)));
                        }
                        self.pattern(binder);
                    }
                }
                self.block(&mut l.body);
                self.scope.truncate(mark);
            }
            ExprKind::Break(v) | ExprKind::Return(v) => {
                if let Some(v) = v {
                    self.expr(v);
                }
            }
            ExprKind::Impl(_) => {
                let replacement = self.lift(e);
                *e = replacement;
            }
        }
    }

    fn arms(&mut self, arms: &mut [telos_syntax::ast::MatchArm]) {
        for arm in arms {
            let mark = self.scope.len();
            self.pattern(&arm.pattern);
            if let Some(g) = &mut arm.guard {
                self.expr(g);
            }
            self.expr(&mut arm.body);
            self.scope.truncate(mark);
        }
    }

    fn if_expr(&mut self, i: &mut telos_syntax::ast::If) {
        self.expr(&mut i.cond);
        self.block(&mut i.then);
        match &mut i.otherwise {
            Some(Else::Block(b)) => self.block(b),
            Some(Else::If(next)) => self.if_expr(next),
            None => {}
        }
    }

    /// Lift the implementation expression `e` to a declaration; returns what replaces it.
    fn lift(&mut self, e: &mut Expr) -> Expr {
        let at = e.span;
        let ExprKind::Impl(d) = &mut e.kind else { unreachable!("lift of a non-impl") };
        let mut decl = std::mem::replace(
            d,
            Box::new(ImplDecl {
                row: None,
                kind: ImplKind::Expression,
                name: Ident { name: String::new(), span: at },
                params: Vec::new(),
                type_params: Vec::new(),
                effect: Ident { name: String::new(), span: at },
                effect_args: Vec::new(),
                requires: None,
                spreads: Vec::new(),
                init: Vec::new(),
                clauses: Vec::new(),
                completion: None,
                span: at,
            }),
        );
        // The bindings visible here, innermost binding of each name.
        let visible: Vec<(String, bool)> = {
            let mut seen = BTreeSet::new();
            let mut out = Vec::new();
            for (n, m) in self.scope.iter().rev() {
                if seen.insert(n.clone()) {
                    out.push((n.clone(), *m));
                }
            }
            out.reverse();
            out
        };
        self.mentions.push(HashSet::new());
        let outer_scope = std::mem::take(&mut self.scope);
        self.impl_body(&mut decl);
        self.scope = outer_scope;
        let mentioned = self.mentions.pop().unwrap_or_default();
        // A capture is a mention of the enclosing scope too.
        for n in &mentioned {
            self.mention(n);
        }
        let own: HashSet<&str> = decl.params.iter().map(|p| p.name.name.as_str()).collect();
        let captures: Vec<(String, bool)> = visible
            .into_iter()
            .filter(|(n, _)| mentioned.contains(n) && !own.contains(n.as_str()))
            .collect();
        let display = decl.display_name();
        if let Some((n, _)) = captures.iter().find(|(_, m)| *m) {
            self.diagnostics.push(error(
                codes::HANDLER,
                format!(
                    "{display} captures the mutable binding {n}; an implementation expression may capture only immutable bindings in this implementation"
                ),
                at,
            ));
            return Expr { kind: ExprKind::Unit, span: at };
        }
        let var = |name: &str| Expr { kind: ExprKind::Var(name.to_owned()), span: at };
        let name = decl.name.name.clone();
        let replacement = if decl.params.is_empty() {
            // `impl E { ... }`: a configuration, made with the captured bindings.
            decl.params = captures
                .iter()
                .map(|(n, _)| Param {
                    name: Ident { name: n.clone(), span: at },
                    ty: None,
                    span: at,
                })
                .collect();
            decl.type_params.clone_from(&self.type_params);
            let args = captures.iter().map(|(n, _)| Arg::Expr(var(n))).collect();
            Expr { kind: ExprKind::Call { callee: Box::new(var(&name)), args, open: at }, span: at }
        } else if captures.is_empty() {
            var(&name)
        } else {
            let names: Vec<&str> = captures.iter().map(|(n, _)| n.as_str()).collect();
            self.diagnostics.push(error(
                codes::HANDLER,
                format!(
                    "{display} takes parameters and captures local bindings ({}); a parameterized implementation expression capturing locals is not supported by this implementation",
                    names.join(", ")
                ),
                at,
            ));
            return Expr { kind: ExprKind::Unit, span: at };
        };
        self.lifted.push(*decl);
        replacement
    }
}

// --- routed requirements -----------------------------------------------------

/// Elaborate each call or request whose evidence the checker routed (spec §5.6.1):
/// its operands are evaluated first, then it runs inside its layers, the first
/// innermost. A canonical layer installs the implementation; a rebinding layer
/// rebinds, for one effect only, evidence captured where a body started (the body of
/// a `given`, a function or an implementation clause):
///
/// ```text
/// fn f() requires Display<Int> {         fn f() { let #ev0 = <evidence Display>
///     Display.Show(1) with optd     =>        { let #a0 = 1; Display.Show(#a0) with #ev0 only Display } with optd
/// }                                       }
/// ```
pub(crate) fn install_canonical(
    mut program: Program,
    wraps: &[crate::report::CanonicalWrap],
) -> Program {
    use crate::report::{EvidenceLayer, EvidenceSource};
    if wraps.is_empty() {
        return program;
    }
    // The evidence to capture at the start of each body, with the names bound to it.
    let mut names: HashMap<EvidenceSource, String> = HashMap::new();
    let mut captures: HashMap<Span, Vec<(String, String)>> = HashMap::new();
    for w in wraps {
        for layer in &w.layers {
            let EvidenceLayer::Rebind { source, .. } = layer else { continue };
            if names.contains_key(source) {
                continue;
            }
            let name = format!("#ev{}", names.len());
            let entry = match source {
                EvidenceSource::With(anchor, _) | EvidenceSource::Incoming(anchor, _) => *anchor,
            };
            let from = match source {
                EvidenceSource::With(_, slot) | EvidenceSource::Incoming(_, slot) => slot,
            };
            captures.entry(entry).or_default().push((name.clone(), from.to_owned()));
            names.insert(source.clone(), name);
        }
    }
    let by_span: HashMap<Span, &[EvidenceLayer]> =
        wraps.iter().map(|w| (w.span, w.layers.as_slice())).collect();
    let capture_stmts = |at: Span, list: &[(String, String)]| -> Vec<Stmt> {
        list.iter()
            .map(|(name, effect)| Stmt {
                kind: StmtKind::Let {
                    name: Ident { name: name.clone(), span: at },
                    mutable: false,
                    ty: None,
                    init: Expr { kind: ExprKind::Evidence(effect.clone()), span: at },
                },
                span: at,
            })
            .collect()
    };
    let mut temps = 0usize;
    let mut wrap = |e: &mut Expr| {
        // A loop whose evidence is the standard implementation for its source runs
        // the runtime's built-in traversal (iteration design D.9).
        if let ExprKind::Loop(l) = &mut e.kind
            && let LoopKind::For { traversal, .. } = &mut l.kind
            && let Some(t) = traversal
        {
            if by_span.get(&t.anchor).copied().is_some_and(builtin_traversal) {
                *traversal = None;
            }
            return;
        }
        if let ExprKind::Lambda(l) = &mut e.kind
            && let Some(list) = captures.get(&l.body.span)
        {
            let mut stmts = capture_stmts(l.body.span, list);
            stmts.append(&mut l.body.stmts);
            l.body.stmts = stmts;
        }
        // A `given` whose installation is rebound: capture it where its body starts.
        if let ExprKind::With(w) = &mut e.kind
            && let Some(list) = captures.get(&w.with_span)
        {
            let at = w.body.span;
            let body = std::mem::replace(&mut w.body, Expr { kind: ExprKind::Unit, span: at });
            let mut stmts = capture_stmts(at, list);
            stmts.push(Stmt { kind: StmtKind::Expr(body), span: at });
            w.body = Expr { kind: ExprKind::Block(Block { stmts, span: at }), span: at };
            return;
        }
        if let Some([EvidenceLayer::Adapter { arity, mapping }]) = by_span.get(&e.anchor()).copied()
        {
            adapt_callback(e, *arity, mapping);
            return;
        }
        if !matches!(e.kind, ExprKind::Call { .. } | ExprKind::Member { .. }) {
            return;
        }
        let Some(layers) = by_span.get(&e.anchor()) else { return };
        // The concrete interface is hidden here. Read only the evidence
        // selected for this invocation, never a nearer concrete installation.
        if layers.iter().any(|l| {
            matches!(l, EvidenceLayer::Rebind { effect: slot, .. } | EvidenceLayer::Forward { slot, .. }
                if slot == telos_syntax::prelude::PERFORM_SLOT)
        }) && let ExprKind::Call { callee, .. } = &mut e.kind
        {
            callee.kind = ExprKind::Var(telos_syntax::prelude::PERFORM_SLOT.into());
        }
        let span = e.span;
        let at = Span { start: span.start, end: span.start };
        // Operands run outside the layers: only the call itself is routed.
        let mut lets = Vec::new();
        if let ExprKind::Call { args, .. } = &mut e.kind {
            for arg in args {
                let Arg::Expr(x) = arg else { continue };
                if matches!(
                    x.kind,
                    ExprKind::Var(_)
                        | ExprKind::Int(_)
                        | ExprKind::Float(_)
                        | ExprKind::Str(_)
                        | ExprKind::Bool(_)
                        | ExprKind::Unit
                ) {
                    continue;
                }
                let name = format!("#arg{temps}");
                temps += 1;
                let x_span = x.span;
                let value =
                    std::mem::replace(x, Expr { kind: ExprKind::Var(name.clone()), span: x_span });
                lets.push(Stmt {
                    kind: StmtKind::Let {
                        name: Ident { name, span: x_span },
                        mutable: false,
                        ty: None,
                        init: value,
                    },
                    span: x_span,
                });
            }
        }
        for layer in *layers {
            let mut alias = None;
            let (implementation, only) = match layer {
                EvidenceLayer::Adapter { .. } => unreachable!(),
                EvidenceLayer::Bind { name, alias: binding } => {
                    alias = Some(Ident { name: binding.clone(), span: at });
                    (name.clone(), None)
                }
                EvidenceLayer::Recursive { alias: target, slot } => {
                    // Only compiler-generated recursive links carry both
                    // an alias and a restricted slot with a unit operand.
                    let body = std::mem::replace(e, Expr { kind: ExprKind::Unit, span });
                    *e = Expr {
                        kind: ExprKind::With(Box::new(telos_syntax::ast::With {
                            body,
                            implementation: Expr { kind: ExprKind::Unit, span: at },
                            alias: Some(Ident { name: target.clone(), span: at }),
                            only: Some(slot.clone()),
                            with_span: at,
                        })),
                        span,
                    };
                    continue;
                }
                EvidenceLayer::Forward { alias, slot } => (alias.clone(), Some(slot.clone())),
                EvidenceLayer::Canonical(name) => (name.clone(), None),
                EvidenceLayer::Rebind { source, effect } => {
                    let Some(name) = names.get(source) else { continue };
                    (name.clone(), Some(effect.clone()))
                }
            };
            let body = std::mem::replace(e, Expr { kind: ExprKind::Unit, span });
            let implementation = Expr { kind: ExprKind::Var(implementation), span: at };
            let with = telos_syntax::ast::With { body, implementation, alias, with_span: at, only };
            *e = Expr { kind: ExprKind::With(Box::new(with)), span };
        }
        if !lets.is_empty() {
            let routed = std::mem::replace(e, Expr { kind: ExprKind::Unit, span });
            lets.push(Stmt { kind: StmtKind::Expr(routed), span });
            *e = Expr { kind: ExprKind::Block(Block { stmts: lets, span }), span };
        }
    };
    for decl in &mut program.decls {
        match decl {
            Decl::Fn(d) => {
                visit_stmts(&mut d.body.stmts, &mut wrap);
                if let Some(list) = captures.get(&d.body.span) {
                    let mut stmts = capture_stmts(d.body.span, list);
                    stmts.append(&mut d.body.stmts);
                    d.body.stmts = stmts;
                }
            }
            Decl::Impl(d) => {
                visit_stmts(&mut d.init, &mut wrap);
                for c in &mut d.clauses {
                    visit(&mut c.body, &mut wrap);
                    if let Some(list) = captures.get(&c.body.span) {
                        let at = c.body.span;
                        let body =
                            std::mem::replace(&mut c.body, Expr { kind: ExprKind::Unit, span: at });
                        let mut stmts = capture_stmts(at, list);
                        stmts.push(Stmt { kind: StmtKind::Expr(body), span: at });
                        c.body =
                            Expr { kind: ExprKind::Block(Block { stmts, span: at }), span: at };
                    }
                }
                if let Some(c) = &mut d.completion {
                    visit(&mut c.body, &mut wrap);
                }
            }
            Decl::Machine(d) => {
                visit_stmts(&mut d.init, &mut wrap);
                visit(&mut d.initial, &mut wrap);
                for c in &mut d.clauses {
                    visit(&mut c.body, &mut wrap);
                }
            }
            Decl::Effect(_) | Decl::Error(_) | Decl::ErrorSet(_) | Decl::Type(_) => {}
        }
    }
    program
}

/// Evaluate a callback once. On invocation, capture the parameter's slots
/// before rebinding any of them so a permutation cannot overwrite its input.
fn adapt_callback(e: &mut Expr, arity: usize, mapping: &[(String, String)]) {
    let span = e.span;
    let at = Span::empty(span.start);
    let expr = |kind| Expr { kind, span: at };
    let var = |name: String| expr(ExprKind::Var(name));
    let ident = |name| Ident { name, span: at };
    let bind = |name, init| Stmt {
        kind: StmtKind::Let { name: ident(name), mutable: false, ty: None, init },
        span: at,
    };
    let tail = |x| Stmt { kind: StmtKind::Expr(x), span: at };
    let callback = "#callback".to_owned();
    let params: Vec<_> =
        (0..arity).map(|i| Param { name: ident(format!("#p{i}")), ty: None, span: at }).collect();
    let args = params.iter().map(|p| Arg::Expr(var(p.name.name.clone()))).collect();
    let mut body = expr(ExprKind::Call { callee: Box::new(var(callback.clone())), args, open: at });
    let mut stmts = Vec::new();
    for (i, (from, to)) in mapping.iter().enumerate() {
        if from == to {
            continue;
        }
        let name = format!("#slot{i}");
        stmts.push(bind(name.clone(), expr(ExprKind::Evidence(from.clone()))));
        body = expr(ExprKind::With(Box::new(telos_syntax::ast::With {
            body,
            implementation: var(name),
            alias: None,
            with_span: at,
            only: Some(to.clone()),
        })));
    }
    stmts.push(tail(body));
    let lambda = expr(ExprKind::Lambda(Box::new(telos_syntax::ast::Lambda {
        params,
        ret: None,
        requires: None,
        body: Block { stmts, span: at },
    })));
    let value = std::mem::replace(e, expr(ExprKind::Unit));
    *e = Expr {
        kind: ExprKind::Block(Block { stmts: vec![bind(callback, value), tail(lambda)], span }),
        span,
    };
}

pub(crate) fn visit_stmts(stmts: &mut [Stmt], f: &mut impl FnMut(&mut Expr)) {
    for s in stmts {
        match &mut s.kind {
            StmtKind::Let { init, .. } | StmtKind::LetPattern { init, .. } => visit(init, f),
            StmtKind::Assign { value, .. } => visit(value, f),
            StmtKind::SetField { path, value, .. } => {
                for selector in path {
                    if let Selector::Index { index, .. } = selector {
                        visit(index, f);
                    }
                }
                visit(value, f);
            }
            StmtKind::Expr(e) => visit(e, f),
        }
    }
}

fn visit_if(i: &mut telos_syntax::ast::If, f: &mut impl FnMut(&mut Expr)) {
    visit(&mut i.cond, f);
    visit_stmts(&mut i.then.stmts, f);
    match &mut i.otherwise {
        Some(Else::Block(b)) => visit_stmts(&mut b.stmts, f),
        Some(Else::If(next)) => visit_if(next, f),
        None => {}
    }
}

fn visit_arms(arms: &mut [telos_syntax::ast::MatchArm], f: &mut impl FnMut(&mut Expr)) {
    for arm in arms {
        if let Some(g) = &mut arm.guard {
            visit(g, f);
        }
        visit(&mut arm.body, f);
    }
}

/// Every expression under `e`, children first, then `e`.
pub(crate) fn visit(e: &mut Expr, f: &mut impl FnMut(&mut Expr)) {
    match &mut e.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::TypePath(..)
        | ExprKind::Unit
        | ExprKind::Continue
        | ExprKind::Var(_)
        | ExprKind::Impl(_)
        | ExprKind::Incoming { .. }
        | ExprKind::Evidence(_) => {}
        ExprKind::Interp(parts) => {
            for p in parts {
                if let telos_syntax::ast::InterpPart::Expr(x) = p {
                    visit(x, f);
                }
            }
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Provision(items) => {
            for i in items {
                visit(i, f);
            }
        }
        ExprKind::Block(b) => visit_stmts(&mut b.stmts, f),
        ExprKind::Lambda(l) => visit_stmts(&mut l.body.stmts, f),
        ExprKind::If(i) => visit_if(i, f),
        ExprKind::Negate(x)
        | ExprKind::Member { object: x, .. }
        | ExprKind::Propagate { operand: x, .. }
        | ExprKind::Forward { operand: x, .. }
        | ExprKind::Absent { operand: x, .. }
        | ExprKind::OptionalMember { object: x, .. }
        | ExprKind::Request(x, _) => visit(x, f),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index { object: left, index: right, .. } => {
            visit(left, f);
            visit(right, f);
        }
        ExprKind::Coalesce { value, fallback, .. } => {
            visit(value, f);
            visit(fallback, f);
        }
        ExprKind::Call { callee, args, .. } => {
            visit(callee, f);
            for a in args {
                if let Arg::Expr(a) = a {
                    visit(a, f);
                }
            }
        }
        ExprKind::With(w) => {
            visit(&mut w.implementation, f);
            visit(&mut w.body, f);
        }
        ExprKind::Match(m) => {
            visit(&mut m.scrutinee, f);
            visit_arms(&mut m.arms, f);
        }
        ExprKind::Catch { operand, arms, .. } => {
            visit(operand, f);
            visit_arms(arms, f);
        }
        ExprKind::CausedBy { error, cause, .. } => {
            visit(error, f);
            visit(cause, f);
        }
        ExprKind::Record(entries) => {
            for entry in entries {
                match entry {
                    RecordEntry::Field { value, .. } | RecordEntry::Spread(value) => {
                        visit(value, f)
                    }
                }
            }
        }
        ExprKind::Loop(l) => {
            match &mut l.kind {
                LoopKind::Loop => {}
                LoopKind::While(c) => visit(c, f),
                LoopKind::For { items, traversal, .. } => {
                    visit(items, f);
                    if let Some(t) = traversal {
                        visit(&mut t.start, f);
                        visit(&mut t.next, f);
                    }
                }
            }
            visit_stmts(&mut l.body.stmts, f);
        }
        ExprKind::Break(v) | ExprKind::Return(v) => {
            if let Some(v) = v {
                visit(v, f);
            }
        }
    }
    f(e);
}

/// Whether a loop whose evidence is `layers` runs the runtime's built-in traversal:
/// the standard implementation for a list, a range, a `Range.by` view or the scalars
/// of a string, or the reversal of a range or a `Range.by` view (iteration design
/// D.9). Its trace is the same as through the evidence: none of these makes a request.
fn builtin_traversal(layers: &[crate::EvidenceLayer]) -> bool {
    use crate::EvidenceLayer;
    use telos_syntax::library::{STANDARD_ITERATE, STANDARD_REVERSE};
    match layers {
        [EvidenceLayer::Canonical(name)] => name.starts_with(STANDARD_ITERATE),
        [EvidenceLayer::Canonical(outer), EvidenceLayer::Canonical(inner)] => {
            *outer == format!("{STANDARD_ITERATE}Reversed")
                && (*inner == format!("{STANDARD_REVERSE}Range")
                    || *inner == format!("{STANDARD_REVERSE}Stepped"))
        }
        _ => false,
    }
}

/// Internal suffix names are never spellable in source.
pub(crate) fn proper_suffix(src: &str, dst: &str) -> bool {
    let (base, n) = telos_syntax::ast::row_family(src);
    let (target, m) = telos_syntax::ast::row_family(dst);
    base == target && n > m
}
