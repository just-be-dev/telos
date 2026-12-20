//! Expand a label arm into ordinary patterns before refinement and coverage.
//! The runtime sees the same concrete arms that the checker saw.
use super::Checker;
use crate::{codes, types::Ty};
use std::collections::{HashMap, HashSet};
use telos_core::Span;
use telos_syntax::{ast::*, library::visit_expressions};

#[derive(Default, Clone)]
pub(crate) struct Expansion {
    pub(super) rows: super::conditional::Rows,
    dots: HashMap<Span, ExprKind>,
    pub(super) requests: HashMap<Span, String>,
    arms: HashMap<Span, Match>,
    origins: HashMap<Span, Span>,
    count: usize,
}

fn inner(p: &Pattern) -> &Pattern {
    if let PatternKind::Alias { pattern, .. } = &p.kind { pattern } else { p }
}

pub(super) fn label(arm: &MatchArm) -> Option<(&Ident, Option<&Ident>)> {
    let PatternKind::Ctor { name, args } = &inner(&arm.pattern).kind else { return None };
    name.label()?;
    let payload = args.first().and_then(|p| match &p.kind {
        PatternKind::Bind(id) => Some(id),
        _ => None,
    });
    Some((name, payload))
}

pub(crate) fn present(program: &mut Program) -> bool {
    let mut found = false;
    visit_expressions(program, &mut |e| {
        found |= matches!(&e.kind, ExprKind::Var(n) if n.starts_with('.'));
        if let ExprKind::Match(m) = &e.kind {
            found |= m.arms.iter().any(|a| label(a).is_some());
        }
    });
    found
}

pub(super) fn request_operand(e: &Expr, owner: &str) -> Option<Expr> {
    let member = match &e.kind {
        ExprKind::Call { callee, .. } => callee.as_ref(),
        _ => e,
    };
    let ExprKind::Var(n) = &member.kind else { return None };
    let name = n.strip_prefix('.')?;
    let span = member.span;
    let mut result = e.clone();
    let target = match &mut result.kind {
        ExprKind::Call { callee, .. } => callee.as_mut(),
        _ => &mut result,
    };
    target.kind = ExprKind::Member {
        object: Box::new(Expr { kind: ExprKind::Var(owner.to_owned()), span }),
        name: Ident { name: name.to_owned(), span },
    };
    Some(result)
}

impl Expansion {
    pub(super) fn select(&mut self, span: Span, family: String, name: &str) {
        let path = Type { kind: TypeKind::Hole, span };
        self.dots.insert(
            span,
            ExprKind::Member {
                object: Box::new(Expr { kind: ExprKind::TypePath(Box::new(path), family), span }),
                name: Ident { name: name.to_owned(), span },
            },
        );
    }
    pub(super) fn generated(&self, s: Span) -> bool {
        self.origins.contains_key(&s)
    }
    pub(super) fn materialize(&self, program: &mut Program, base: &mut Self) {
        self.apply(program);
        base.origins.clone_from(&self.origins);
        base.count = self.count;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.arms.is_empty() && self.dots.is_empty() && self.requests.is_empty()
    }

    pub(super) fn program(&self, program: &Program) -> Program {
        let mut result = program.clone();
        self.apply(&mut result);
        result
    }

    pub(crate) fn apply(&self, program: &mut Program) {
        // The visitor is postorder. Installing an outer arm can introduce
        // another label match, with its own specialized site.
        if self.is_empty() {
            return;
        }
        loop {
            let mut changed = false;
            visit_expressions(program, &mut |e| {
                if let Some(owner) = self.requests.get(&e.span)
                    && let Some(operand) = request_operand(e, owner)
                {
                    e.kind = ExprKind::Request(Box::new(operand), None);
                }
                if let Some(replacement) = self.dots.get(&e.span)
                    && matches!(&e.kind,ExprKind::Var(n) if n.starts_with('.'))
                {
                    e.kind = replacement.clone();
                }
                if let ExprKind::Match(m) = &mut e.kind
                    && m.arms.iter().any(|a| label(a).is_some())
                    && let Some(expanded) = self.arms.get(&e.span)
                {
                    m.arms.clone_from(&expanded.arms);
                    m.impossible_operations.clone_from(&expanded.impossible_operations);
                    changed = true;
                }
            });
            if !changed {
                break;
            }
        }
    }

    pub(super) fn restore(&self, span: &mut Span) {
        if let Some(original) = self.origins.get(span) {
            *span = *original;
        }
    }

    // Evidence and implicit conversions are keyed by site. Keep the original
    // start for source locations and distinguish copies by a synthetic end.
    fn site(&mut self, span: &mut Span) {
        let original = self.origins.get(span).copied().unwrap_or(*span);
        span.end = u32::MAX - self.origins.len() as u32;
        self.origins.insert(*span, original);
    }

    pub(crate) fn fresh_sites(&mut self, e: &mut Expr) {
        self.site(&mut e.span);
        match &mut e.kind {
            ExprKind::Call { open, .. } | ExprKind::Index { open, .. } => self.site(open),
            ExprKind::Member { name, .. } | ExprKind::OptionalMember { name, .. } => {
                self.site(&mut name.span)
            }
            _ => {}
        }
    }

    fn specialize(&mut self, body: &mut Expr, bindings: &[Stmt]) {
        crate::lift::visit(body, &mut |e| {
            self.fresh_sites(e);
        });
        let mut stmts = bindings.to_vec();
        let mut span = body.span;
        self.site(&mut span);
        stmts.push(Stmt {
            span: body.span,
            kind: StmtKind::Expr(std::mem::replace(body, Expr { kind: ExprKind::Unit, span })),
        });
        body.kind = ExprKind::Block(Block { stmts, span });
    }
}

