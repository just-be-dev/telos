//! Lowering the AST to [`Code`] and building a program's globals (`buildGlobals`).

use std::collections::HashMap;
use std::rc::Rc;

use telos_core::{Diagnostic, Phase, Span};
use telos_ir::ast::{self, Arg, Decl, Else, ExprKind, StmtKind};
use telos_ir::{FixedInt, Widths};

use crate::builtins::Builtin;
use crate::codes;
use crate::completion::{Completions, ROW_PARAM, RowArg, Rows, Target, Wrap};
use crate::data;
use crate::fallible::{self, Fallible};
use crate::handlers;
use crate::int::Int;
use crate::ir::{
    Block, Code, FnCode, FnId, InterpNode, LoopNode, Node, NodeId, PlaceStep, Stmt,
    StmtKind as IrStmt,
};
use crate::patterns::{self, CtorInfo};
use crate::value::{Closure, Constructor, Family, Name, Value};

/// A top-level name.
#[derive(Debug, Clone)]
pub(crate) enum Global {
    /// A value: a function, a constructor, and later effects and implementations.
    Value(Value),
    /// A declaration this runtime cannot run yet; using it fails naming `feature`.
    #[allow(dead_code, reason = "no declaration is deferred this way since effects run")]
    Unsupported { feature: &'static str },
}

/// The names every program sees: the prelude, then its declarations.
pub(crate) type Globals = HashMap<Name, Global>;

/// Lowers expressions into one [`Code`]. The handler and pattern modules receive it to
/// lower their own constructs.
pub(crate) struct Lowerer {
    pub(crate) code: Code,
    /// How tails are completed (§8.3.2).
    completions: Completions,
    /// Full computation rows (§5.8.1).
    rows: Rows,
    /// The fixed-width operators and patterns (§2.3.9).
    widths: Widths,
    /// The constructors patterns can name, innermost last: the prelude's, the
    /// program's errors, then any pushed by [`Lowerer::with_constructors`].
    ctors: Vec<(Name, CtorInfo)>,
    /// The first load-time error found while lowering (a pattern naming an unknown
    /// constructor, an incomplete `match`, ...).
    error: Option<Diagnostic>,
    /// Every union's alternatives, spreads expanded, for `Union.Ctor`.
    unions: HashMap<Name, Vec<(Name, CtorInfo)>>,
    /// The program's effects, for `Effect<F>`.
    effects: handlers::Effects,
}

/// Lower `program` and build its globals.
pub(crate) fn load(
    program: &ast::Program,
    completions: Completions,
    rows: Rows,
    widths: Widths,
) -> Result<(Code, Globals), Diagnostic> {
    let mut names: HashMap<&str, ()> = HashMap::new();
    for decl in declarations_in_scope(program) {
        if names.insert(decl.0, ()).is_some() {
            return Err(Diagnostic::error(
                Phase::Runtime,
                codes::DUPLICATE_DECLARATION,
                format!("Duplicate declaration {}", decl.0),
            )
            .with_span(decl.1));
        }
    }
    let mut globals: Globals = HashMap::new();
    let mut ctors: Vec<(Name, CtorInfo)> = Vec::new();
    for (tag, family) in [("Ok", Family::Result), ("Err", Family::Result), ("Some", Family::Option)]
    {
        let ctor = Constructor { family: family.clone(), tag: tag.into(), arity: 1 };
        globals.insert(tag.into(), Global::Value(Value::Constructor(Rc::new(ctor))));
        ctors.push((tag.into(), CtorInfo { family, arity: 1, union: false }));
    }
    globals.insert("None".into(), Global::Value(Value::none()));
    globals.insert("boundary".into(), Global::Value(Value::Builtin(Builtin::Boundary)));
    globals.insert("bracket".into(), Global::Value(Value::Builtin(Builtin::Bracket)));
    globals.insert("actor".into(), Global::Value(Value::Builtin(Builtin::Actor)));
    globals.insert("seconds".into(), Global::Value(Value::Builtin(Builtin::Seconds)));
    globals.insert(
        telos_ir::library::ITERATE_START.into(),
        Global::Value(Value::Builtin(Builtin::TraversalStart)),
    );
    globals.insert(
        telos_ir::library::ITERATE_STEP.into(),
        Global::Value(Value::Builtin(Builtin::TraversalStep)),
    );
    globals.insert(
        telos_ir::library::REVERSE_START.into(),
        Global::Value(Value::Builtin(Builtin::ReverseStart)),
    );
    globals.insert(
        telos_ir::library::REVERSE_STEP.into(),
        Global::Value(Value::Builtin(Builtin::ReverseStep)),
    );
    ctors.push(("None".into(), CtorInfo { family: Family::Option, arity: 0, union: false }));
    // Declarations are mutually visible: a pattern may name an error declared later.
    for (name, global) in data::globals(program) {
        globals.insert(name, global);
    }
    ctors.extend(data::ctors(program));
    for decl in &program.decls {
        if let Decl::Error(e) = decl {
            let name: Name = e.name.as_str().into();
            ctors.retain(|(n, _)| *n != name);
            ctors.push((
                name,
                CtorInfo { family: Family::Error, arity: e.fields.len(), union: false },
            ));
        }
    }
    let effects = handlers::effects(program);
    globals.extend(handlers::prelude_globals(&effects));
    ctors.extend(effects.request_constructors(program));
    let mut lw = Lowerer {
        code: Code::default(),
        completions,
        rows,
        widths,
        ctors,
        error: None,
        unions: data::unions(program),
        effects: effects.clone(),
    };
    for decl in &program.decls {
        let name: Name = decl.name().name.as_str().into();
        let global = match decl {
            Decl::Fn(f) => {
                let fun = lw.function(&f.params, &f.body);
                let full = lw.rows.functions.contains(f.name.as_str());
                if full {
                    lw.code.fns[fun as usize].params = lw.code.fns[fun as usize]
                        .params
                        .iter()
                        .cloned()
                        .chain([ROW_PARAM.into()])
                        .collect();
                }
                Global::Value(Value::Closure(Rc::new(Closure {
                    fun,
                    name: Some(name.clone()),
                    arity: f.params.len() + usize::from(full),
                    env: None,
                    fallible: std::cell::Cell::new(None),
                })))
            }
            Decl::Error(e) => Global::Value(Value::Constructor(Rc::new(Constructor {
                family: Family::Error,
                tag: name.clone(),
                arity: e.fields.len(),
            }))),
            // Its constructors are globals already; a named error set is only a type.
            Decl::Type(_) | Decl::ErrorSet(_) => continue,
            Decl::Effect(_) | Decl::Impl(_) | Decl::Machine(_) => {
                globals.extend(handlers::declare(&mut lw, decl, &effects)?);
                if let Some(error) = lw.error.take() {
                    return Err(error);
                }
                continue;
            }
        };
        globals.insert(name, global);
        if let Some(error) = lw.error.take() {
            return Err(error);
        }
    }
    Ok((lw.code, globals))
}

/// `T.name` on an integer type: one of its functions, or a limit (§2.3.9).
fn integer_member(object: &ast::Expr, name: &str) -> Option<Value> {
    let ExprKind::Var(owner) = &object.kind else { return None };
    if let Some(b) = Builtin::integer_function(owner, name) {
        return Some(Value::Builtin(b));
    }
    let t = FixedInt::named(owner)?;
    let limit = match name {
        "min_value" => t.min(),
        "max_value" => t.max(),
        _ => return None,
    };
    Some(Value::Int(Int::from_i128(limit)))
}

/// Every declared name with its span, inline machine effects before their machine.
fn declarations_in_scope(program: &ast::Program) -> Vec<(&str, Span)> {
    let mut out = Vec::new();
    for decl in &program.decls {
        if let Decl::Machine(m) = decl
            && let Some(effect) = &m.inline_effect
        {
            out.push((effect.name.as_str(), effect.span));
        }
        out.push((decl.name().as_str(), decl.span()));
    }
    out
}

impl Lowerer {
    /// Lower a function or lambda body.
    /// Its tails are completed as the checker decided (§8.3.2); without a checker, the
    /// reference's run-time rule applies instead.
    pub(crate) fn function(&mut self, params: &[ast::Param], body: &ast::Block) -> FnId {
        let body_id = self.tail_block(body, Target::Value);
        let fallible = if self.completions.is_elaborated() {
            Fallible::No
        } else {
            fallible::analyze(params, body)
        };
        let fun = FnCode {
            params: params.iter().map(|p| Name::from(p.name.as_str())).collect(),
            body: body_id,
            fallible,
        };
        let id = FnId::try_from(self.code.fns.len()).unwrap_or(FnId::MAX);
        self.code.fns.push(fun);
        id
    }

