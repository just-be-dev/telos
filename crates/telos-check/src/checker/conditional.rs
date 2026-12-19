//! Check open label matches with rigid member types. A direct call closes
//! the family, but keeps its keys polymorphic. Rechecking that specialization
//! uses the ordinary match, coverage, and evidence machinery.
use super::{Checker, members::label};
use crate::{
    codes,
    types::{Ty, VarId},
};
use std::collections::{BTreeMap, HashMap, HashSet};
use telos_core::Span;
use telos_syntax::ast::*;

#[derive(Clone)]
struct Template {
    key: String,
    index: usize,
    packed: bool,
    needs: Vec<(String, Option<String>)>,
}

#[derive(Default, Clone)]
pub(super) struct Rows {
    current: Option<(String, Vec<Ty>)>,
    templates: HashMap<String, Template>,
    hidden: HashSet<VarId>,
    calls: BTreeMap<String, (String, String, Vec<Span>)>,
    // Locations in the template at which evidence depends on a member.
    pub(super) deferred: HashSet<(u32, String)>,
    pub(super) inferred: BTreeMap<String, Vec<(String, Vec<Type>)>>,
}

impl Checker<'_> {
    pub(super) fn begin_rows(&mut self, name: &str, params: &[Ty]) {
        self.members.rows.current = Some((name.into(), params.to_vec()));
    }
    pub(super) fn end_rows(&mut self, sig: &Ty, span: Span) {
        self.members.rows.current = None;
        if self.has_member(std::slice::from_ref(sig)) {
            self.error(codes::PATTERN, "A hidden member type cannot escape a label match", span);
        }
    }
    pub(super) fn has_member(&self, args: &[Ty]) -> bool {
        if self.members.rows.hidden.is_empty() {
            return false;
        }
        let mut vars = HashSet::new();
        for t in args {
            self.store.free_vars(t, &mut vars);
        }
        !vars.is_disjoint(&self.members.rows.hidden)
    }
    fn family(&self, t: &Ty, packed: bool) -> Ty {
        match self.store.prune(t) {
            Ty::Packed(f) if packed => self.store.prune(&f),
            t if !packed => t,
            _ => Ty::Unknown,
        }
    }
    fn register_row(&mut self, v: VarId, packed: bool, span: Span) -> bool {
        let Some((name, params)) = &self.members.rows.current else { return false };
        let Some((key, _)) = self.type_params.iter().find(|(_, t)| matches!(t,Ty::Var(w) if *w==v))
        else {
            return false;
        };
        let Some(index) =
            params.iter().position(|p| matches!(self.family(p,packed),Ty::Var(w) if w==v))
        else {
            return false;
        };
        let t = self.members.rows.templates.entry(name.clone()).or_insert_with(|| Template {
            key: key.clone(),
            index,
            packed,
            needs: vec![],
        });
        if t.key != *key || t.packed != packed {
            self.error(
                codes::PATTERN,
                "Only one open member family per function is supported",
                span,
            );
        }
        true
    }
    pub(super) fn open_row(&mut self, m: &Match, ty: &Ty, span: Span) -> bool {
        if !m.arms.iter().any(|a| label(a).is_some()) {
            return false;
        }
        let packed = matches!(self.store.prune(ty), Ty::Packed(_));
        let Some(v) = self.store.rigid_of(&self.family(ty, packed)) else { return false };
        if !self.register_row(v, packed, span) {
            return false;
        }
        let mut covered = false;
        for a in &m.arms {
            if covered {
                self.error(codes::UNREACHABLE, "Unreachable label arm", a.span)
            }
            if label(a).is_none()
                && !matches!(a.pattern.kind, PatternKind::Wild | PatternKind::Bind(_))
            {
                self.error(
                    codes::PATTERN,
                    "An open family needs a label or catch-all pattern",
                    a.span,
                );
            }
            covered |= a.guard.is_none();
        }
        if !covered {
            self.error(codes::NON_EXHAUSTIVE, "An open family needs an unguarded arm", span)
        }
        true
    }
    fn hidden_member(&mut self, name: &str) -> Ty {
        let t = self.store.rigid(name);
        if let Ty::Var(v) = t {
            self.members.rows.hidden.insert(v);
        }
        t
    }
    pub(super) fn bind_member(&mut self, a: &MatchArm, ty: &Ty) -> bool {
        let Some((id, p)) = label(a) else { return false };
        let k = id.label().unwrap_or_default();
        if p.is_some_and(|p| p.name == k)
            || matches!(&a.pattern.kind,PatternKind::Alias{name,..} if name.name==k || p.is_some_and(|p|p.name==name.name))
        {
            self.error(codes::PATTERN, "Label, payload and alias need distinct names", id.span);
        }
        self.scope.define(k, Ty::Str, false);
        if let Some(p) = p {
            let payload = self.hidden_member("Payload");
            self.scope.define(&p.name, payload, false);
        }
        if let PatternKind::Alias { name, .. } = &a.pattern.kind {
            let alias = match self.store.prune(ty) {
                Ty::Packed(f) => Ty::Request(f, Box::new(self.hidden_member("Answer"))),
                t => t,
            };
            self.scope.define(&name.name, alias, false);
        }
        true
    }
    pub(super) fn row_need(
        &mut self,
        owner: &str,
        effect: &str,
        instance: Option<String>,
        span: Span,
    ) {
        if let Some(t) = self.members.rows.templates.get_mut(owner) {
            let entry = (effect.to_owned(), instance);
            if !t.needs.contains(&entry) {
                t.needs.push(entry)
            }
            self.members.rows.deferred.insert((span.start, effect.into()));
        }
    }
    pub(super) fn row_call(
        &mut self,
        name: &str,
        params: &[Ty],
        span: Span,
        at: Span,
        holes: bool,
    ) {
        let Some(t) = self.members.rows.templates.get(name).cloned() else { return };
        if holes {
            self.error(codes::PATTERN, "Call a member-polymorphic function directly", span);
            return;
        }
        let Some(param) = params.get(t.index) else { return };
        match self.family(param, t.packed) {
            Ty::Interface(n, _) if t.packed => self.specialize_call(name, n, span),
            Ty::Union(n, _) if !t.packed => self.specialize_call(name, n, span),
            Ty::Var(v) if self.register_row(v, t.packed, span) => {
                if let Some((owner, _)) = self.members.rows.current.clone() {
                    for (e, instance) in t.needs {
                        let mut e = e;
                        if instance.is_none() {
                            let Some(row) = self.members.rows.templates.get(&owner) else {
                                continue;
                            };
                            e = row.key.clone();
                            if self.site_env.declared.iter().any(|(n, _)| {
                                n.strip_prefix(super::canonical::PARAM_SLOT) == Some(&e)
                            }) {
                                continue;
                            }
                        }
                        if self.site_env.written {
                            self.error(
                                codes::AMBIGUOUS,
                                "A conditional requirement cannot be discharged by this bound",
                                at,
                            );
                        }
                        self.row_need(&owner, &e, instance, at);
                    }
                }
            }
            _ => self.error(
                codes::PATTERN,
                if t.packed {
                    "Expected a known effect interface"
                } else {
                    "Expected a tagged union for this label match"
                },
                span,
            ),
        }
    }
    fn specialize_call(&mut self, name: &str, family: String, span: Span) {
        let key = format!("#members:{name}:{family}");
        self.members
            .rows
            .calls
            .entry(key)
            .or_insert_with(|| (name.into(), family, vec![]))
            .2
            .push(span);
    }
}

