//! Implementation selection (spec §5.6.1–§5.6.3): canonical implementations, the
//! order in which a requirement finds its evidence, and coherence.
//!
//! Requirement rows hold effect names; the type arguments of a requirement on an
//! effect with canonical implementations are tracked per *site* (an operation request
//! through the default route, or a call of a function whose signature requires the
//! effect). Each site is decided at the end of its declaration group, when inference
//! has settled its arguments, in the order of §5.6.1:
//!
//! 1. an explicit receiver is not a site;
//! 2. a matching `with` around it in this body, or
//! 3. a matching declared requirement of the enclosing declaration: the requirement
//!    stays in the body's row and the runtime's dynamic lookup finds that evidence;
//! 4. the unique canonical implementation whose head matches: the site is elaborated
//!    as an installation of it (with its prerequisites, resolved the same way, around
//!    it) and the requirement leaves the row;
//! 5. otherwise the requirement stays in the row (a residual).

use std::collections::{BTreeSet, HashMap, HashSet};

use telos_core::Span;
use telos_syntax::ast::{Decl, ImplKind};

use super::Checker;
use crate::codes;
use crate::report::CanonicalWrap;
use crate::requirements::ReqId;
use crate::types::{Scheme, Ty, VarId};

/// The deepest chain of prerequisites resolution follows before reporting a cycle.
const MAX_DEPTH: usize = 32;

/// Requirements with their type arguments: `[("Display", [Int])]`.
pub(super) type Tracked = Vec<(String, Vec<Ty>)>;

/// A canonical implementation: `impl<Ts> Effect<Args> requires Prereqs { ... }`.
pub(super) struct Canonical {
    /// Its (made-up) declaration name, which the runtime installs.
    name: String,
    effect: String,
    /// `Tuple([Tuple(head args), Tuple(args of prerequisite 1), ...])`, generalized
    /// over the implementation's type parameters.
    scheme: Scheme,
    /// The effects of its prerequisites, in order.
    prereqs: Vec<String>,
    span: Span,
}

/// A requirement whose evidence is chosen at the end of the group.
pub(super) struct Site {
    effect: String,
    args: Vec<Ty>,
    /// The row the requirement joins unless a canonical implementation discharges it.
    row: ReqId,
    /// The expression the runtime wraps: its [`telos_syntax::ast::Expr::anchor`].
    span: Span,
    /// The installations around the site in its body, innermost last (`None`
    /// arguments: a live reference, which matches any).
    withs: Vec<(String, Option<Vec<Ty>>)>,
    /// The enclosing declaration's written requirements.
    declared: Vec<(String, Vec<Ty>)>,
    /// The declaration, when its row is inferred: an unresolved requirement is
    /// exported with its arguments (§5.6.3).
    inferred_owner: Option<String>,
}

/// Where a requirement's evidence comes from.
enum Evidence {
    /// An installation or incoming slot, found at run time by the dynamic route.
    Dynamic,
    /// Canonical implementations to install around the site, innermost first, and the
    /// requirements left over (dynamic or residual), which join the site's row.
    Canonical(Vec<String>, Vec<String>),
    /// Nothing matches here: the requirement joins the row.
    Residual,
}

/// The environment a site was resolved in, for the canonical selections inside.
#[derive(Clone, Default)]
pub(super) struct SiteEnv {
    pub(super) withs: Vec<(String, Option<Vec<Ty>>)>,
    pub(super) declared: Vec<(String, Vec<Ty>)>,
    pub(super) inferred_owner: Option<String>,
}