    /// Lower statements as a block node spanning `span`.
    pub(crate) fn stmts(&mut self, stmts: &[ast::Stmt], span: Span) -> NodeId {
        self.lower_stmts(stmts, span, None)
    }

    /// Lower statements; with `tail`, the block is in return position for that target.
    fn lower_stmts(&mut self, stmts: &[ast::Stmt], span: Span, tail: Option<Target>) -> NodeId {
        let last = stmts.len().checked_sub(1);
        let lowered: Box<[Stmt]> = stmts
            .iter()
            .enumerate()
            .map(|(i, s)| Stmt {
                kind: match (&s.kind, tail) {
                    (StmtKind::Expr(e), Some(target)) if Some(i) == last => {
                        IrStmt::Expr(self.tail_expr(e, target))
                    }
                    (kind, _) => self.stmt(kind),
                },
                span: s.span,
            })
            .collect();
        let id = self.code.add(Node::Block(Block { stmts: lowered }), span);
        // A final `let` or assignment, or no statement at all, completes with `()`.
        match (tail, stmts.last()) {
            (Some(target), None) => self.complete(id, span, target),
            (Some(target), Some(s)) if !matches!(s.kind, StmtKind::Expr(_)) => {
                self.complete(id, s.span, target)
            }
            _ => id,
        }
    }

