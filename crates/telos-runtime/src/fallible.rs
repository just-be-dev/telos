//! Which functions complete with `Ok(v)` instead of `v` (spec §8.3.1, the reference's
//! `usesFailure`).
//!
//! A function whose body can fail (a `!`, a bare `error` value, a call of an error
//! constructor), even on a path not taken, wraps a normal non-`Result` completion in
//! `Ok`. The analysis does not enter nested lambdas. Whether a free name is an error
//! depends on what it is bound to where the closure was created, so lowering builds a
//! [`Fallible`] formula from the AST, with the locals of the body decided statically,
//! and the machine evaluates it against the closure's environment at its first normal
//! completion (the reference caches the answer per closure the same way).

use std::collections::HashMap;

use telos_syntax::ast::{self, Arg, Else, ExprKind, PatternKind, StmtKind};

use crate::value::{Family, Name, Value};

/// A fallibility condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fallible {
    /// Always.
    Yes,
    /// Never.
    No,
    /// If any holds.
    Any(Box<[Fallible]>),
    /// If the free name is bound to an `error` value or a nullary error constructor.
    ErrorVar(Name),
    /// A call whose callee is the free name `callee`.
    Call {
        callee: Name,
        /// If the callee is `Err`: the condition for its argument (only the error
        /// occurrence itself is captured). `None`: as for any other callee.
        if_err: Option<Box<Fallible>>,
        /// Whether no argument is a hole (so an error constructor call fails).
        complete: bool,
        /// The callee and arguments.
        rest: Box<Fallible>,
    },
}

impl Fallible {
    fn any(items: Vec<Self>) -> Self {
        let mut out = Vec::new();
        for item in items {
            match item {
                Self::Yes => return Self::Yes,
                Self::No => {}
                Self::Any(inner) => out.extend(inner.into_vec()),
                other => out.push(other),
            }
        }
        match out.len() {
            0 => Self::No,
            1 => out.pop().unwrap_or(Self::No),
            _ => Self::Any(out.into_boxed_slice()),
        }
    }

    /// Evaluate with `lookup` resolving a free name to its value where the closure was
    /// created (`None` when unbound).
    pub(crate) fn holds(&self, lookup: &mut dyn FnMut(&str) -> Option<Value>) -> bool {
        // The formula's depth is bounded by the parser's nesting limit.
        match self {
            Self::Yes => true,
            Self::No => false,
            Self::Any(items) => items.iter().any(|f| f.holds(lookup)),
            Self::ErrorVar(name) => lookup(name).is_some_and(|v| {
                v.is_error()
                    || matches!(&v, Value::Constructor(c) if c.family == Family::Error && c.arity == 0)
            }),
            Self::Call { callee, if_err, complete, rest } => {
                let target = lookup(callee);
                if let (Some(on_err), Some(t)) = (if_err, &target)
                    && t.is_err_constructor()
                {
                    return on_err.holds(lookup);
                }
                let error_ctor =
                    matches!(&target, Some(Value::Constructor(c)) if c.family == Family::Error);
                (error_ctor && *complete) || rest.holds(lookup)
            }
        }
    }
}

/// Build the formula for a function with `params` and `body`.
pub(crate) fn analyze(params: &[ast::Param], body: &ast::Block) -> Fallible {
    let mut a = Analysis { scopes: vec![HashMap::new()] };
    for p in params {
        a.bind(&p.name.name, false);
    }
    a.block(body)
}

struct Analysis {
    /// Local names to whether they hold an error occurrence (an `Err(e)` payload).
    scopes: Vec<HashMap<String, bool>>,
}