impl Checker<'_> {
    /// Collect the canonical implementations and reject overlapping heads (§5.6.3).
    pub(super) fn collect_canonicals(&mut self) {
        let program = self.program;
        for decl in &program.decls {
            let Decl::Impl(d) = decl else { continue };
            if d.kind != ImplKind::Canonical || !self.effects.contains_key(&d.effect.name) {
                continue;
            }
            self.store.level = 1;
            self.type_params =
                d.type_params.iter().map(|p| (p.name.clone(), self.store.fresh())).collect();
            let head = self.at_site(d.span, |this| {
                this.effect_args(&d.effect.name, &d.effect_args, d.effect.span)
            });
            let mut parts = vec![Ty::Tuple(head)];
            let mut prereqs = Vec::new();
            if let Some(r) = &d.requires {
                for (i, e) in r.effects.iter().flatten().enumerate() {
                    let args = r.args.get(i).map(Vec::as_slice).unwrap_or_default();
                    let args = self.at_site(d.span, |this| this.effect_args(&e.name, args, e.span));
                    parts.push(Ty::Tuple(args));
                    prereqs.push(e.name.clone());
                }
            }
            self.type_params.clear();
            self.store.level = 0;
            self.canonicals.push(Canonical {
                name: d.name.name.clone(),
                effect: d.effect.name.clone(),
                scheme: Scheme { level: 0, ty: Ty::Tuple(parts) },
                prereqs,
                span: d.span,
            });
            self.canonical_effects.insert(d.effect.name.clone());
        }
        for i in 0..self.canonicals.len() {
            for j in 0..i {
                if self.canonicals[i].effect != self.canonicals[j].effect {
                    continue;
                }
                let mut trial = self.store.clone();
                let a = head(trial.instantiate(&self.canonicals[i].scheme));
                let b = head(trial.instantiate(&self.canonicals[j].scheme));
                let overlap =
                    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| trial.unify(x, y).is_ok());
                if overlap {
                    let message = format!(
                        "This canonical implementation of {} overlaps an earlier one: both can match the same request (spec §5.6.3)",
                        self.canonicals[i].effect
                    );
                    let span = self.canonicals[i].span;
                    self.error(codes::CANONICAL, message, span);
                }
            }
        }
    }

    /// After a group: remember, generalized with the signature of `decl`, the
    /// arguments of its tracked requirements (written, or exported by inference) so
    /// each call resolves them (§5.6.3).
    pub(super) fn export_requirements(&mut self, decl: &telos_syntax::ast::FnDecl, sig: &Ty) {
        let name = decl.name.name.as_str();
        let written = self.decl_effect_args.get(name).cloned().unwrap_or_default();
        let mut tracked: Vec<(String, Vec<Ty>)> = Vec::new();
        if let Some(bound) = telos_syntax::ast::Requires::bound(decl.requires.as_ref()) {
            for e in bound {
                if self.has_canonical(&e.name) && !tracked.iter().any(|(n, _)| *n == e.name) {
                    let args = written
                        .iter()
                        .find(|(n, _)| *n == e.name)
                        .map(|(_, a)| a.clone())
                        .unwrap_or_default();
                    tracked.push((e.name.clone(), args));
                }
            }
        }
        for (e, args) in self.inferred_exports.remove(name).unwrap_or_default() {
            if !tracked.iter().any(|(n, _)| *n == e) {
                tracked.push((e, args));
            }
        }
        if tracked.is_empty() {
            return;
        }
        let mut parts = vec![sig.clone()];
        let mut names = Vec::new();
        for (e, args) in tracked {
            names.push(e);
            parts.push(Ty::Tuple(args));
        }
        let scheme = Scheme { level: 0, ty: Ty::Tuple(parts) };
        self.req_arg_schemes.insert(name.to_owned(), (names, scheme));
    }

    /// Instantiate the signature of global `name` with its tracked requirements.
    pub(super) fn instantiate_tracked(&mut self, name: &str) -> Option<(Ty, Tracked)> {
        let (names, scheme) = self.req_arg_schemes.get(name)?.clone();
        let mut parts = parts(self.store.instantiate(&scheme)).into_iter();
        let sig = parts.next()?;
        let tracked = names.into_iter().zip(parts.map(tuple_items)).collect();
        Some((sig, tracked))
    }

    /// The environment of a declaration body: its written requirements, or `None`
    /// arguments for an inferred row.
    pub(super) fn enter_body(
        &mut self,
        owner: &str,
        requires: Option<&telos_syntax::ast::Requires>,
        written: &[(String, Vec<Ty>)],
    ) -> SiteEnv {
        let mut declared = Vec::new();
        let bound = telos_syntax::ast::Requires::bound(requires);
        if let Some(bound) = bound {
            for e in bound {
                let args = written
                    .iter()
                    .find(|(n, _)| *n == e.name)
                    .map(|(_, a)| a.clone())
                    .unwrap_or_default();
                declared.push((e.name.clone(), args));
            }
        }
        let env = SiteEnv {
            withs: Vec::new(),
            declared,
            inferred_owner: bound.is_none().then(|| owner.to_owned()),
        };
        std::mem::replace(&mut self.site_env, env)
    }

    /// Whether requirements of `effect` are tracked per site.
    pub(super) fn has_canonical(&self, effect: &str) -> bool {
        self.canonical_effects.contains(effect)
    }

    /// The resolution environment here: the installations of this body and the
    /// enclosing declaration's written requirements.
    fn site_env(&self) -> SiteEnv {
        self.site_env.clone()
    }

    /// Record a requirement of `effect<args>` at `span`, joining the current row
    /// unless a canonical implementation is selected at the end of the group.
    pub(super) fn require_at(&mut self, effect: &str, args: Vec<Ty>, span: Span) {
        let Some(row) = self.current_req() else { return };
        let env = self.site_env();
        self.sites.push(Site {
            effect: effect.to_owned(),
            args,
            row,
            span,
            withs: env.withs,
            declared: env.declared,
            inferred_owner: env.inferred_owner,
        });
    }

    /// Decide every site of the group (before its violations are reported).
    pub(super) fn decide_sites(&mut self) {
        let mut wraps: HashMap<Span, Vec<String>> = HashMap::new();
        for site in std::mem::take(&mut self.sites) {
            let args: Vec<Ty> = site.args.iter().map(|a| self.store.prune(a)).collect();
            let mut leftover = Vec::new();
            let mut installs = Vec::new();
            match self.evidence_for(&site, &site.effect, &args, 0) {
                Evidence::Dynamic => leftover.push(site.effect.clone()),
                Evidence::Residual => {
                    leftover.push(site.effect.clone());
                    if let Some(owner) = &site.inferred_owner {
                        self.export(owner, &site.effect, args, site.span);
                    }
                }
                Evidence::Canonical(selected, rest) => {
                    installs = selected;
                    leftover = rest;
                }
            }
            self.store.reqs.add(site.row, leftover);
            if !installs.is_empty() {
                wraps.entry(site.span).or_default().extend(installs);
            }
        }
        for (span, implementations) in wraps {
            self.canonical_wraps.push(CanonicalWrap { span, implementations });
        }
    }

    /// An unresolved requirement of an inferred declaration, exported with its
    /// arguments so that each caller resolves it.
    fn export(&mut self, owner: &str, effect: &str, args: Vec<Ty>, span: Span) {
        let exports = self.inferred_exports.entry(owner.to_owned()).or_default();
        if let Some((_, existing)) = exports.iter().find(|(e, _)| e == effect) {
            let existing = existing.clone();
            let same = existing.len() == args.len()
                && existing.iter().zip(&args).all(|(a, b)| same(&self.store, a, b));
            if !same {
                self.incomplete(
                    format!(
                        "{owner} requires {effect} at more than one type; this prototype tracks one instance per effect"
                    ),
                    span,
                );
            }
            return;
        }
        exports.push((effect.to_owned(), args));
    }

    fn evidence_for(&mut self, site: &Site, effect: &str, args: &[Ty], depth: usize) -> Evidence {
        // 2. The innermost matching installation of this body.
        for (e, written) in site.withs.iter().rev() {
            if e == effect
                && written.as_ref().is_none_or(|w| {
                    w.len() == args.len()
                        && w.iter().zip(args).all(|(a, b)| same(&self.store, a, b))
                })
            {
                return Evidence::Dynamic;
            }
        }
        // 3. A declared incoming requirement.
        if site.declared.iter().any(|(e, w)| {
            e == effect
                && w.len() == args.len()
                && w.iter().zip(args).all(|(a, b)| same(&self.store, a, b))
        }) {
            return Evidence::Dynamic;
        }
        // 4. The unique matching canonical implementation.
        let mut found = Vec::new();
        for (i, c) in self.canonicals.iter().enumerate() {
            if c.effect != effect {
                continue;
            }
            let mut trial = self.store.clone();
            let parts = parts(trial.instantiate(&c.scheme));
            let mut subst = HashMap::new();
            let pattern_vars: HashSet<VarId> = {
                let mut vs = HashSet::new();
                for p in &parts {
                    collect_vars(&trial, p, &mut vs);
                }
                vs
            };
            let head = parts.first().cloned().map(tuple_items).unwrap_or_default();
            if head.len() == args.len()
                && head
                    .iter()
                    .zip(args)
                    .all(|(p, t)| matches(&trial, p, t, &pattern_vars, &mut subst))
            {
                found.push(i);
            }
        }
        match found.as_slice() {
            [] => Evidence::Residual,
            [only] => {
                if depth >= MAX_DEPTH {
                    let message = format!(
                        "Resolving {effect} through canonical implementations does not terminate: its prerequisites cycle (spec §5.6.3)"
                    );
                    self.error(codes::CANONICAL, message, site.span);
                    return Evidence::Residual;
                }
                let only = *only;
                let parts = parts(self.store.instantiate(&self.canonicals[only].scheme));
                let head = parts.first().cloned().map(tuple_items).unwrap_or_default();
                for (p, t) in head.iter().zip(args) {
                    let _ = self.store.unify(p, t);
                }
                let name = self.canonicals[only].name.clone();
                let prereqs = self.canonicals[only].prereqs.clone();
                let mut selected = vec![name];
                let mut rest = Vec::new();
                for (effect, args) in prereqs.iter().zip(parts.into_iter().skip(1)) {
                    let args: Vec<Ty> =
                        tuple_items(args).iter().map(|a| self.store.prune(a)).collect();
                    match self.evidence_for(site, effect, &args, depth + 1) {
                        Evidence::Dynamic | Evidence::Residual => rest.push(effect.clone()),
                        Evidence::Canonical(more, more_rest) => {
                            selected.extend(more);
                            rest.extend(more_rest);
                        }
                    }
                }
                Evidence::Canonical(selected, rest)
            }
            _ => {
                let names: BTreeSet<String> =
                    found.iter().map(|i| self.canonicals[*i].name.clone()).collect();
                let message = format!(
                    "{} canonical implementations of {effect} match this requirement; it is ambiguous (spec §5.6.3)",
                    names.len()
                );
                self.error(codes::CANONICAL, message, site.span);
                Evidence::Residual
            }
        }
    }
}