    fn stmt(&mut self, kind: &StmtKind) -> IrStmt {
        match kind {
            StmtKind::Let { name, mutable, init, .. } => IrStmt::Let {
                name: (name.name != "_").then(|| name.as_str().into()),
                mutable: *mutable,
                init: self.expr(init),
            },
            StmtKind::Assign { name, value } => {
                IrStmt::Assign { name: name.as_str().into(), value: self.expr(value) }
            }
            StmtKind::Expr(e) => IrStmt::Expr(self.expr(e)),
            StmtKind::LetPattern { pattern, init } => {
                let lowered = patterns::lower_pattern(self, pattern)
                    .and_then(|p| patterns::check_binders(&[pattern], pattern.span).map(|_| p));
                let pattern = lowered.unwrap_or_else(|e| {
                    self.reject(e);
                    patterns::Pat::Wild
                });
                IrStmt::LetPattern { pattern, init: self.expr(init) }
            }
            StmtKind::SetField { root, path, value } => {
                // Index operands are lowered (and run) before the value (§5.3.1).
                let path = path
                    .iter()
                    .map(|step| match step {
                        ast::Selector::Field(name) => PlaceStep::Field(name.as_str().into()),
                        ast::Selector::Index { index, open } => {
                            PlaceStep::Index { index: self.expr(index), open: *open }
                        }
                    })
                    .collect();
                IrStmt::SetField { root: root.as_str().into(), path, value: self.expr(value) }
            }
        }
    }

    /// Lower a block.
    pub(crate) fn block(&mut self, block: &ast::Block) -> NodeId {
        self.stmts(&block.stmts, block.span)
    }

    /// Lower a function body: a block in return position for `target`.
    pub(crate) fn tail_block(&mut self, block: &ast::Block, target: Target) -> NodeId {
        self.lower_stmts(&block.stmts, block.span, Some(target))
    }

    /// Lower an expression in return position for `target` (§8.3.2): blocks and the
    /// arms of an `if` with `else` and of a `match` pass the position on; any other
    /// expression is a tail, completed if the checker decided so. Without a checker
    /// this is [`Lowerer::expr`].
    pub(crate) fn tail_expr(&mut self, e: &ast::Expr, target: Target) -> NodeId {
        if !self.completions.is_elaborated() {
            return self.expr(e);
        }
        match &e.kind {
            ExprKind::Block(b) => self.lower_stmts(&b.stmts, b.span, Some(target)),
            ExprKind::If(i) if i.otherwise.is_some() => self.if_(i, Some(target)),
            ExprKind::Match(m) => {
                let node = patterns::lower_match(self, m, e.anchor(), Some(target));
                self.code.add(node, e.anchor())
            }
            _ => self.completed(e, target),
        }
    }

    /// Lower `e` and complete its value as the checker decided for the tail `e` and
    /// `target`. For a machine transition body, [`Target::Reply`].
    pub(crate) fn completed(&mut self, e: &ast::Expr, target: Target) -> NodeId {
        let id = self.expr(e);
        self.complete(id, e.span, target)
    }

