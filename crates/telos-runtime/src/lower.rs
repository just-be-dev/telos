//! Lowering the AST to [`Code`] and building a program's globals (`buildGlobals`).

use std::collections::HashMap;
use std::rc::Rc;

use telos_core::{Diagnostic, Phase, Span};
use telos_syntax::ast::{self, Arg, Decl, Else, ExprKind, StmtKind};

use crate::codes;
use crate::fallible;
use crate::handlers;
use crate::int::Int;
use crate::ir::{Block, Code, FnCode, FnId, Node, NodeId, Stmt, StmtKind as IrStmt};
use crate::patterns;
use crate::value::{Closure, Constructor, Family, Name, Value};

/// A top-level name.
#[derive(Debug, Clone)]
pub(crate) enum Global {
    /// A value: a function, a constructor, and later effects and implementations.
    Value(Value),
    /// A declaration this runtime cannot run yet; using it fails naming `feature`.
    Unsupported { feature: &'static str },
}

/// The names every program sees: the prelude, then its declarations.
pub(crate) type Globals = HashMap<Name, Global>;

/// Lowers expressions into one [`Code`]. The handler and pattern modules receive it to
/// lower their own constructs.
pub(crate) struct Lowerer {
    pub(crate) code: Code,
}

/// Lower `program` and build its globals.
pub(crate) fn load(program: &ast::Program) -> Result<(Code, Globals), Diagnostic> {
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
    for tag in ["Ok", "Err"] {
        let ctor = Constructor { family: Family::Result, tag: tag.into(), arity: 1 };
        globals.insert(tag.into(), Global::Value(Value::Constructor(Rc::new(ctor))));
    }
    let mut lw = Lowerer { code: Code::default() };
    for decl in &program.decls {
        let name: Name = decl.name().name.as_str().into();
        let global = match decl {
            Decl::Fn(f) => {
                let fun = lw.function(&f.params, &f.body);
                Global::Value(Value::Closure(Rc::new(Closure {
                    fun,
                    name: Some(name.clone()),
                    arity: f.params.len(),
                    env: None,
                    fallible: std::cell::Cell::new(None),
                })))
            }
            Decl::Error(e) => Global::Value(Value::Constructor(Rc::new(Constructor {
                family: Family::Error,
                tag: name.clone(),
                arity: e.fields.len(),
            }))),
            Decl::Effect(_) | Decl::Impl(_) | Decl::Machine(_) => {
                for (inline, global) in handlers::globals(&mut lw, decl)? {
                    globals.insert(inline, global);
                }
                continue;
            }
        };
        globals.insert(name, global);
    }
    Ok((lw.code, globals))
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
    pub(crate) fn function(&mut self, params: &[ast::Param], body: &ast::Block) -> FnId {
        let body_id = self.block(body);
        let fun = FnCode {
            params: params.iter().map(|p| Name::from(p.name.as_str())).collect(),
            body: body_id,
            fallible: fallible::analyze(params, body),
        };
        let id = FnId::try_from(self.code.fns.len()).unwrap_or(FnId::MAX);
        self.code.fns.push(fun);
        id
    }

    /// Lower statements as a block node spanning `span`.
    pub(crate) fn stmts(&mut self, stmts: &[ast::Stmt], span: Span) -> NodeId {
        let lowered: Box<[Stmt]> = stmts
            .iter()
            .map(|s| Stmt {
                kind: match &s.kind {
                    StmtKind::Let { name, mutable, init, .. } => IrStmt::Let {
                        name: (name.name != "_").then(|| name.as_str().into()),
                        mutable: *mutable,
                        init: self.expr(init),
                    },
                    StmtKind::Assign { name, value } => {
                        IrStmt::Assign { name: name.as_str().into(), value: self.expr(value) }
                    }
                    StmtKind::Expr(e) => IrStmt::Expr(self.expr(e)),
                },
                span: s.span,
            })
            .collect();
        self.code.add(Node::Block(Block { stmts: lowered }), span)
    }

    /// Lower a block.
    pub(crate) fn block(&mut self, block: &ast::Block) -> NodeId {
        self.stmts(&block.stmts, block.span)
    }

    fn if_(&mut self, i: &ast::If) -> NodeId {
        let cond = self.expr(&i.cond);
        let then = self.block(&i.then);
        let otherwise = match &i.otherwise {
            Some(Else::Block(b)) => Some(self.block(b)),
            Some(Else::If(inner)) => Some(self.if_(inner)),
            None => None,
        };
        self.code.add(Node::If { cond, then, otherwise }, i.span)
    }

    /// Lower an expression. Recursion is bounded by the parser's nesting limit.
    pub(crate) fn expr(&mut self, e: &ast::Expr) -> NodeId {
        let span = e.anchor();
        let node = match &e.kind {
            ExprKind::Int(n) => Node::Const(Value::Int(Int::from_literal(n))),
            ExprKind::Str(s) => Node::Const(Value::str(s)),
            ExprKind::Bool(b) => Node::Const(Value::Bool(*b)),
            ExprKind::Unit => Node::Const(Value::Unit),
            ExprKind::Tuple(items) => Node::Tuple(items.iter().map(|i| self.expr(i)).collect()),
            ExprKind::Var(name) => Node::Var(name.as_str().into()),
            ExprKind::Block(b) => return self.block(b),
            ExprKind::Lambda(l) => Node::Lambda(self.function(&l.params, &l.body)),
            ExprKind::If(i) => return self.if_(i),
            ExprKind::Negate(operand) => Node::Negate(self.expr(operand)),
            ExprKind::Binary { op, left, right, .. } => {
                let (left, right) = (self.expr(left), self.expr(right));
                Node::Binary { op: *op, left, right }
            }
            ExprKind::Propagate { operand, .. } => Node::Propagate(self.expr(operand)),
            ExprKind::Call { callee, args, .. } => {
                let callee = self.expr(callee);
                let args = args
                    .iter()
                    .map(|a| match a {
                        Arg::Expr(e) => Some(self.expr(e)),
                        Arg::Hole(_) => None,
                    })
                    .collect();
                Node::Call { callee, args }
            }
            ExprKind::Member { object, name } => handlers::lower_member(self, object, name),
            ExprKind::With(w) => handlers::lower_with(self, w),
            ExprKind::Match(m) => patterns::lower_match(self, m),
        };
        self.code.add(node, span)
    }
}