fn parts(t: Ty) -> Vec<Ty> {
    match t {
        Ty::Tuple(items) => items,
        _ => Vec::new(),
    }
}

fn tuple_items(t: Ty) -> Vec<Ty> {
    parts(t)
}

fn head(t: Ty) -> Vec<Ty> {
    parts(t).into_iter().next().map(tuple_items).unwrap_or_default()
}

fn collect_vars(store: &crate::types::Store, t: &Ty, out: &mut HashSet<VarId>) {
    match store.prune(t) {
        Ty::Var(v) => {
            out.insert(v);
        }
        Ty::Tuple(items) | Ty::Union(_, items) => {
            for i in &items {
                collect_vars(store, i, out);
            }
        }
        Ty::Option(i) | Ty::List(i) | Ty::Result(i, _) => collect_vars(store, &i, out),
        Ty::Fn(params, ret, _) => {
            for p in &params {
                collect_vars(store, p, out);
            }
            collect_vars(store, &ret, out);
        }
        Ty::Record(fields, rest) => {
            for f in fields.values() {
                collect_vars(store, f, out);
            }
            if let Some(r) = rest {
                collect_vars(store, &r, out);
            }
        }
        _ => {}
    }
}

/// Whether `a` and `b` are the same type now (variables by identity).
fn same(store: &crate::types::Store, a: &Ty, b: &Ty) -> bool {
    let a = store.prune(a);
    let b = store.prune(b);
    match (&a, &b) {
        (Ty::Var(x), Ty::Var(y)) => x == y,
        (Ty::Int, Ty::Int)
        | (Ty::Float, Ty::Float)
        | (Ty::Str, Ty::Str)
        | (Ty::Bool, Ty::Bool)
        | (Ty::Unit, Ty::Unit)
        | (Ty::Never, Ty::Never) => true,
        (Ty::Option(x), Ty::Option(y)) | (Ty::List(x), Ty::List(y)) => same(store, x, y),
        (Ty::Tuple(xs), Ty::Tuple(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| same(store, x, y))
        }
        (Ty::Union(n, xs), Ty::Union(m, ys)) => {
            n == m && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| same(store, x, y))
        }
        (Ty::Result(x, r), Ty::Result(y, s)) => {
            same(store, x, y) && store.find_row(*r) == store.find_row(*s)
        }
        (Ty::Record(xs, None), Ty::Record(ys, None)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|((n, x), (m, y))| n == m && same(store, x, y))
        }
        _ => false,
    }
}

