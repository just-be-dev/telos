//! Specialize structural canonical heads after interface inclusion. A suffix
//! carries the original nominal family and the number of consumed members.
use super::{Lifted, error, substitute, visit};
use crate::codes;
use std::collections::{BTreeMap, HashMap, HashSet};
use telos_core::Span;
use telos_syntax::ast::*;

fn named(id: &Ident, args: Vec<Type>) -> Type {
    Type { span: id.span, kind: TypeKind::Name { name: id.clone(), args } }
}
fn id(n: &str, span: Span) -> Ident {
    Ident { name: n.to_owned(), span }
}
fn ty_name(t: &Type) -> Option<&str> {
    if let TypeKind::Name { name, args } = &t.kind
        && args.is_empty()
    {
        Some(&name.name)
    } else {
        None
    }
}
fn apply(d: &mut ImplDecl, map: &HashMap<&str, &Type>) {
    if let Some(r) = &mut d.requires {
        for arg in r.args.iter_mut().flatten() {
            *arg = substitute(arg, map);
        }
    }
    for c in &mut d.clauses {
        visit(&mut c.body, &mut |e| {
            if let ExprKind::Block(b) = &mut e.kind {
                for s in &mut b.stmts {
                    if let StmtKind::Let { ty: Some(t), .. } = &mut s.kind {
                        *t = substitute(t, map);
                    }
                }
            }
        });
    }
}

fn collect(
    t: &TypeDecl,
    decls: &[Decl],
    args: &[Type],
    seen: &mut HashSet<String>,
    out: &mut BTreeMap<String, Vec<OpParam>>,
) {
    if !seen.insert(t.name.name.clone()) {
        return;
    }
    let TypeBody::Union(items) = &t.body else { return };
    let subst = t.params.iter().zip(args).map(|(p, a)| (p.name.as_str(), a)).collect();
    for item in items {
        match item {
            Alternative::Ctor { name, fields, .. } => {
                let mut fields = fields.clone();
                for f in &mut fields {
                    f.ty = substitute(&f.ty, &subst);
                }
                out.insert(name.name.clone(), fields);
            }
            Alternative::Spread(x) => {
                if let TypeKind::Name { name, args } = substitute(x, &subst).kind
                    && let Some(Decl::Type(inner)) =
                        decls.iter().find(|d| d.name().name == name.name)
                {
                    collect(inner, decls, &args, seen, out);
                }
            }
        }
    }
}

struct Family {
    name: Ident,
    params: Vec<Ident>,
    members: Vec<OpCase>,
    effect: bool,
}
impl Family {
    fn of(d: &Decl, decls: &[Decl]) -> Option<Self> {
        match d {
            Decl::Effect(e) => {
                let mut members = e.cases.clone();
                members.sort_by(|a, b| a.name.name.cmp(&b.name.name));
                Some(Self {
                    name: e.name.clone(),
                    params: e.type_params.clone(),
                    members,
                    effect: true,
                })
            }
            Decl::Type(t) if matches!(t.body, TypeBody::Union(_)) => {
                let mut members = BTreeMap::new();
                let args = t.params.iter().map(|p| named(p, vec![])).collect::<Vec<_>>();
                collect(t, decls, &args, &mut HashSet::new(), &mut members);
                let members = members
                    .into_iter()
                    .map(|(n, params)| OpCase {
                        name: id(&n, t.span),
                        params,
                        answer: None,
                        span: t.span,
                    })
                    .collect();
                Some(Self {
                    name: t.name.clone(),
                    params: t.params.clone(),
                    members,
                    effect: false,
                })
            }
            _ => None,
        }
    }
    fn suffix(&self, i: usize) -> Type {
        let mut n = self.name.clone();
        if i == self.members.len() {
            n.name = if self.effect { "#empty_effect" } else { "Never" }.into();
            return named(&n, vec![]);
        }
        if i > 0 {
            n.name = format!("{}#row{i}", n.name);
        }
        named(&n, self.params.iter().map(|p| named(p, vec![])).collect())
    }
    fn declare(&self, out: &mut Vec<Decl>) {
        for i in 1..self.members.len() {
            let TypeKind::Name { name, .. } = self.suffix(i).kind else { unreachable!() };
            let span = name.span;
            out.push(if self.effect {
                Decl::Effect(EffectDecl {
                    name,
                    type_params: self.params.clone(),
                    keys: self.params.len(),
                    cases: self.members[i..].to_vec(),
                    includes: vec![],
                    span,
                })
            } else {
                Decl::Type(TypeDecl {
                    name,
                    params: self.params.clone(),
                    body: TypeBody::Union(vec![Alternative::Spread(self.suffix(0))]),
                    span,
                })
            });
        }
    }
}

