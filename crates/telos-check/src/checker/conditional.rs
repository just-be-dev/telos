//! A fold belongs to the callable's requirement row. Its family variable
//! is shared with the signature, while payload and answer binders stay
//! rigid. Lowering still closes one family at a time and uses the ordinary
//! match, coverage, and evidence machinery for each concrete arm.
use super::{Checker, members::label};
use crate::{
    codes,
    types::{Ty, VarId},
};
use std::collections::{BTreeMap, HashMap, HashSet};
use telos_core::Span;
use telos_syntax::ast::*;

use crate::requirements::{Fold, ReqId};

#[derive(Clone)]
struct Demand {
    name: String,
    family: String,
    key: String,
    sites: Vec<Span>,
}

#[derive(Default, Clone)]
pub(super) struct Rows {
    pending: Vec<(String, Span, Span, ReqId)>,
    current: Option<(String, Vec<Ty>, ReqId)>,
    templates: HashMap<String, ReqId>,
    hidden: HashMap<VarId, String>,
    pub(super) callback: Option<Span>,
    calls: BTreeMap<String, Demand>,
    // Locations in the template at which evidence depends on a member.
    pub(super) deferred: HashSet<(u32, String)>,
    pub(super) inferred: BTreeMap<String, Vec<(String, Vec<Type>)>>,
}

