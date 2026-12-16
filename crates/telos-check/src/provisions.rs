//! A direct provision list is elaborated into ordinary installations only after
//! the checker has selected the surviving entries and their dependency order.
//! Bind *every* operand before installing anything: even overwritten entries
//! are evaluated, but only survivors get setup/cleanup.
use std::collections::HashMap;
use telos_core::Span;
use telos_syntax::ast::{Block, Expr, ExprKind, Ident, Program, Stmt, StmtKind, With};

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) order: Vec<usize>,
    pub(crate) effects: Vec<String>,
}
pub(crate) type Plans = HashMap<Span, Plan>;
pub(crate) type Entry = (usize, String, Option<crate::requirements::ReqId>);
pub(crate) type DeferredPlan = (Span, Vec<Entry>, Vec<usize>);

pub(crate) fn name(span: Span, index: usize) -> String {
    format!("#provision{}_{}", span.start, index)
}

pub(crate) fn body(w: &With, entries: &[Expr], order: &[usize], handled_span: Span) -> Expr {
    let mut body = w.body.clone();
    for &i in order.iter().rev() {
        let at = entries[i].span;
        let span = body.span;
        body = Expr {
            kind: ExprKind::With(Box::new(With {
                body,
                implementation: Expr {
                    kind: ExprKind::Var(name(w.implementation.span, i)),
                    span: at,
                },
                alias: None,
                with_span: at,
                only: None,
            })),
            span: Span::new(span.start, w.implementation.span.end),
        };
    }
    if !order.is_empty() {
        body.span = handled_span;
    }
    body
}

pub(crate) fn lower(program: &mut Program, plans: &Plans) {
    if plans.is_empty() {
        return;
    }
    telos_syntax::library::visit_expressions(program, &mut |e| {
        let ExprKind::With(w) = &e.kind else { return };
        let ExprKind::Provision(entries) = &w.implementation.kind else { return };
        let Some(plan) = plans.get(&w.implementation.span) else { return };
        if entries.is_empty() {
            *e = w.body.clone();
            return;
        }
        let body = body(w, entries, &plan.order, e.span);
        let mut stmts: Vec<_> = entries
            .iter()
            .enumerate()
            .map(|(i, x)| Stmt {
                kind: StmtKind::Let {
                    name: Ident { name: name(w.implementation.span, i), span: x.span },
                    mutable: false,
                    ty: None,
                    init: x.clone(),
                },
                span: x.span,
            })
            .collect();
        stmts.push(Stmt { span: body.span, kind: StmtKind::Expr(body) });
        e.kind = ExprKind::Block(Block { stmts, span: e.span });
    });
}

pub(crate) fn has_lists(program: &mut Program) -> bool {
    let mut found = false;
    telos_syntax::library::visit_expressions(program, &mut |e| {
        found |= matches!(e.kind, ExprKind::Provision(_));
    });
    found
}