pub(super) fn expand(out: &mut Lifted) {
    let mut templates = vec![];
    let mut empty = false;
    out.program.decls.retain_mut(|d| {
        let Decl::Impl(i) = d else { return true };
        empty |= i.effect_args.iter().any(|t| ty_name(t) == Some("#empty_effect"));
        let Some(head) = i.effect_args.first().cloned() else { return true };
        let TypeKind::Record { fields, rest } = &head.kind else { return true };
        if !fields.iter().any(|f| f.name.label().is_some()) {
            return true;
        }
        if i.row.as_ref().is_some_and(|r| r.member != RowMember::Field) {
            templates.push(i.clone());
            return false;
        }
        let mut map = HashMap::new();
        let tail =
            Type { kind: TypeKind::Record { fields: vec![], rest: rest.clone() }, span: head.span };
        if let Some(r) = rest {
            map.insert(r.name.as_str(), &tail);
        }
        let alias = i.row.take().and_then(|r| r.alias);
        if let Some(a) = &alias {
            map.insert(a.name.as_str(), &head);
        }
        apply(i, &map);
        true
    });
    if templates.is_empty() && !empty {
        return;
    }
    let mut generated = vec![];
    if empty
        || templates
            .iter()
            .any(|t| t.row.as_ref().is_some_and(|r| matches!(r.member, RowMember::Operation(_))))
    {
        let span = Span::new(0, 0);
        generated.push(Decl::Effect(EffectDecl {
            name: id("#empty_effect", span),
            type_params: vec![],
            keys: 0,
            cases: vec![],
            includes: vec![],
            span,
        }));
    }

    for decl in &out.program.decls {
        if out.library.contains(&decl.name().name) {
            continue;
        }
        let Some(f) = Family::of(decl, &out.program.decls) else { continue };
        let mut declared = false;
        for template in &templates {
            let Some(row) = template.row.as_ref() else { continue };
            if row.hidden.contains(&f.name.name)
                || f.effect != matches!(row.member, RowMember::Operation(_))
            {
                continue;
            }
            let TypeKind::Record { fields, rest } = &template.effect_args[0].kind else {
                unreachable!()
            };
            if f.members.len() > 256 {
                out.diagnostics.push(error(
                    codes::CANONICAL,
                    "A structural row supports at most 256 members",
                    template.span,
                ));
                return;
            }
            if !declared {
                f.declare(&mut generated);
                declared = true;
            }
            for (i, op) in f.members.iter().enumerate() {
                if rest.is_none() && i + 1 != f.members.len() {
                    continue;
                }
                if generated.len() > 4096 {
                    out.diagnostics.push(error(
                        codes::CANONICAL,
                        "Too many structural row specializations",
                        template.span,
                    ));
                    return;
                }
                let mut d = template.clone();

                d.name.name.push_str(&format!("#struct{}_{i}", f.name.name));
                let head = f.suffix(i);
                let tail = f.suffix(i + 1);
                let Some(key) = fields[0].name.label() else { continue };
                let payload = payload_type(op, f.effect);
                let answer =
                    op.answer.clone().unwrap_or_else(|| named(&id("Unit", op.span), vec![]));
                let mut map = HashMap::new();
                let Some(param) = ty_name(&fields[0].ty) else { continue };
                map.insert(param, &payload);
                if let RowMember::Operation(a) = &row.member {
                    map.insert(a.name.as_str(), &answer);
                }
                if let Some(a) = &row.alias {
                    map.insert(a.name.as_str(), &head);
                }
                if let Some(r) = rest {
                    map.insert(r.name.as_str(), &tail);
                }
                // Preserve the distinction between a payload and a request for
                // the whole input, even when a recursive constructor makes the
                // two types identical after specialization.
                if !f.effect
                    && let (Some(req), Some(pattern)) = (&d.requires, &mut d.row)
                {
                    pattern.payload_requirements = req
                        .args
                        .iter()
                        .enumerate()
                        .filter_map(|(i, args)| match args.as_slice() {
                            [t] if ty_name(t) == Some(param) => Some(i),
                            _ => None,
                        })
                        .collect();
                }
                apply(&mut d, &map);
                d.effect_args = vec![head];
                d.type_params = f.params.clone();
                for stmt in &mut d.init {
                    if let StmtKind::Let { name, init, .. } = &mut stmt.kind
                        && name.name == key
                    {
                        init.kind = ExprKind::Str(op.name.name.clone());
                        d.type_params.push(name.clone());
                    }
                }
                for c in &mut d.clauses {
                    visit(&mut c.body, &mut |e| {
                        out.members.fresh_sites(e);
                        specialize(e, &f, i, row, key, &mut out.diagnostics);
                    });
                    // Direct applications have already been specialized. Remaining
                    // qualified label selections are unary constructor functions.
                    visit(&mut c.body, &mut |e| {
                        if !matches!(&e.kind, ExprKind::Member{name,..} if name.label()==Some(key))
                        {
                            return;
                        }
                        let span = e.span;
                        let n = id("#constructor_input", span);
                        let mut body = Expr {
                            span,
                            kind: ExprKind::Call {
                                callee: Box::new(e.clone()),
                                args: vec![Arg::Expr(Expr {
                                    span,
                                    kind: ExprKind::Var(n.name.clone()),
                                })],
                                open: span,
                            },
                        };
                        specialize(&mut body, &f, i, row, key, &mut out.diagnostics);
                        if !matches!(body.kind, ExprKind::Block(_)) {
                            return;
                        }
                        let param = Param { name: n, ty: Some(payload_type(op, f.effect)), span };
                        e.kind = ExprKind::Lambda(Box::new(Lambda {
                            params: vec![param],
                            ret: None,
                            requires: None,
                            body: Block {
                                span,
                                stmts: vec![Stmt { span, kind: StmtKind::Expr(body) }],
                            },
                        }));
                    });
                }
                generated.push(Decl::Impl(d));
            }
        }
    }
    out.program.decls.extend(generated);
}

