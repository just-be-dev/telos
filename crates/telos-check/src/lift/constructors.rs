//! Resolve constructor namespaces after module linking and row specialization.
//! Keep the written type for checking, even when the runtime uses an alias's target.
use super::*;
use telos_syntax::ast::{Lambda, TypeBody, TypeDecl};

/// Lower direct applications before references so only first-class uses allocate
/// a closure. The unchecked runtime shares this elaboration with checked loads.
pub(crate) fn expand(program: &mut Program, diags: &mut Vec<Diagnostic>) {
    let aliases = program
        .decls
        .iter()
        .filter(|d| matches!(d,Decl::Type(t) if matches!(t.body,TypeBody::Alias(_))))
        .cloned()
        .collect::<Vec<_>>();
    let paths = Paths::new(&aliases, &program.decls);
    for calls in [true, false] {
        telos_syntax::library::visit_expressions(program, &mut |e| {
            if matches!(
                (&e.kind, calls),
                (ExprKind::Call { .. }, true) | (ExprKind::Member { .. }, false)
            ) {
                paths.select(e, diags);
            }
        });
    }
}

#[derive(Default)]
struct Paths<'a> {
    aliases: HashMap<&'a str, &'a TypeDecl>,
    arity: HashMap<String, HashMap<String, usize>>,
}

impl<'a> Paths<'a> {
    fn new(aliases: &'a [Decl], decls: &[Decl]) -> Self {
        let mut paths = Self::default();
        for d in aliases {
            if let Decl::Type(t) = d {
                paths.aliases.insert(t.name.name.as_str(), t);
            }
        }
        for d in decls {
            if let Decl::Effect(f) = d {
                paths.arity.insert(
                    f.name.name.clone(),
                    f.cases.iter().map(|op| (op.name.name.clone(), op.params.len())).collect(),
                );
            }
        }
        paths.arity.entry("Wait".into()).or_insert_with(|| {
            [("Map", 2), ("Choose", 1), ("Sleep", 1), ("Receive", 1)]
                .into_iter()
                .map(|(n, a)| (n.into(), a))
                .collect()
        });
        paths
    }

    fn select(&self, e: &mut Expr, diags: &mut Vec<Diagnostic>) {
        let span = e.span;
        let called = matches!(e.kind, ExprKind::Call { .. });
        let member = match &mut e.kind {
            ExprKind::Call { callee, .. } => callee.as_mut(),
            _ => &mut *e,
        };
        let ExprKind::Member { object, name } = &mut member.kind else { return };
        let path = match &object.kind {
            ExprKind::TypePath(t, owner) if owner.is_empty() => t.clone(),
            ExprKind::Var(n) if self.aliases.contains_key(n.as_str()) => Box::new(Type {
                span: object.span,
                kind: TypeKind::Name {
                    name: Ident { name: n.clone(), span: object.span },
                    args: vec![],
                },
            }),
            _ => return,
        };
        let TypeKind::Name { name: head, args } = &path.kind else { return };
        let Some((owner, interface)) =
            telos_syntax::ast::constructor_path(&head.name, args, &self.aliases, |_| {})
        else {
            diags.push(error(
                codes::UNKNOWN_TYPE,
                "Expected a constructor namespace with all type arguments",
                object.span,
            ));
            return;
        };
        let Some(interface) = interface else {
            let owner = owner.to_owned();
            object.kind = ExprKind::TypePath(path, owner);
            return;
        };
        let arity =
            self.arity.get(interface).and_then(|ops| ops.get(&name.name)).copied().unwrap_or(0);
        object.kind = ExprKind::Var(interface.to_owned());
        let mut operand = std::mem::replace(e, Expr { span, kind: ExprKind::Unit });
        // Payload selections used as values are pure functions. Direct construction
        // and nullary selections need neither a closure nor an installation.
        let mut params = vec![];
        if !called && arity > 0 {
            let mut args = vec![];
            for i in 0..arity {
                let n = format!("#argument{i}");
                params.push(Param { name: Ident { name: n.clone(), span }, ty: None, span });
                args.push(Arg::Expr(Expr { kind: ExprKind::Var(n), span }));
            }
            operand =
                Expr { span, kind: ExprKind::Call { callee: Box::new(operand), open: span, args } };
        }
        let request = ExprKind::Request(Box::new(operand), Some(path));
        e.kind = if params.is_empty() {
            request
        } else {
            let stmt = Stmt { span, kind: StmtKind::Expr(Expr { span, kind: request }) };
            ExprKind::Lambda(Box::new(Lambda {
                params,
                ret: None,
                requires: None,
                body: Block { span, stmts: vec![stmt] },
            }))
        };
    }
}