    /// Wrap node `inner` if the checker recorded an insertion at the tail `span`.
    fn complete(&mut self, inner: NodeId, span: Span, target: Target) -> NodeId {
        if target == Target::Value && self.rows.tails.contains(&span) {
            let at = self.code.span(inner);
            return self.code.add(Node::RowComplete(inner), at);
        }
        match self.completions.at(span, target) {
            Some(wrap) => {
                let at = self.code.span(inner);
                self.code.add(Node::Complete { wrap, target, inner }, at)
            }
            None => inner,
        }
    }

    fn if_(&mut self, i: &ast::If, tail: Option<Target>) -> NodeId {
        let cond = self.expr(&i.cond);
        let block = |lw: &mut Self, b: &ast::Block| match tail {
            Some(target) => lw.tail_block(b, target),
            None => lw.block(b),
        };
        let then = block(self, &i.then);
        // Without a fallback the selected value gains exactly one layer,
        // including when the value already is an option.
        if i.otherwise.is_none() {
            let then = self.code.add(
                Node::Complete { wrap: Wrap::Some, target: Target::Value, inner: then },
                i.then.span,
            );
            let absent = self.code.add(Node::Const(Value::none()), i.span);
            return self.code.add(Node::If { cond, then, otherwise: Some(absent) }, i.span);
        }
        let otherwise = match (&i.otherwise, tail) {
            (Some(Else::Block(b)), _) => Some(block(self, b)),
            (Some(Else::If(inner)), Some(target)) if inner.otherwise.is_none() => {
                let id = self.if_(inner, None);
                Some(self.complete(id, inner.span, target))
            }
            (Some(Else::If(inner)), _) => Some(self.if_(inner, tail)),
            (None, _) => None,
        };
        self.code.add(Node::If { cond, then, otherwise }, i.span)
    }

    // --- constructors and load errors, for patterns and handlers ----------------------

    /// The constructor a pattern names, innermost scope first.
    /// The declared effect `name`.
    pub(crate) fn effect(&self, name: &str) -> Option<Rc<handlers::EffectDef>> {
        self.effects.get(name)
    }

    pub(crate) fn constructor(&self, name: &str) -> Option<&CtorInfo> {
        self.ctors.iter().rev().find(|(n, _)| &**n == name).map(|(_, info)| info)
    }

    /// Every constructor patterns can name, outermost first, a later entry hiding an
    /// earlier one of the same name (the order coverage reports missing cases in).
    pub(crate) fn constructors(&self) -> &[(Name, CtorInfo)] {
        &self.ctors
    }

    /// Whether a short constructor name means constructors of several unions (resolved
    /// by the matched type, which only the checker knows).
    pub(crate) fn is_ambiguous(&self, name: &str) -> bool {
        self.ctors.iter().filter(|(n, i)| &**n == name && i.union).count() > 1
    }

    /// Constructor `name` of union `owner`, if `owner` is a union that has it.
    pub(crate) fn union_ctor(&self, owner: &str, name: &str) -> Option<CtorInfo> {
        let alts = self.unions.get(owner)?;
        alts.iter().find(|(n, _)| &**n == name).map(|(_, i)| i.clone())
    }

    /// The completion the checker recorded at `span`, if any.
    pub(crate) fn completion_at(&self, span: Span, target: Target) -> Option<Wrap> {
        self.completions.at(span, target)
    }

    /// Run `f` with `extra` constructors visible to patterns (a machine's states).
    pub(crate) fn with_constructors<R>(
        &mut self,
        extra: Vec<(Name, CtorInfo)>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let depth = self.ctors.len();
        self.ctors.extend(extra);
        let out = f(self);
        self.ctors.truncate(depth);
        out
    }

    /// The fixed-width types the checker recorded (§2.3.9).
    pub(crate) const fn widths(&self) -> &Widths {
        &self.widths
    }

    /// Whether the checker decided completions (§8.3.2).
    pub(crate) const fn is_elaborated(&self) -> bool {
        self.completions.is_elaborated()
    }

    /// The load-time error recorded so far, if any, as an `Err`.
    pub(crate) fn take_error(&mut self) -> Result<(), Diagnostic> {
        self.error.take().map_or(Ok(()), Err)
    }

    /// Record a load-time error; the first one recorded fails the load.
    pub(crate) fn reject(&mut self, error: Diagnostic) {
        if self.error.is_none() {
            self.error = Some(error);
        }
    }