impl Checker<'_> {
    pub(super) fn begin_rows(&mut self, name: &str, params: &[Ty], row: ReqId) {
        self.members.rows.current = Some((name.into(), params.to_vec(), row));
    }
    pub(super) fn end_rows(&mut self, sig: &Ty, span: Span) {
        // Lambdas, partial applications and local aliases can learn their
        // family from a later argument or use of the same monomorphic value.
        for (name, site, at, q) in std::mem::take(&mut self.members.rows.pending) {
            self.solve_member_call(&name, site, at, q);
        }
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
        vars.iter().any(|v| self.members.rows.hidden.contains_key(v))
    }
    fn family(&self, t: &Ty, packed: bool) -> Ty {
        match self.store.prune(t) {
            Ty::Packed(f) if packed => self.store.prune(&f),
            t if !packed => t,
            _ => Ty::Unknown,
        }
    }
    fn register_row(&mut self, v: VarId, packed: bool, span: Span) -> Option<String> {
        let (name, params, row) = self.members.rows.current.as_ref()?;
        let (key, _) = self.type_params.iter().find(|(_, t)| matches!(t,Ty::Var(w) if *w==v))?;
        let index = params.iter().position(|p| {
            let mut vars = HashSet::new();
            self.store.free_vars(p, &mut vars);
            vars.contains(&v)
        })?;
        self.members.rows.templates.insert(name.clone(), *row);
        let folds = &mut self.store.reqs.contract_mut(*row).folds;
        if let Some(f) = folds.iter().find(|f| f.key == *key) {
            if f.packed != packed {
                self.error(codes::PATTERN, "Inconsistent member family", span);
                return None;
            }
        } else {
            folds.push(Fold {
                key: key.clone(),
                index,
                family: Ty::Var(v),
                packed,
                needs: vec![],
                dispatch: false,
            });
        }
        Some(key.clone())
    }
    pub(super) fn open_row(&mut self, m: &Match, ty: &Ty, span: Span) -> bool {
        if !m.arms.iter().any(|a| label(a).is_some()) {
            return false;
        }
        let packed = matches!(self.store.prune(ty), Ty::Packed(_));
        let Some(v) = self.store.rigid_of(&self.family(ty, packed)) else { return false };
        if self.register_row(v, packed, span).is_none() {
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
    fn hidden_member(&mut self, name: &str, key: &str) -> Ty {
        let t = self.store.member_binder(name);
        if let Ty::Var(v) = t {
            self.members.rows.hidden.insert(v, key.into());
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
        let packed = matches!(self.store.prune(ty), Ty::Packed(_));
        let Some(v) = self.store.rigid_of(&self.family(ty, packed)) else { return false };
        let Some(key) = self.register_row(v, packed, a.span) else { return false };
        self.scope.define(k, Ty::Str, false);
        if let Some(p) = p {
            let payload = self.hidden_member("Payload", &key);
            self.scope.define(&p.name, payload, false);
        }
        if let PatternKind::Alias { name, .. } = &a.pattern.kind {
            let alias = match self.store.prune(ty) {
                Ty::Packed(f) => Ty::Request(f, Box::new(self.hidden_member("Answer", &key))),
                t => t,
            };
            self.scope.define(&name.name, alias, false);
        }
        true
    }
    pub(super) fn member_need(&mut self, owner: &str, effect: &str, args: &[Ty], span: Span) {
        let mut vars = HashSet::new();
        for a in args {
            self.store.free_vars(a, &mut vars)
        }
        let keys: HashSet<_> =
            vars.iter().filter_map(|v| self.members.rows.hidden.get(v).cloned()).collect();
        // A nested match may mention binders from both arms in one
        // instance. Retain that dependency on every participating fold.
        for key in keys {
            self.row_need(owner, &key, effect, Some(args), span);
        }
    }
    pub(super) fn row_need(
        &mut self,
        owner: &str,
        key: &str,
        effect: &str,
        args: Option<&[Ty]>,
        span: Span,
    ) {
        let Some(&q) = self.members.rows.templates.get(owner) else { return };
        let Some(c) = self.store.reqs.contract(q) else { return };
        let Some(index) = c.folds.iter().position(|f| f.key == key) else { return };
        if let Some(args) = args {
            let repeated = c.folds[index].needs.iter().any(|(e, prior)| {
                e == effect
                    && prior.len() == args.len()
                    && prior
                        .iter()
                        .zip(args)
                        .all(|(a, b)| super::canonical::same(&self.store, a, b))
            });
            if !repeated {
                self.store.reqs.contract_mut(q).folds[index]
                    .needs
                    .push((effect.into(), args.to_vec()));
            }
        } else {
            self.store.reqs.contract_mut(q).folds[index].dispatch = true;
        }
        self.members.rows.deferred.insert((span.start, effect.into()));
    }

    // Solve independent folds after argument unification. Only lowering needs
    // a concrete body. A still-open fold travels to the caller's row.
    pub(super) fn row_call(&mut self, name: &str, span: Span, at: Span, q: ReqId) {
        if !self.members.rows.contains(name) {
            return;
        }
        if self.members.rows.current.is_some() {
            self.members.rows.pending.push((name.to_owned(), span, at, q));
        } else {
            self.solve_member_call(name, span, at, q)
        }
    }
    fn solve_member_call(&mut self, name: &str, span: Span, at: Span, q: ReqId) {
        let Some(c) = self.store.reqs.contract(q) else { return };
        let mut specialized = false;
        for f in c.folds.clone() {
            let actual = self.store.prune(&f.family);
            let family = match actual {
                Ty::Interface(n, _) if f.packed => n,
                Ty::Union(n, _) if !f.packed => n,
                Ty::Var(v) if self.store.rigid_of(&Ty::Var(v)).is_some() => {
                    let Some(key) = self.register_row(v, f.packed, span) else {
                        self.error(
                            codes::PATTERN,
                            "The member family must be determined by a parameter",
                            span,
                        );
                        continue;
                    };
                    let Some((owner, _, _)) = self.members.rows.current.clone() else { continue };
                    let dispatch = f.dispatch
                        && !self.site_env.declared.iter().any(|(n, _)| {
                            n.strip_prefix(super::canonical::PARAM_SLOT) == Some(&key)
                        });
                    if self.site_env.written && (dispatch || !f.needs.is_empty()) {
                        self.error(
                            codes::AMBIGUOUS,
                            "A conditional requirement cannot be discharged by this bound",
                            at,
                        );
                    }
                    if dispatch {
                        self.row_need(&owner, &key, &key, None, at);
                    }
                    for (e, args) in f.needs {
                        self.row_need(&owner, &key, &e, Some(&args), at)
                    }
                    continue;
                }
                _ => {
                    self.error(
                        codes::PATTERN,
                        if f.packed {
                            "Expected a known effect interface"
                        } else {
                            "Expected a tagged union for this label match"
                        },
                        span,
                    );
                    continue;
                }
            };
            // Specialize one axis per pass. The resulting body can still
            // be polymorphic in its other families and in all family keys.
            if !specialized {
                let id = format!("#members:{name}:{}:{family}", f.key);
                self.members
                    .rows
                    .calls
                    .entry(id)
                    .or_insert_with(|| Demand {
                        name: name.into(),
                        key: f.key,
                        family,
                        sites: vec![],
                    })
                    .sites
                    .push(span);
                specialized = true
            }
        }
    }
    pub(super) fn member_reports(&self, q: ReqId) -> Vec<crate::MemberRow> {
        let Some(c) = self.store.reqs.contract(q) else { return vec![] };
        c.folds
            .iter()
            .map(|f| {
                let mut instances = vec![];
                for (e, args) in &f.needs {
                    let shown = self.fmt_instance(e, args);
                    if !instances.contains(&shown) {
                        instances.push(shown)
                    }
                }
                crate::MemberRow { parameter: f.index, packed: f.packed, instances }
            })
            .collect()
    }
}
impl Rows {
    pub(super) fn contains(&self, name: &str) -> bool {
        self.templates.contains_key(name)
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
        if self
            .rows
            .calls
            .values()
            .any(|d| d.sites.iter().any(|s| self.generated(*s) && !out.members.generated(*s)))
        {
            self.materialize(&mut out.program, &mut out.members);
        }
        let mut renames = HashMap::new();
        for (key, t) in &self.rows.calls {
            let Demand { name, family, sites, .. } = t;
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
                    let p = Ident { name: format!("#key{}_{i}", t.key), span };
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
                    ExprKind::Block(b) | ExprKind::Capture(b) => local(b),
                    ExprKind::TypePath(t, _) => subst(t),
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
            Ty::Fixed(t) => t.name(),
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
    /// Use the same residual slots (including key equality and improvement)
    /// as an inferred function. Only reify syntax at the lowering boundary.
    pub(super) fn export_prerequisites(&mut self, name: &str, sig: &Ty) {
        let Some(exports) = self.inferred_exports.remove(name) else { return };
        let Ty::Handler(h) = sig else { return };
        for (effect, args, span) in exports {
            self.store.reqs.contract_mut(h.deps).instances.push((effect.clone(), args.clone()));
            if !self.reify_prerequisite(name, &effect, &args) {
                self.error(codes::CANONICAL,format!("Cannot infer a closed prerequisite for {effect}. Write its requirement explicitly"),span);
            }
        }
    }
    fn reify_prerequisite(&mut self, name: &str, effect: &str, args: &[Ty]) -> bool {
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