fn binding(name: Ident, kind: ExprKind) -> Stmt {
    let span = name.span;
    Stmt { span, kind: StmtKind::Let { name, mutable: false, ty: None, init: Expr { kind, span } } }
}

impl Checker<'_> {
    pub(super) fn expand_members(&mut self, m: &Match, ty: &Ty, span: Span) -> Option<Match> {
        let (first, _) = m.arms.iter().find_map(label)?;
        let mut impossible_operations = Vec::new();
        let mut effect = None;
        let cases: Vec<(String, usize)> = match self.store.prune(ty) {
            Ty::Union(n, args) => self
                .store
                .alternatives(&n, &args)
                .into_iter()
                .map(|a| (a.name, a.fields.len()))
                .collect(),
            Ty::Packed(f) | Ty::Request(f, _) => {
                if let Ty::Interface(n, _) = self.store.prune(&f)
                    && let Some((mut sig, keys)) = self.effect_sig(&n)
                {
                    // A fixed answer index restricts both expansion and coverage.
                    // Probe a snapshot so one feasible case never constrains another.
                    // An operation is impossible only when no instantiation of the
                    // type parameters in scope makes its answer the fixed one: inside
                    // `fn f<T>`, `get -> T` stays possible for an `Int` answer.
                    if let Ty::Request(_, answer) = self.store.prune(ty)
                        && !matches!(self.store.prune(&answer), Ty::Var(_))
                    {
                        let mut store = self.store.clone();
                        if store.unify(&f, &Ty::Interface(n.clone(), keys)).is_ok() {
                            sig.ops.retain(|op| {
                                if store.clone().refine(&op.answer, &answer).is_ok() {
                                    return true;
                                }
                                impossible_operations.push(format!("{n}.{}", op.name));
                                false
                            });
                        }
                    }
                    effect = Some(n);
                    sig.ops.iter().map(|op| (op.name.clone(), op.params.len())).collect()
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        let mut arms = Vec::new();
        if cases.is_empty() {
            self.error(
                codes::PATTERN,
                "A label arm needs a known tagged union or effect interface".to_owned(),
                first.span,
            );
        }
        let mut covered = HashSet::new();
        for arm in &m.arms {
            let Some((key, payload)) = label(arm) else {
                if arm.guard.is_none()
                    && let PatternKind::Ctor { name, args }
                    | PatternKind::Request { op: name, args, .. } = &inner(&arm.pattern).kind
                    && args
                        .iter()
                        .all(|p| matches!(p.kind, PatternKind::Wild | PatternKind::Bind(_)))
                {
                    covered.insert(name.name.clone());
                }
                arms.push(arm.clone());
                continue;
            };
            let k = key.label()?;
            if payload.is_some_and(|p| p.name == k)
                || matches!(&arm.pattern.kind, PatternKind::Alias { name,.. } if name.name == k || payload.is_some_and(|p| p.name == name.name))
            {
                self.error(
                    codes::PATTERN,
                    "Label, payload and alias need distinct names".to_owned(),
                    key.span,
                );
            }
            let before = arms.len();
            for (member, arity) in &cases {
                if covered.contains(member) {
                    continue;
                }
                if self.members.count >= 4096 {
                    self.error(codes::PATTERN, "Too many expanded label arms".to_owned(), key.span);
                    break;
                }
                self.members.count += 1;
                let mut a = arm.clone();
                let at = key.span;
                let name = Ident { name: member.clone(), span: at };
                let mut bindings = vec![binding(
                    Ident { name: k.to_owned(), span: at },
                    ExprKind::Str(member.clone()),
                )];
                let mut values = Vec::new();
                let args = (0..*arity)
                    .map(|i| {
                        let kind = if let Some(p) = payload {
                            let id = Ident { name: format!("#argument{i}"), span: p.span };
                            values
                                .push(Expr { span: p.span, kind: ExprKind::Var(id.name.clone()) });
                            PatternKind::Bind(id)
                        } else {
                            PatternKind::Wild
                        };
                        Pattern { kind, span: at }
                    })
                    .collect();
                if let Some(p) = payload {
                    let value = match values.len() {
                        0 => ExprKind::Unit,
                        1 => values.remove(0).kind,
                        _ => ExprKind::Tuple(values),
                    };
                    bindings.push(binding(p.clone(), value));
                }
                let pattern = match &mut a.pattern.kind {
                    PatternKind::Alias { pattern, .. } => pattern.as_mut(),
                    _ => &mut a.pattern,
                };
                pattern.kind = if let Some(n) = &effect {
                    PatternKind::Request {
                        effect: Ident { name: n.clone(), span: at },
                        op: name,
                        args,
                    }
                } else {
                    PatternKind::Ctor { name, args }
                };
                if let Some(g) = &mut a.guard {
                    self.members.specialize(g, &bindings);
                }
                self.members.specialize(&mut a.body, &bindings);
                arms.push(a);
                if arm.guard.is_none() {
                    covered.insert(member.clone());
                }
            }
            if arms.len() == before && !cases.is_empty() {
                self.error(
                    codes::UNREACHABLE,
                    "No remaining members for this label arm".to_owned(),
                    key.span,
                );
            }
        }
        let expanded = Match {
            selected_row: m.selected_row.clone(),
            scrutinee: m.scrutinee.clone(),
            arms,
            impossible_operations,
        };
        self.members.arms.insert(span, expanded.clone());
        Some(expanded)
    }
}