impl Rows {
    pub(super) fn contains(&self, name: &str) -> bool {
        self.templates.contains_key(name)
    }
    pub(super) fn needs(&self, name: &str) -> Vec<String> {
        self.templates
            .get(name)
            .map(|t| t.needs.iter().map(|(e, _)| e.clone()).collect())
            .unwrap_or_default()
    }
    pub(super) fn report(&self, name: &str) -> Option<crate::MemberRow> {
        let t = self.templates.get(name)?;
        Some(crate::MemberRow {
            parameter: t.index,
            packed: t.packed,
            instances: t.needs.iter().filter_map(|(_, i)| i.clone()).collect(),
        })
    }
}

fn named(id: Ident, args: Vec<Type>) -> Type {
    Type { span: id.span, kind: TypeKind::Name { name: id, args } }
}

impl super::members::Expansion {
    // Only persist syntax and source locations across passes. Type variable
    // IDs and evidence plans belong to a single checker invocation.
    pub(crate) fn specialize_rows(&self, out: &mut crate::lift::Lifted) -> bool {
        if self.rows.calls.is_empty() && self.rows.inferred.is_empty() {
            return false;
        }
        // Calls inside a concrete label arm have distinct generated spans.
        // Materialize these arms before rewriting their callee expressions.
        if self.rows.calls.values().any(|(_, _, sites)| {
            sites.iter().any(|s| self.generated(*s) && !out.members.generated(*s))
        }) {
            self.materialize(&mut out.program, &mut out.members);
        }
        let mut renames = HashMap::new();
        for (key, (name, family, sites)) in &self.rows.calls {
            let Some(t) = self.rows.templates.get(name) else { continue };
            let Some(Decl::Fn(d)) = out.program.decls.iter().find(|d| d.name().name == *name)
            else {
                continue;
            };
            let mut d = d.clone();
            let span = d.name.span;
            let arity = match out.program.decls.iter().find(|d| d.name().name == *family) {
                Some(Decl::Effect(e)) => e.type_params.len(),
                Some(Decl::Type(t)) => t.params.len(),
                _ => {
                    out.diagnostics.push(crate::lift::error(
                        codes::PATTERN,
                        "Unknown member family",
                        span,
                    ));
                    return true;
                }
            };
            for site in sites {
                renames.insert(*site, key.clone());
            }
            if out.program.decls.iter().any(|d| d.name().name == *key) {
                continue;
            }
            if out.program.decls.iter().filter(|d| d.name().name.starts_with("#members:")).count()
                >= 4096
            {
                out.diagnostics.push(crate::lift::error(
                    codes::PATTERN,
                    "Too many member specializations",
                    span,
                ));
                return true;
            }
            let id = Ident { name: family.clone(), span };
            d.name.name = key.clone();
            d.type_params.retain(|p| p.name != t.key);
            let args = (0..arity)
                .map(|i| {
                    let p = Ident { name: format!("#key{i}"), span };
                    d.type_params.push(p.clone());
                    named(p, vec![])
                })
                .collect::<Vec<_>>();
            let family_ty = named(id.clone(), args.clone());
            let map = HashMap::from([(t.key.as_str(), &family_ty)]);
            let subst = |ty: &mut Type| *ty = crate::lift::substitute(ty, &map);
            for ty in d.params.iter_mut().filter_map(|p| p.ty.as_mut()).chain(&mut d.ret) {
                subst(ty)
            }
            if let Some(r) = &mut d.requires {
                for ty in r.args.iter_mut().flatten() {
                    subst(ty)
                }
                for (e, a) in r.effects.iter_mut().flatten().zip(&mut r.args) {
                    if e.name == t.key {
                        *e = id.clone();
                        *a = args.clone();
                    }
                }
            }
            let local = |b: &mut Block| {
                for s in &mut b.stmts {
                    if let StmtKind::Let { ty: Some(t), .. } = &mut s.kind {
                        subst(t)
                    }
                }
            };
            local(&mut d.body);
            crate::lift::visit_stmts(&mut d.body.stmts, &mut |e| {
                out.members.fresh_sites(e);
                match &mut e.kind {
                    ExprKind::Block(b) => local(b),
                    ExprKind::Lambda(l) => {
                        local(&mut l.body);
                        for ty in
                            l.params.iter_mut().filter_map(|p| p.ty.as_mut()).chain(&mut l.ret)
                        {
                            subst(ty)
                        }
                        if let Some(r) = &mut l.requires {
                            for ty in r.args.iter_mut().flatten() {
                                subst(ty)
                            }
                        }
                    }
                    _ => {}
                }
            });
            out.program.decls.push(Decl::Fn(d));
        }
        out.members.rows.deferred.extend(self.rows.deferred.iter().cloned());
        telos_syntax::library::visit_expressions(&mut out.program, &mut |e| {
            if let ExprKind::Var(n) = &mut e.kind
                && let Some(key) = renames.remove(&e.span)
            {
                *n = key
            }
        });
        // A body can call another template. Wait for all its calls to
        // specialize before freezing a prerequisite list for that body.
        if !self.rows.calls.is_empty() {
            return true;
        }
        for (name, needs) in &self.rows.inferred {
            if let Some(Decl::Impl(d)) =
                out.program.decls.iter_mut().find(|d| d.name().name == *name)
            {
                let span = d.name.span;
                d.requires = Some(Requires {
                    effects: Some(
                        needs.iter().map(|(n, _)| Ident { name: n.clone(), span }).collect(),
                    ),
                    args: needs.iter().map(|(_, args)| args.clone()).collect(),
                    bindings: vec![None; needs.len()].into(),
                    spreads: Box::default(),
                    span,
                });
            }
        }
        true
    }
    pub(crate) fn remove_templates(&self, program: &mut Program) {
        program.decls.retain(|d| !self.rows.contains(&d.name().name));
    }
}