impl Analysis {
    fn bind(&mut self, name: &str, occurrence: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_owned(), occurrence);
        }
    }

    fn local(&self, name: &str) -> Option<bool> {
        self.scopes.iter().rev().find_map(|s| s.get(name).copied())
    }

    fn scoped(&mut self, f: impl FnOnce(&mut Self) -> Fallible) -> Fallible {
        self.scopes.push(HashMap::new());
        let out = f(self);
        self.scopes.pop();
        out
    }

    fn pattern(&mut self, p: &ast::Pattern, occurrence: bool) {
        match &p.kind {
            PatternKind::Alias { pattern, name, .. } => {
                self.pattern(pattern, occurrence);
                self.bind(&name.name, occurrence);
            }
            PatternKind::Bind(name) => self.bind(&name.name, occurrence),
            PatternKind::Ctor { name, args } => {
                for arg in args {
                    self.pattern(arg, name.name == "Err");
                }
            }
            PatternKind::Request { args, .. } => {
                for arg in args {
                    self.pattern(arg, false);
                }
            }
            PatternKind::Tuple(items) => {
                for item in items {
                    self.pattern(item, false);
                }
            }
            PatternKind::Or(alternatives) => {
                if let Some(first) = alternatives.first() {
                    self.pattern(first, occurrence);
                }
            }
            PatternKind::Record { fields, rest } => {
                for f in fields {
                    match &f.pattern {
                        Some(p) => self.pattern(p, false),
                        None => self.bind(&f.name.name, false),
                    }
                }
                if let Some(rest) = rest {
                    self.bind(&rest.name, false);
                }
            }
            PatternKind::Wild | PatternKind::Lit(_) | PatternKind::Range { .. } => {}
        }
    }

    fn block(&mut self, block: &ast::Block) -> Fallible {
        self.scoped(|a| {
            let mut items = Vec::new();
            for stmt in &block.stmts {
                match &stmt.kind {
                    StmtKind::Let { name, init, .. } => {
                        items.push(a.expr(init));
                        a.bind(&name.name, false);
                    }
                    StmtKind::LetPattern { pattern, init } => {
                        items.push(a.expr(init));
                        a.pattern(pattern, false);
                    }
                    StmtKind::Assign { value, .. } => items.push(a.expr(value)),
                    StmtKind::SetField { path, value, .. } => {
                        for step in path {
                            if let ast::Selector::Index { index, .. } = step {
                                items.push(a.expr(index));
                            }
                        }
                        items.push(a.expr(value));
                    }
                    StmtKind::Expr(e) => items.push(a.expr(e)),
                }
            }
            Fallible::any(items)
        })
    }

    fn args(&mut self, args: &[Arg]) -> Vec<Fallible> {
        args.iter()
            .map(|arg| match arg {
                Arg::Expr(e) => self.expr(e),
                Arg::Hole(_) => Fallible::No,
            })
            .collect()
    }

    fn expr(&mut self, e: &ast::Expr) -> Fallible {
        match &e.kind {
            ExprKind::Propagate { .. } => Fallible::Yes,
            // Constructing an implementation runs none of its code.
            ExprKind::Impl(_) => Fallible::No,
            // Only a checked program has full-row evidence; its completion is elaborated.
            ExprKind::Forward { operand, .. } => self.expr(operand),
            // Whether a recovery is partial is the checker's decision; without it a
            // `catch` neither adds nor removes the function's result layer.
            ExprKind::Catch { operand, arms, .. } => {
                let mut items = vec![self.expr(operand)];
                for arm in arms {
                    items.push(self.scoped(|a| {
                        a.pattern(&arm.pattern, false);
                        a.expr(&arm.body)
                    }));
                }
                Fallible::any(items)
            }
            ExprKind::CausedBy { error, cause, .. } => {
                let items = vec![self.expr(error), self.expr(cause)];
                Fallible::any(items)
            }
            ExprKind::Var(name) => match self.local(name) {
                Some(true) => Fallible::Yes,
                Some(false) => Fallible::No,
                None => Fallible::ErrorVar(name.as_str().into()),
            },
            ExprKind::Block(b) => self.block(b),
            ExprKind::Tuple(items) => {
                let items = items.iter().map(|i| self.expr(i)).collect();
                Fallible::any(items)
            }
            ExprKind::If(i) => self.if_(i),
            ExprKind::Negate(operand) => self.expr(operand),
            ExprKind::Member { object, .. }
            | ExprKind::OptionalMember { object, .. }
            | ExprKind::Absent { operand: object, .. } => self.expr(object),
            ExprKind::Record(entries) => {
                let items = entries
                    .iter()
                    .map(|e| match e {
                        ast::RecordEntry::Field { value, .. } | ast::RecordEntry::Spread(value) => {
                            self.expr(value)
                        }
                    })
                    .collect();
                Fallible::any(items)
            }
            ExprKind::Coalesce { value, fallback, .. } => {
                let items = vec![self.expr(value), self.expr(fallback)];
                Fallible::any(items)
            }
            ExprKind::Incoming { .. } | ExprKind::Evidence(_) => Fallible::No,
            ExprKind::Request(operand, _) => {
                // The described operation is not performed; only its arguments run.
                match &operand.kind {
                    ExprKind::Call { args, .. } => Fallible::any(self.args(args)),
                    _ => Fallible::No,
                }
            }
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index { object: left, index: right, .. } => {
                let items = vec![self.expr(left), self.expr(right)];
                Fallible::any(items)
            }
            ExprKind::Call { callee, args, .. } => self.call(callee, args),
            ExprKind::With(w) => {
                let items = vec![self.expr(&w.body), self.expr(&w.implementation)];
                Fallible::any(items)
            }
            ExprKind::Match(m) => {
                let mut items = vec![self.expr(&m.scrutinee)];
                for arm in &m.arms {
                    items.push(self.scoped(|a| {
                        a.pattern(&arm.pattern, false);
                        let guard = arm.guard.as_ref().map(|g| a.expr(g));
                        Fallible::any(guard.into_iter().chain([a.expr(&arm.body)]).collect())
                    }));
                }
                Fallible::any(items)
            }
            ExprKind::List(items) | ExprKind::Provision(items) => {
                let items = items.iter().map(|i| self.expr(i)).collect();
                Fallible::any(items)
            }
            ExprKind::Interp(parts) => {
                let items = parts
                    .iter()
                    .filter_map(|p| match p {
                        ast::InterpPart::Expr(e) => Some(self.expr(e)),
                        ast::InterpPart::Text(_) => None,
                    })
                    .collect();
                Fallible::any(items)
            }
            ExprKind::Loop(l) => {
                let mut items = Vec::new();
                match &l.kind {
                    ast::LoopKind::Loop => {}
                    ast::LoopKind::While(cond) => items.push(self.expr(cond)),
                    ast::LoopKind::For { binder, items: list, .. } => {
                        // The traversal's requests cannot fail: `Next` has no error
                        // channel (spec §2.2).
                        items.push(self.expr(list));
                        items.push(self.scoped(|a| {
                            a.pattern(binder, false);
                            a.block(&l.body)
                        }));
                        return Fallible::any(items);
                    }
                }
                items.push(self.block(&l.body));
                Fallible::any(items)
            }
            ExprKind::Break(value) | ExprKind::Return(value) => {
                value.as_ref().map_or(Fallible::No, |v| self.expr(v))
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::TypePath(..)
            | ExprKind::Unit
            | ExprKind::Continue
            | ExprKind::Lambda(_) => Fallible::No,
        }
    }

    fn if_(&mut self, i: &ast::If) -> Fallible {
        let mut items = vec![self.expr(&i.cond), self.block(&i.then)];
        match &i.otherwise {
            Some(Else::Block(b)) => items.push(self.block(b)),
            Some(Else::If(inner)) => items.push(self.if_(inner)),
            None => {}
        }
        Fallible::any(items)
    }

    fn call(&mut self, callee: &ast::Expr, args: &[Arg]) -> Fallible {
        let mut rest = vec![self.expr(callee)];
        rest.extend(self.args(args));
        let rest = Fallible::any(rest);
        let ExprKind::Var(name) = &callee.kind else { return rest };
        if self.local(name).is_some() {
            return rest;
        }
        let if_err = match args.first() {
            Some(Arg::Expr(arg)) => match &arg.kind {
                ExprKind::Var(_) => Some(Box::new(Fallible::No)),
                ExprKind::Call { callee: inner, args: inner_args, .. } => {
                    let mut items = vec![self.expr(inner)];
                    items.extend(self.args(inner_args));
                    Some(Box::new(Fallible::any(items)))
                }
                _ => None,
            },
            _ => None,
        };
        let complete = !args.iter().any(|a| matches!(a, Arg::Hole(_)));
        Fallible::Call { callee: name.as_str().into(), if_err, complete, rest: Box::new(rest) }
    }
}