    /// Lower an expression. Recursion is bounded by the parser's nesting limit.
    pub(crate) fn expr(&mut self, e: &ast::Expr) -> NodeId {
        let span = e.anchor();
        let node = match &e.kind {
            ExprKind::Int(n) => Node::Const(Value::Int(Int::from_literal(n))),
            ExprKind::Str(s) => Node::Const(Value::str(s)),
            ExprKind::Bool(b) => Node::Const(Value::Bool(*b)),
            ExprKind::TypePath(_, n) if self.effect(n).is_some() => Node::Var(n.as_str().into()),
            ExprKind::TypePath(..) | ExprKind::Unit => Node::Const(Value::Unit),
            ExprKind::Tuple(items) => Node::Tuple(items.iter().map(|i| self.expr(i)).collect()),
            ExprKind::Var(name) if name == telos_ir::prelude::PERFORM_SLOT => {
                Node::Const(Value::Builtin(Builtin::Perform))
            }
            ExprKind::Var(name) => Node::Var(name.as_str().into()),
            ExprKind::Block(b) => return self.block(b),
            ExprKind::Lambda(l) => Node::Lambda(self.function(&l.params, &l.body)),
            ExprKind::If(i) => return self.if_(i, None),
            ExprKind::Negate(operand) => Node::Negate(self.expr(operand)),
            ExprKind::Binary { op, left, right, .. } => {
                let (left, right) = (self.expr(left), self.expr(right));
                Node::Binary { op: *op, left, right }
            }
            ExprKind::Index { object, index, .. } => {
                let (object, index) = (self.expr(object), self.expr(index));
                Node::Index { object, index }
            }
            ExprKind::Propagate { operand, .. } => Node::Propagate(self.expr(operand)),
            ExprKind::Forward { operand, .. } => Node::Forward(self.expr(operand)),
            ExprKind::Call { callee, args, .. } => {
                let callee = self.expr(callee);
                let mut args: Vec<Option<NodeId>> = args
                    .iter()
                    .map(|a| match a {
                        Arg::Expr(e) => Some(self.expr(e)),
                        Arg::Hole(_) => None,
                    })
                    .collect();
                // A full-row callee takes the row's evidence last (§5.8.1).
                if let Some(arg) = self.rows.evidence.get(&span).copied() {
                    let node = match arg {
                        RowArg::Known(wrap) => Node::Const(crate::completion::encode(wrap)),
                        RowArg::Inherited => Node::Var(ROW_PARAM.into()),
                    };
                    args.push(Some(self.code.add(node, span)));
                }
                Node::Call { callee, args: args.into() }
            }
            ExprKind::Member { object, name } => {
                match (&object.kind, Builtin::list_function(&name.name)) {
                    (ExprKind::Var(list), Some(b)) if list == "List" => {
                        Node::Const(Value::Builtin(b))
                    }
                    (ExprKind::Var(range), _)
                        if range == "Range" && Builtin::range_function(&name.name).is_some() =>
                    {
                        Node::Const(Value::Builtin(Builtin::RangeBy))
                    }
                    (ExprKind::Var(string), _)
                        if string == "String" && Builtin::string_function(&name.name).is_some() =>
                    {
                        Node::Const(Value::Builtin(Builtin::StringScalars))
                    }
                    (ExprKind::Var(effect), _)
                        if effect == "Effect"
                            && name.name == "perform"
                            && self.effect("Effect").is_none() =>
                    {
                        Node::Const(Value::Builtin(Builtin::EffectPerform))
                    }
                    (ExprKind::Var(task), _)
                        if task == "Task"
                            && matches!(name.name.as_str(), "scope" | "Fork")
                            && self.effect("Task").is_none() =>
                    {
                        Node::Const(Value::Builtin(if name.name == "scope" {
                            Builtin::TaskScope
                        } else {
                            Builtin::TaskFork(None)
                        }))
                    }
                    _ => match integer_member(object, &name.name) {
                        Some(v) => Node::Const(v),
                        None => data::lower_member(self, object, name),
                    },
                }
            }
            ExprKind::Record(entries) => data::lower_record(self, entries),
            ExprKind::Absent { operand, .. } => data::lower_absent(self, operand, e.span),
            ExprKind::OptionalMember { object, name, .. } => {
                data::lower_optional_field(self, object, name)
            }
            ExprKind::Coalesce { value, fallback, .. } => {
                data::lower_coalesce(self, value, fallback)
            }
            ExprKind::With(w) => handlers::lower_with(self, w),
            ExprKind::Provision(_) => {
                self.reject(
                    Diagnostic::error(
                        Phase::Runtime,
                        codes::UNSUPPORTED,
                        "Provision list needs a checked installation plan",
                    )
                    .with_span(span),
                );
                Node::Const(Value::Unit)
            }
            ExprKind::Request(operand, _) => handlers::lower_request(self, operand, span),
            ExprKind::Incoming { effect, slot } => {
                handlers::lower_incoming(self.effects.get(&effect.name), *slot)
            }
            ExprKind::Evidence(effect) => handlers::lower_evidence(effect),
            // The checker lifts implementation expressions to declarations before load.
            ExprKind::Impl(_) => {
                self.reject(
                    Diagnostic::error(
                        Phase::Runtime,
                        codes::UNSUPPORTED,
                        "An implementation expression must be lifted by the checker before load",
                    )
                    .with_span(span),
                );
                Node::Const(Value::Unit)
            }
            ExprKind::Match(m) => patterns::lower_match(self, m, span, None),
            // The parentheses make the block a completion boundary of its own.
            ExprKind::Capture(b) => {
                let body = self.tail_block(b, Target::Value);
                Node::Capture { body, infer: !self.is_elaborated() }
            }
            ExprKind::CausedBy { error, cause, .. } => {
                // The cause is diagnostic only (§8.5): evaluated, then dropped.
                let callee = self.code.add(Node::Const(Value::Builtin(Builtin::CausedBy)), span);
                Node::Call {
                    callee,
                    args: Box::new([Some(self.expr(error)), Some(self.expr(cause))]),
                }
            }
            ExprKind::Float(text) => match text.replace('_', "").parse::<f64>() {
                Ok(x) if x.is_finite() => Node::Const(Value::Float(x)),
                _ => {
                    self.reject(
                        Diagnostic::error(
                            Phase::Runtime,
                            codes::UNSUPPORTED,
                            format!("The float literal {text} is out of range"),
                        )
                        .with_span(span),
                    );
                    Node::Const(Value::Unit)
                }
            },
            ExprKind::List(items) => Node::List(items.iter().map(|i| self.expr(i)).collect()),
            ExprKind::Interp(parts) => Node::Interp(
                parts
                    .iter()
                    .map(|p| match p {
                        ast::InterpPart::Text(t) => InterpNode::Text(t.as_str().into()),
                        ast::InterpPart::Expr(e) => InterpNode::Expr(self.expr(e)),
                    })
                    .collect(),
            ),
            ExprKind::Loop(l) => {
                let kind = match &l.kind {
                    ast::LoopKind::Loop => LoopNode::Loop,
                    ast::LoopKind::While(cond) => LoopNode::While(self.expr(cond)),
                    ast::LoopKind::For { binder, items, traversal } => {
                        let lowered = patterns::lower_pattern(self, binder).and_then(|p| {
                            patterns::check_binders(&[binder], binder.span).map(|_| p)
                        });
                        let binder = lowered.unwrap_or_else(|e| {
                            self.reject(e);
                            patterns::Pat::Wild
                        });
                        let items = self.expr(items);
                        let traversal =
                            traversal.as_ref().map(|t| (self.expr(&t.start), self.expr(&t.next)));
                        LoopNode::For { binder, items, traversal }
                    }
                };
                Node::Loop { kind, body: self.block(&l.body) }
            }
            ExprKind::Break(value) => Node::Break(value.as_ref().map(|v| self.expr(v))),
            ExprKind::Continue => Node::Continue,
            // The returned value is a tail of the function (§8.3.2).
            ExprKind::Return(Some(value)) => {
                let id = self.expr(value);
                Node::Return(Some(self.complete(id, value.span, Target::Value)))
            }
            ExprKind::Return(None) => match self.completions.at(e.span, Target::Value) {
                Some(_) => {
                    let unit = self.code.add(Node::Const(Value::Unit), span);
                    Node::Return(Some(self.complete(unit, e.span, Target::Value)))
                }
                None => Node::Return(None),
            },
        };
        let id = self.code.add(node, span);
        match self.widths.get(&span) {
            Some(ty) if matches!(e.kind, ExprKind::Negate(_) | ExprKind::Binary { .. }) => {
                self.code.add(Node::Fit { ty: *ty, inner: id }, span)
            }
            _ => id,
        }
    }
}