impl Checker<'_> {
    // Reify only types expressible in the specialized header. The next
    // pass checks coverage, key improvement and decrease exactly as for a
    // written prerequisite. Never guess a name for an inference variable.
    fn header_type(&self, t: &Ty, params: &[(String, Ty)], span: Span) -> Option<Type> {
        let recur = |t: &Ty| self.header_type(t, params, span);
        let id = |name: &str| Ident { name: name.into(), span };
        let simple = match self.store.prune(t) {
            Ty::Int => "Int",
            Ty::Float => "Float",
            Ty::Str => "String",
            Ty::Bool => "Bool",
            Ty::Unit => "Unit",
            Ty::Never => "Never",
            Ty::Range => "Range",
            Ty::Var(v) => params.iter().find(|(_, p)| matches!(p, Ty::Var(w) if *w==v))?.0.as_str(),
            Ty::Tuple(items) => {
                return Some(Type {
                    kind: TypeKind::Tuple(items.iter().map(recur).collect::<Option<_>>()?),
                    span,
                });
            }
            Ty::Record(fields, None) => {
                return Some(Type {
                    kind: TypeKind::Record {
                        fields: fields
                            .iter()
                            .map(|(k, v)| Some(FieldType { name: id(k), ty: recur(v)? }))
                            .collect::<Option<_>>()?,
                        rest: None,
                    },
                    span,
                });
            }
            Ty::Union(n, args) | Ty::Interface(n, args) => {
                return Some(named(id(&n), args.iter().map(recur).collect::<Option<_>>()?));
            }
            Ty::List(t) => return Some(named(id("List"), vec![recur(&t)?])),
            Ty::Option(t) => return Some(named(id("Option"), vec![recur(&t)?])),
            Ty::Packed(t) => return Some(named(id("Effect"), vec![recur(&t)?])),
            Ty::Request(f, a) => return Some(named(id("Effect"), vec![recur(&f)?, recur(&a)?])),
            _ => return None,
        };
        Some(named(id(simple), vec![]))
    }
    pub(super) fn infer_prerequisite(&mut self, name: &str, effect: &str, args: &[Ty]) -> bool {
        let Some(params) = self.fn_type_params.get(name) else { return false };
        let Some(super::Global::Checked(decl)) = self.decls.get(name) else { return false };
        let Some(types) = args
            .iter()
            .map(|t| self.header_type(t, params, decl.span()))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let needs = self.members.rows.inferred.entry(name.into()).or_default();
        let need = (effect.to_owned(), types);
        if !needs.contains(&need) {
            needs.push(need)
        }
        true
    }
}
