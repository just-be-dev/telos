//! Erase polymorphic labels after checking. The executable program contains
//! ordinary field names and string literals. Share one body per selected field.
use crate::report::LabelUse;
use std::collections::{HashMap, HashSet};
use telos_syntax::ast::*;

pub(crate) fn specialize(mut program: Program, uses: &[LabelUse]) -> Program {
    let calls: HashMap<_, _> = uses.iter().filter_map(|u| Some((u.call?, u))).collect();
    if !calls.is_empty() {
        telos_syntax::library::visit_expressions(&mut program, &mut |e| {
            if let ExprKind::Var(n) = &mut e.kind
                && let Some(u) = calls.get(&e.span)
                && u.owner == *n
            {
                *n = u.specialized();
            }
        });
    }
    let mut done = HashSet::new();
    let mut output = Vec::new();
    for u in uses {
        if !done.insert((&u.owner, &u.field)) {
            continue;
        }
        let Some(d) = program.decls.iter().find(|d| d.name().name == u.owner) else { continue };
        let mut one = Program { decls: vec![d.clone()] };
        let key = &u.field;
        match &mut one.decls[0] {
            Decl::Fn(f) => {
                f.name.name = u.specialized();
                bind(&mut f.body.stmts, &f.type_params, key);
            }
            Decl::Impl(i) => {
                i.name.name = u.specialized();
                bind(&mut i.init, &i.type_params, key);
                for clause in &mut i.clauses {
                    for p in &mut clause.patterns {
                        pattern(p, key);
                    }
                }
            }
            _ => continue,
        }
        telos_syntax::library::visit_expressions(&mut one, &mut |e| match &mut e.kind {
            ExprKind::Member { name, .. } if name.label().is_some() => name.name = key.clone(),
            ExprKind::Record(entries) => {
                for entry in entries {
                    if let RecordEntry::Field { name, .. } = entry
                        && name.label().is_some()
                    {
                        name.name = key.clone();
                    }
                }
            }
            ExprKind::Block(b) => statements(&mut b.stmts, key),
            ExprKind::Lambda(l) => statements(&mut l.body.stmts, key),
            ExprKind::If(i) => branches(i, key),
            ExprKind::Loop(l) => {
                if let LoopKind::For { binder, .. } = &mut l.kind {
                    pattern(binder, key);
                }
                statements(&mut l.body.stmts, key);
            }
            ExprKind::Match(m) => {
                for a in &mut m.arms {
                    pattern(&mut a.pattern, key)
                }
            }
            ExprKind::Catch { arms, .. } => {
                for a in arms {
                    pattern(&mut a.pattern, key)
                }
            }
            _ => {}
        });
        output.extend(one.decls);
    }
    // Templates have no runtime label argument. In particular, they cannot
    // be invoked through an untyped host entry point.
    let symbolic = |t: &Type| matches!(&t.kind, TypeKind::Record{fields,..} if fields.iter().any(|f|f.name.label().is_some()));
    program.decls.retain(|d| match d {
        Decl::Fn(f) => !f.params.iter().filter_map(|p| p.ty.as_ref()).any(symbolic),
        Decl::Impl(i) => !i.effect_args.iter().any(symbolic),
        _ => true,
    });
    program.decls.extend(output);
    program
}

// The parser anchors the spelling binding at the label declaration.
// Evidence capture can insert more statements before that binding.
fn bind(ss: &mut [Stmt], params: &[Ident], key: &str) {
    for stmt in &mut *ss {
        if let StmtKind::Let { init: Expr { kind: ExprKind::Str(s), .. }, .. } = &mut stmt.kind
            && params.iter().any(|p| p.span == stmt.span)
        {
            key.clone_into(s);
        }
    }
    statements(ss, key);
}

fn statements(ss: &mut [Stmt], key: &str) {
    for s in ss {
        if let StmtKind::LetPattern { pattern: p, .. } = &mut s.kind {
            pattern(p, key);
        }
    }
}
fn branches(i: &mut If, key: &str) {
    statements(&mut i.then.stmts, key);
    match &mut i.otherwise {
        Some(Else::If(other)) => branches(other, key),
        Some(Else::Block(b)) => statements(&mut b.stmts, key),
        None => {}
    }
}
fn pattern(p: &mut Pattern, key: &str) {
    match &mut p.kind {
        PatternKind::Record { fields, .. } => {
            for f in fields {
                if f.name.label().is_some() {
                    key.clone_into(&mut f.name.name);
                }
                if let Some(sub) = &mut f.pattern {
                    pattern(sub, key);
                }
            }
        }
        PatternKind::Tuple(ps)
        | PatternKind::Or(ps)
        | PatternKind::Ctor { args: ps, .. }
        | PatternKind::Request { args: ps, .. } => {
            for sub in ps {
                pattern(sub, key);
            }
        }
        PatternKind::Alias { pattern: p, .. } => pattern(p, key),
        _ => {}
    }
}