/// One-way matching of an implementation head against a requested type: only the
/// head's own variables (`vars`) bind; the request's are fixed (§5.6.3).
fn matches(
    store: &crate::types::Store,
    pattern: &Ty,
    target: &Ty,
    vars: &HashSet<VarId>,
    subst: &mut HashMap<VarId, Ty>,
) -> bool {
    let p = store.prune(pattern);
    let t = store.prune(target);
    if let Ty::Var(v) = p
        && vars.contains(&v)
    {
        return match subst.get(&v) {
            Some(bound) => same(store, bound, &t),
            None => {
                subst.insert(v, t);
                true
            }
        };
    }
    match (&p, &t) {
        (Ty::Option(x), Ty::Option(y)) | (Ty::List(x), Ty::List(y)) => {
            matches(store, x, y, vars, subst)
        }
        (Ty::Tuple(xs), Ty::Tuple(ys)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| matches(store, x, y, vars, subst))
        }
        (Ty::Union(n, xs), Ty::Union(m, ys)) => {
            n == m
                && xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| matches(store, x, y, vars, subst))
        }
        (Ty::Result(x, r), Ty::Result(y, s)) => {
            matches(store, x, y, vars, subst) && store.find_row(*r) == store.find_row(*s)
        }
        _ => same(store, &p, &t),
    }
}