fn param_name(p: &OpParam, i: usize) -> Ident {
    p.name.clone().unwrap_or_else(|| id(&format!("arg{i}"), p.span))
}
fn payload_type(op: &OpCase, effect: bool) -> Type {
    if effect {
        let fields = op
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| FieldType { name: param_name(p, i), ty: p.ty.clone() })
            .collect();
        Type { kind: TypeKind::Record { fields, rest: None }, span: op.span }
    } else if op.params.len() == 1 {
        op.params[0].ty.clone()
    } else {
        Type {
            kind: TypeKind::Tuple(op.params.iter().map(|p| p.ty.clone()).collect()),
            span: op.span,
        }
    }
}

fn specialize(
    e: &mut Expr,
    f: &Family,
    i: usize,
    row: &RowPattern,
    key: &str,
    diags: &mut Vec<telos_core::Diagnostic>,
) {
    let op = &f.members[i];
    let TypeKind::Name { name: owner, .. } = f.suffix(i).kind else { unreachable!() };
    let span = e.span;
    if let ExprKind::Match(m) = &mut e.kind {
        let mut selected = false;
        let mut remainder = None;
        m.arms.retain_mut(|arm| {
            if let PatternKind::Bind(n) = &mut arm.pattern.kind
                && n.name.starts_with("..")
            {
                if !selected {
                    diags.push(error(
                        codes::PATTERN,
                        "A remainder needs an unguarded selected member first",
                        n.span,
                    ));
                }
                n.name.drain(..2);
                remainder = Some(n.span);
                return i + 1 < f.members.len();
            }
            let p = match &mut arm.pattern.kind {
                PatternKind::Alias { pattern, .. } => pattern.as_mut(),
                _ => &mut arm.pattern,
            };
            let PatternKind::Ctor { name, args } = &p.kind else { return true };
            if name.label() != Some(key) {
                return true;
            }
            selected |= arm.guard.is_none();
            let bind = args.first().and_then(|p| {
                if let PatternKind::Bind(n) = &p.kind { Some(n.clone()) } else { None }
            });
            let mut vars = vec![];
            let args = op
                .params
                .iter()
                .enumerate()
                .map(|(j, _)| {
                    let n = id(&format!("#row_arg{j}"), p.span);
                    vars.push(Expr { kind: ExprKind::Var(n.name.clone()), span: p.span });
                    Pattern {
                        kind: if bind.is_some() { PatternKind::Bind(n) } else { PatternKind::Wild },
                        span: p.span,
                    }
                })
                .collect();
            p.kind = if f.effect {
                PatternKind::Request { effect: owner.clone(), op: op.name.clone(), args }
            } else {
                PatternKind::Ctor { name: op.name.clone(), args }
            };
            if let Some(n) = bind {
                let value = if f.effect {
                    ExprKind::Record(
                        vars.into_iter()
                            .enumerate()
                            .map(|(j, value)| RecordEntry::Field {
                                name: param_name(&op.params[j], j),
                                value,
                            })
                            .collect(),
                    )
                } else {
                    match vars.len() {
                        0 => ExprKind::Unit,
                        1 => vars.remove(0).kind,
                        _ => ExprKind::Tuple(vars),
                    }
                };
                for body in arm.guard.iter_mut().chain(std::iter::once(&mut arm.body)) {
                    let span = body.span;
                    let init = Expr { kind: value.clone(), span: n.span };
                    let stmts = vec![
                        Stmt {
                            span: n.span,
                            kind: StmtKind::Let { name: n.clone(), init, mutable: false, ty: None },
                        },
                        Stmt { span, kind: StmtKind::Expr(body.clone()) },
                    ];
                    body.kind = ExprKind::Block(Block { stmts, span });
                }
            }
            true
        });
        if selected {
            m.selected_row = Some((owner.name.clone(), remainder));
            if !f.effect {
                // Recursive fields can reintroduce the full family into
                // coverage. The subject still excludes the consumed tags.
                m.impossible_operations.extend(f.members[..i].iter().map(|m| m.name.name.clone()));
            }
        }
        return;
    }
    let ExprKind::Call { callee, args, open } = &e.kind else { return };
    let alias = |n: &str| row.alias.as_ref().is_some_and(|a| a.name == n);
    let qualified = match &callee.kind {
        ExprKind::Member { object, name } if name.label() == Some(key) => match &object.kind {
            ExprKind::Var(n) => !f.effect && alias(n),
            ExprKind::TypePath(t, _) if f.effect => {
                matches!(&t.kind,TypeKind::Name{name,args} if name.name=="Effect" && matches!(args.as_slice(),[a] if ty_name(a).is_some_and(alias)))
            }
            _ => false,
        },
        ExprKind::List(items) if !f.effect => {
            matches!(items.as_slice(),[Expr{kind:ExprKind::Var(n),..}] if n==key)
        }
        _ => false,
    };
    if !qualified {
        return;
    }
    let [Arg::Expr(value)] = args.as_slice() else {
        diags.push(error(codes::PATTERN, "A computed constructor takes one payload", span));
        return;
    };
    let init = value.clone();
    let binding = id("#row_payload", span);
    let var = Expr { kind: ExprKind::Var(binding.name.clone()), span };
    let member = Expr {
        span,
        kind: ExprKind::Member {
            object: Box::new(Expr { span, kind: ExprKind::Var(owner.name) }),
            name: op.name.clone(),
        },
    };
    let mut patterns = vec![];
    let arguments = op
        .params
        .iter()
        .enumerate()
        .map(|(j, p)| {
            let kind = if f.effect {
                ExprKind::Member { object: Box::new(var.clone()), name: param_name(p, j) }
            } else if op.params.len() == 1 {
                var.kind.clone()
            } else {
                let n = id(&format!("#part{j}"), span);
                patterns.push(Pattern { kind: PatternKind::Bind(n.clone()), span });
                ExprKind::Var(n.name)
            };
            Arg::Expr(Expr { kind, span })
        })
        .collect::<Vec<_>>();
    let mut body = if arguments.is_empty() {
        member
    } else {
        Expr {
            kind: ExprKind::Call { callee: Box::new(member), args: arguments, open: *open },
            span,
        }
    };
    if f.effect {
        body = Expr { kind: ExprKind::Request(Box::new(body), None), span };
    }
    if !patterns.is_empty() {
        let pattern = Pattern { kind: PatternKind::Tuple(patterns), span };
        let arms = vec![MatchArm { span, pattern, guard: None, body }];
        body = Expr {
            kind: ExprKind::Match(Box::new(Match {
                scrutinee: var,
                arms,
                selected_row: None,
                impossible_operations: vec![],
            })),
            span,
        };
    }
    let stmts = vec![
        Stmt {
            span,
            kind: StmtKind::Let {
                name: binding,
                mutable: false,
                ty: Some(payload_type(op, f.effect)),
                init,
            },
        },
        Stmt { span, kind: StmtKind::Expr(body) },
    ];
    e.kind = ExprKind::Block(Block { stmts, span });
}
