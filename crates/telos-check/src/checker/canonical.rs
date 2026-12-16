//! Implementation selection (spec §5.6.1–§5.6.3): canonical implementations, the
//! order in which a requirement finds its evidence, coherence, and the routing that
//! makes each request reach the instance chosen for it.
//!
//! Requirement rows hold effect names; the type arguments of a requirement on a
//! generic effect, or on one with canonical implementations, are tracked per *site*
//! (an operation request through the default route, or a call of a function whose
//! signature requires the effect). Each site is decided at the end of its declaration
//! group, when inference has settled its arguments, in the order of §5.6.1:
//!
//! 1. an explicit receiver is not a site;
//! 2. a matching `given` around it in this body, or
//! 3. a matching declared requirement of the enclosing declaration (the incoming
//!    evidence);
//! 4. the unique canonical implementation whose head matches: the site is elaborated
//!    as an installation of it (with its prerequisites, resolved the same way, around
//!    it) and the requirement leaves the row;
//! 5. otherwise the requirement stays in the row (a residual), exported with its
//!    arguments from an inferred function.
//!
//! The runtime finds evidence by effect name, nearest first. Where a nearer
//! installation of the same effect (another instance: `Display<Int?>` around a request
//! for `Display<Int>`) would answer instead of the chosen evidence, the site is
//! wrapped in a rebinding of that evidence: the chosen `given`'s installation, or the
//! evidence captured when the body was entered. A requirement whose instance cannot
//! be followed (through a closure, a function value, a live reference or an
//! installer's dependencies) is rejected rather than routed by name.

use std::collections::{BTreeSet, HashMap, HashSet};

use telos_core::Span;
use telos_syntax::ast::{Decl, ImplKind};

use super::Checker;
use crate::codes;
use crate::report::{CanonicalWrap, EvidenceLayer, EvidenceSource};
use crate::requirements::ReqId;
use crate::types::{Scheme, Ty, VarId};

/// A backstop on the depth of a prerequisite chain. Termination itself follows from
/// the structural rule checked on the declarations ([`Checker::check_decrease`]); a
/// chain this deep is reported rather than followed.
const MAX_DEPTH: usize = 64;

/// Requirements with their type arguments: `[("Display", [Int])]`.
pub(super) type Tracked = Vec<(String, Vec<Ty>)>;

/// The instances callable parameters declare, by parameter index.
pub(super) type ParamNeeds = Vec<(usize, Tracked)>;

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

/// The kind of body a requirement is resolved in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum BodyKind {
    /// A function declaration.
    #[default]
    Fn,
    /// A clause of a canonical implementation: its prerequisites are installed around
    /// it by the selection that chose it.
    Canonical,
    /// A named implementation, an implementation expression or a machine: what it
    /// needs is supplied where it is installed.
    Installer,
    /// A closure: a nested function with its own requirements (§5.6.1).
    Closure,
}

/// An installation around a site in its body.
#[derive(Clone, Debug)]
pub(super) struct WithFrame {
    /// The `given`'s [`telos_syntax::ast::Expr::anchor`].
    pub(super) anchor: Span,
    pub(super) effect: String,
    /// The implemented effect's arguments; `None` for a live reference, whose
    /// arguments are not tracked.
    pub(super) args: Option<Vec<Ty>>,
    /// The requirement row outside it.
    pub(super) outer: Option<ReqId>,
}

/// The environment a site is resolved in.
#[derive(Clone, Debug, Default)]
pub(super) struct SiteEnv {
    /// The installations around the site in its body, innermost last.
    pub(super) withs: Vec<WithFrame>,
    /// The enclosing declaration's written requirements.
    pub(super) declared: Vec<(String, Vec<Ty>)>,
    /// The declaration, when its row is inferred: an unresolved requirement is
    /// exported with its arguments (§5.6.3).
    pub(super) inferred_owner: Option<String>,
    /// Whether the body has a written `requires` clause.
    pub(super) written: bool,
    pub(super) kind: BodyKind,
    /// Where the body starts: incoming evidence is captured there when a nearer
    /// installation would hide it.
    pub(super) entry: Option<Span>,
    /// The closure whose body this is ([`Checker::closures`]).
    pub(super) closure: Option<usize>,
}

/// The generic requirements a function value carries to its calls (spec §5.6.1: a
/// nested function has its own implicit parameters, resolved where it is called).
#[derive(Clone, Debug)]
pub(super) enum Needs {
    /// Known where the value is made: a named function or an operation used as a
    /// value, a partial application, or a parameter whose callable type writes them.
    Fixed(Tracked),
    /// What this closure leaves unresolved, known at the end of the group.
    Closure(usize),
}

/// A function value with generic requirements, as an expression produced it.
#[derive(Clone, Debug)]
pub(super) struct ValueNeeds {
    pub(super) needs: Needs,
    pub(super) span: Span,
    /// The value in a diagnostic: `shown, used as a value,`.
    pub(super) what: String,
}

/// What is decided at the end of the group, in the order it was checked: a closure's
/// requests come before its calls.
pub(super) enum Pending {
    Site(Site),
    /// A call of a closure: its requirements are resolved here like a named callee's.
    Invoke {
        closure: usize,
        row: ReqId,
        span: Span,
        env: SiteEnv,
    },
    /// A closure passed for a parameter that declares these instances.
    Match {
        closure: usize,
        declared: Tracked,
        span: Span,
    },
    /// A closure used where its calls are not followed.
    Escape {
        closure: usize,
    },
}

/// A requirement whose evidence is chosen at the end of the group.
pub(super) struct Site {
    effect: String,
    args: Vec<Ty>,
    /// The row the requirement joins unless a canonical implementation discharges it.
    row: ReqId,
    /// The expression the runtime wraps: its [`telos_syntax::ast::Expr::anchor`].
    span: Span,
    env: SiteEnv,
}

/// Where one request of a routed site finds its evidence.
#[derive(Clone, Copy, Debug)]
enum Target {
    /// A layer added around the site.
    Layer(usize),
    /// The `given` at this index of the site's environment.
    With(usize),
    /// The evidence supplied to the body.
    Incoming,
}

/// A request made from inside the layers around a site: the site's own (`start` 0)
/// or a canonical implementation's prerequisite (`start` past it).
#[derive(Debug)]
struct Request {
    start: usize,
    effect: String,
    target: Target,
    /// The rebinding layer added for it, if a nearer installation would hide its target.
    rebind: Option<usize>,
}

/// The layers decided for a site and the requests they serve.
#[derive(Default)]
struct Plan {
    layers: Vec<EvidenceLayer>,
    /// The effect each layer provides.
    provides: Vec<String>,
    requests: Vec<Request>,
    failed: bool,
}

impl Checker<'_> {
    /// Collect the canonical implementations and reject overlapping heads (§5.6.3).
    pub(super) fn collect_canonicals(&mut self) {
        let program = self.program;
        for decl in &program.decls {
            let Decl::Impl(d) = decl else { continue };
            if d.kind != ImplKind::Canonical {
                continue;
            }
            self.check_canonical_form(d);
            if !self.effects.contains_key(&d.effect.name) {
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
        self.check_decrease();
    }

    /// A canonical implementation has no installation state, prompt or resumption of
    /// its own, and constructing it runs no user code (§5.6.2): reject setup
    /// statements, explicit continuation binders and a completion clause.
    fn check_canonical_form(&mut self, d: &telos_syntax::ast::ImplDecl) {
        let effect = &d.effect.name;
        for stmt in &d.init {
            let message = match &stmt.kind {
                telos_syntax::ast::StmtKind::Let { mutable: true, .. } => format!(
                    "A canonical implementation of {effect} cannot keep mutable state; it has no installation state of its own (spec §5.6.2)"
                ),
                _ => format!(
                    "A canonical implementation of {effect} cannot run setup code; constructing its evidence runs no user initialization code (spec §5.6.2)"
                ),
            };
            self.error(codes::CANONICAL, message, stmt.span);
        }
        for clause in &d.clauses {
            if let Some(k) = &clause.resume {
                let message = format!(
                    "The {} clause of a canonical implementation of {effect} cannot bind its continuation; a canonical implementation has no prompt or resumption of its own and answers like an ordinary function (spec §5.6.2)",
                    clause.op.name
                );
                self.error(codes::CANONICAL, message, k.span);
            }
        }
        if let Some(c) = &d.completion {
            let message = format!(
                "A canonical implementation of {effect} cannot have a completion clause; it has no prompt of its own (spec §5.6.2)"
            );
            self.error(codes::CANONICAL, message, c.span);
        }
    }

    /// Structural decrease along recursive prerequisite paths (§5.6.3). A
    /// prerequisite whose effect can lead back to the implementation's own effect must
    /// be smaller than the head: fewer type constructors and variables in total, and
    /// no variable more often (the Paterson conditions). Every step of a cyclic path
    /// then shrinks a finite measure and resolution terminates; a step leaving the
    /// cycle cannot return to it.
    fn check_decrease(&mut self) {
        let mut graph: HashMap<&str, BTreeSet<&str>> = HashMap::new();
        for c in &self.canonicals {
            graph
                .entry(c.effect.as_str())
                .or_default()
                .extend(c.prereqs.iter().map(String::as_str));
        }
        let reaches = |from: &str, to: &str| {
            let mut seen = HashSet::new();
            let mut work = vec![from];
            while let Some(e) = work.pop() {
                if e == to {
                    return true;
                }
                if seen.insert(e) {
                    work.extend(graph.get(e).into_iter().flatten().copied());
                }
            }
            false
        };
        let mut bad = Vec::new();
        for c in &self.canonicals {
            let mut trial = self.store.clone();
            let parts = parts(trial.instantiate(&c.scheme));
            let Some(head) = parts.first() else { continue };
            let (head_size, head_occ) = measure(&trial, head);
            for (prereq, args) in c.prereqs.iter().zip(parts.iter().skip(1)) {
                if !reaches(prereq, &c.effect) {
                    continue;
                }
                let (size, occ) = measure(&trial, args);
                let smaller = size < head_size
                    && occ.iter().all(|(v, n)| head_occ.get(v).is_some_and(|m| n <= m));
                if !smaller {
                    bad.push((c.effect.clone(), prereq.clone(), c.span));
                }
            }
        }
        for (effect, prereq, span) in bad {
            let message = format!(
                "Resolving {effect} through this canonical implementation does not terminate in general: its prerequisite {prereq} can lead back to {effect} but is not structurally smaller than the head (spec §5.6.3)"
            );
            self.error(codes::CANONICAL, message, span);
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
                if self.tracked_effect(&e.name) && !tracked.iter().any(|(n, _)| *n == e.name) {
                    let args = written
                        .iter()
                        .find(|(n, _)| *n == e.name)
                        .map(|(_, a)| a.clone())
                        .unwrap_or_default();
                    tracked.push((e.name.clone(), args));
                }
            }
        }
        let params = self.decl_param_needs.get(name).cloned().unwrap_or_default();
        // A caller determines an exported requirement's arguments only through the
        // signature (and the instances its callable parameters declare): a variable
        // that occurs in neither is never solved, so no evidence can be chosen for it.
        let mut reachable = HashSet::new();
        self.store.free_vars(sig, &mut reachable);
        for (_, needs) in &params {
            for (_, args) in needs {
                for a in args {
                    self.store.free_vars(a, &mut reachable);
                }
            }
        }
        for (e, args, span) in self.inferred_exports.remove(name).unwrap_or_default() {
            if tracked.iter().any(|(n, _)| *n == e) {
                continue;
            }
            let mut vars = HashSet::new();
            for a in &args {
                self.store.free_vars(a, &mut vars);
            }
            if !vars.is_subset(&reachable) {
                let shown = self.fmt_instance(&e, &args);
                let message = format!(
                    "{name} requires {shown}, whose type arguments nothing determines: they do not occur in its signature, so no caller can choose the evidence; annotate the type (spec §5.6.3)"
                );
                self.error(codes::AMBIGUOUS, message, span);
                continue;
            }
            tracked.push((e, args));
        }
        if tracked.is_empty() && params.is_empty() {
            return;
        }
        let mut parts = vec![sig.clone()];
        let mut names = Vec::new();
        for (e, args) in tracked {
            names.push(e);
            parts.push(Ty::Tuple(args));
        }
        // The instances its callable parameters declare, generalized with it.
        let mut layout = Vec::new();
        for (i, needs) in params {
            let mut effects = Vec::new();
            for (e, args) in needs {
                effects.push(e);
                parts.push(Ty::Tuple(args));
            }
            layout.push((i, effects));
        }
        let scheme = Scheme { level: 0, ty: Ty::Tuple(parts) };
        self.req_arg_schemes.insert(name.to_owned(), (names, scheme));
        self.param_need_layout.insert(name.to_owned(), layout);
    }

    /// Instantiate the signature of global `name` with its tracked requirements and
    /// the instances its callable parameters declare.
    pub(super) fn instantiate_tracked(&mut self, name: &str) -> Option<(Ty, Tracked, ParamNeeds)> {
        let (names, scheme) = self.req_arg_schemes.get(name)?.clone();
        let mut parts = parts(self.store.instantiate(&scheme)).into_iter();
        let sig = parts.next()?;
        let tracked = names.into_iter().zip(parts.by_ref().map(tuple_items)).collect();
        let mut params = Vec::new();
        for (i, effects) in self.param_need_layout.get(name).cloned().unwrap_or_default() {
            let needs = effects.into_iter().zip(parts.by_ref().map(tuple_items)).collect();
            params.push((i, needs));
        }
        Some((sig, tracked, params))
    }

    /// The environment of a declaration body: its written requirements, or `None`
    /// arguments for an inferred row.
    pub(super) fn enter_body(
        &mut self,
        owner: &str,
        requires: Option<&telos_syntax::ast::Requires>,
        written: &[(String, Vec<Ty>)],
        kind: BodyKind,
        entry: Option<Span>,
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
            inferred_owner: (bound.is_none() && kind == BodyKind::Fn).then(|| owner.to_owned()),
            written: bound.is_some(),
            kind,
            entry,
            closure: None,
        };
        std::mem::replace(&mut self.site_env, env)
    }

    /// Whether requirements of `effect` are tracked per site: it has canonical
    /// implementations, or type parameters (instances are told apart by their
    /// arguments, §5.6.1).
    pub(super) fn tracked_effect(&self, effect: &str) -> bool {
        self.canonical_effects.contains(effect) || self.generic_effect(effect)
    }

    /// Whether `effect` has type parameters.
    pub(super) fn generic_effect(&self, effect: &str) -> bool {
        self.effects.get(effect).is_some_and(|s| s.generic.is_some())
    }

    /// Reject a requirement of a generic effect that would reach a function value's
    /// row by name only: which instance it needs would be lost (§5.6.1). `what`
    /// describes the value.
    pub(super) fn untracked_generic<'a>(
        &mut self,
        effects: impl IntoIterator<Item = &'a str>,
        what: &str,
        span: Span,
    ) {
        let generic: BTreeSet<String> =
            effects.into_iter().filter(|e| self.generic_effect(e)).map(str::to_owned).collect();
        if generic.is_empty() {
            return;
        }
        let names = generic.into_iter().collect::<Vec<_>>().join(", ");
        let message = format!(
            "{what} requires the generic effect {names}; this prototype passes its evidence only to direct calls, calls of an immutable local binding and parameters whose type declares the instance, so it cannot route it through this use (spec §5.6.1)"
        );
        self.error(codes::CANONICAL, message, span);
    }

    /// Record a requirement of `effect<args>` at `span`, joining the current row
    /// unless a canonical implementation is selected at the end of the group.
    pub(super) fn require_at(&mut self, effect: &str, args: Vec<Ty>, span: Span) {
        let Some(row) = self.current_req() else { return };
        let env = self.site_env.clone();
        self.sites.push(Pending::Site(Site { effect: effect.to_owned(), args, row, span, env }));
    }

    /// Bind an immutable local, with the generic requirements of its function value.
    pub(super) fn define_value(&mut self, name: &str, ty: Ty, needs: Option<Needs>) {
        let depth = self.scope.depth;
        self.scope.bind(
            name,
            super::Binding { ty, mutable: false, cell: None, depth, needs, instance: None },
        );
    }

    /// A new closure of the group.
    pub(super) fn new_closure(&mut self) -> usize {
        self.closures.push(Vec::new());
        self.closures.len() - 1
    }

    /// A function value with generic requirements used where its calls cannot be
    /// followed: rejected (a closure's, once the group shows what it leaves
    /// unresolved), so that no request reaches another instance by name.
    pub(super) fn escape_value(&mut self, value: ValueNeeds) {
        match value.needs {
            Needs::Fixed(needs) => {
                let effects: Vec<String> = needs.into_iter().map(|(e, _)| e).collect();
                self.untracked_generic(effects.iter().map(String::as_str), &value.what, value.span);
            }
            Needs::Closure(closure) => self.sites.push(Pending::Escape { closure }),
        }
    }

    /// The generic requirements of `needs` (a callee's tracked requirements), as a
    /// value carries them.
    pub(super) fn generic_needs(&self, needs: Tracked) -> Tracked {
        needs.into_iter().filter(|(e, _)| self.generic_effect(e)).collect()
    }

    /// A call of a closure value at `span`, whose row is `req`: what the closure leaves
    /// unresolved is resolved here, at the end of the group; the rest of its row joins
    /// the caller's.
    pub(super) fn invoke_closure(&mut self, closure: usize, req: ReqId, span: Span) {
        let Some(here) = self.current_req() else { return };
        let generic: BTreeSet<String> =
            self.effects.values().filter(|s| s.generic.is_some()).map(|s| s.name.clone()).collect();
        self.store.reqs.edge(req, here, generic);
        let env = self.site_env.clone();
        self.sites.push(Pending::Invoke { closure, row: here, span, env });
    }

    /// A function value passed for a parameter whose callable type declares the
    /// instances `declared`: each instance it needs must be one of them.
    pub(super) fn match_needs(&mut self, value: ValueNeeds, declared: Tracked) {
        match value.needs {
            Needs::Fixed(needs) => {
                for (effect, args) in needs {
                    self.match_need(&effect, &args, &declared, value.span);
                }
            }
            Needs::Closure(closure) => {
                self.sites.push(Pending::Match { closure, declared, span: value.span });
            }
        }
    }

    fn match_need(&mut self, effect: &str, args: &[Ty], declared: &Tracked, span: Span) {
        let found = declared.iter().find(|(e, _)| e == effect).map(|(_, a)| a.clone());
        let shown = self.fmt_instance(effect, args);
        match found {
            Some(written) if self.unify_args(&written, args) => {}
            Some(written) => {
                let declared = self.fmt_instance(effect, &written);
                let message = format!(
                    "This function value needs {shown}, but the parameter it is passed for declares {declared} (spec §5.6.1)"
                );
                self.error(codes::CANONICAL, message, span);
            }
            None => {
                let message = format!(
                    "This function value needs {shown}, which the type of the parameter it is passed for does not declare; this prototype passes the evidence of a generic effect to a function value only for the instances its parameter type writes (spec §5.6.1)"
                );
                self.error(codes::CANONICAL, message, span);
            }
        }
    }

    /// A requirement a closure leaves to its callers.
    fn leave_to_callers(
        &mut self,
        closure: usize,
        effect: &str,
        args: &[Ty],
        span: Span,
        plan: &mut Plan,
    ) {
        let existing = self.closures[closure].iter().find(|(e, ..)| e == effect).cloned();
        match existing {
            Some((_, written, _)) if self.unify_args(&written, args) => {}
            Some(_) => {
                let message = format!(
                    "This closure requests {effect} at more than one type and leaves them to its callers; this prototype tracks one instance of a generic effect per closure (spec §5.6.1)"
                );
                self.unroutable(message, span, plan);
            }
            None => self.closures[closure].push((effect.to_owned(), args.to_vec(), span)),
        }
    }

    /// Decide every site of the group (before its violations are reported).
    pub(super) fn decide_sites(&mut self) {
        // The sites of one call or request are decided together, where the first was
        // recorded; the uses of closures in between, in order.
        enum Step {
            Group(usize),
            Other(Pending),
        }
        let mut groups: Vec<Vec<Site>> = Vec::new();
        let mut index: HashMap<Span, usize> = HashMap::new();
        let mut steps = Vec::new();
        for pending in std::mem::take(&mut self.sites) {
            let Pending::Site(site) = pending else {
                steps.push(Step::Other(pending));
                continue;
            };
            match index.get(&site.span) {
                Some(&i) => groups[i].push(site),
                None => {
                    index.insert(site.span, groups.len());
                    steps.push(Step::Group(groups.len()));
                    groups.push(vec![site]);
                }
            }
        }
        let mut groups: Vec<Option<Vec<Site>>> = groups.into_iter().map(Some).collect();
        for step in steps {
            match step {
                Step::Group(i) => {
                    if let Some(group) = groups[i].take() {
                        self.decide_group(group);
                    }
                }
                Step::Other(Pending::Invoke { closure, row, span, env }) => {
                    let group: Vec<Site> = self.closures[closure]
                        .clone()
                        .into_iter()
                        .map(|(effect, args, _)| Site { effect, args, row, span, env: env.clone() })
                        .collect();
                    if !group.is_empty() {
                        self.decide_group(group);
                    }
                }
                Step::Other(Pending::Match { closure, declared, span }) => {
                    for (effect, args, _) in self.closures[closure].clone() {
                        self.match_need(&effect, &args, &declared, span);
                    }
                }
                Step::Other(Pending::Escape { closure }) => {
                    for (effect, args, at) in self.closures[closure].clone() {
                        let shown = self.fmt_instance(&effect, &args);
                        let message = format!(
                            "This closure requests {shown}, which nothing inside it provides, and the closure is used where this prototype does not follow its calls; its evidence is passed only to calls of an immutable local binding and to parameters whose type declares the instance, so install it inside the closure or bind the closure with let (spec §5.6.1)"
                        );
                        self.error(codes::CANONICAL, message, at);
                    }
                }
                Step::Other(Pending::Site(_)) => {}
            }
        }
    }

    /// Decide the sites of one call or request.
    fn decide_group(&mut self, group: Vec<Site>) {
        {
            let span = group[0].span;
            let env = group[0].env.clone();
            let mut plan = Plan::default();
            for site in &group {
                let args: Vec<Ty> = site.args.iter().map(|a| self.store.prune(a)).collect();
                let mut leftover = Vec::new();
                self.resolve_site(
                    &site.env,
                    span,
                    &site.effect,
                    &args,
                    0,
                    0,
                    &mut plan,
                    &mut leftover,
                );
                for (effect, row) in leftover {
                    self.store.reqs.add(row.unwrap_or(site.row), [effect]);
                }
            }
            if plan.failed {
                return;
            }
            self.route(&env, span, &mut plan);
            if !plan.failed && !plan.layers.is_empty() {
                self.canonical_wraps.push(CanonicalWrap { span, layers: plan.layers });
            }
        }
    }

    /// An unresolved requirement of an inferred declaration, exported with its
    /// arguments so that each caller resolves it.
    fn export(&mut self, owner: &str, effect: &str, args: Vec<Ty>, span: Span) {
        let exports = self.inferred_exports.entry(owner.to_owned()).or_default();
        if let Some((_, existing, _)) = exports.iter().find(|(e, ..)| e == effect) {
            let existing = existing.clone();
            if !self.unify_args(&existing, &args) {
                self.incomplete(
                    format!(
                        "{owner} requires {effect} at more than one type; this prototype tracks one instance per effect"
                    ),
                    span,
                );
            }
            return;
        }
        exports.push((effect.to_owned(), args, span));
    }

    /// Whether two instances' arguments can be the same; if so, make them so.
    fn unify_args(&mut self, a: &[Ty], b: &[Ty]) -> bool {
        if a.len() != b.len() {
            return false;
        }
        if a.iter().zip(b).all(|(x, y)| same(&self.store, x, y)) {
            return true;
        }
        let mut trial = self.store.clone();
        if !a.iter().zip(b).all(|(x, y)| trial.unify(x, y).is_ok()) {
            return false;
        }
        for (x, y) in a.iter().zip(b) {
            let _ = self.store.unify(x, y);
        }
        true
    }

    /// Whether an installation of `provider` answers requests of `effect`.
    fn offers(&self, provider: &str, effect: &str) -> bool {
        provider == effect || self.store.includes(provider, effect)
    }

    /// Choose the evidence of `effect<args>` requested from layer `start` of the
    /// site at `span`, in the order of §5.6.1, adding layers to `plan`.
    #[allow(clippy::too_many_arguments)]
    fn resolve_site(
        &mut self,
        env: &SiteEnv,
        span: Span,
        effect: &str,
        args: &[Ty],
        depth: usize,
        start: usize,
        plan: &mut Plan,
        leftover: &mut Vec<(String, Option<ReqId>)>,
    ) {
        let generic = self.generic_effect(effect);
        // A requirement passed on from the body joins the row outside the installations
        // of the body that offer its effect: they provide other instances, so they do
        // not discharge it.
        let passed_on = env.withs.iter().find(|w| self.offers(&w.effect, effect)).map(|w| w.outer);
        let dynamic = |plan: &mut Plan, leftover: &mut Vec<(String, Option<ReqId>)>, target| {
            plan.requests.push(Request { start, effect: effect.to_owned(), target, rebind: None });
            let row = match target {
                Target::Incoming => passed_on.flatten(),
                _ => None,
            };
            leftover.push((effect.to_owned(), row));
        };
        // 2. The innermost matching installation of this body.
        for (i, w) in env.withs.iter().enumerate().rev() {
            if !self.offers(&w.effect, effect) {
                continue;
            }
            if generic && w.effect != effect {
                let message = format!(
                    "The installation of {} here offers {effect} as a projection; this prototype does not tell which instance of a generic effect a projection provides, so it cannot route this request (spec §5.6.5)",
                    w.effect
                );
                self.unroutable(message, span, plan);
                return;
            }
            let Some(written) = &w.args else {
                if generic {
                    let message = format!(
                        "A live reference to {effect} is rebound around this request; this prototype does not track which instance of a generic effect a reference provides, so it cannot route the request (spec §5.6.1)"
                    );
                    self.unroutable(message, span, plan);
                    return;
                }
                dynamic(plan, leftover, Target::With(i));
                return;
            };
            // The innermost installation whose instance the request can be: arguments
            // inference left open take it (`Source.Get with fixed_source(42)`).
            if self.unify_args(written, args) {
                dynamic(plan, leftover, Target::With(i));
                return;
            }
        }
        // 3. A declared incoming requirement.
        if env.declared.iter().any(|(e, w)| {
            e == effect
                && w.len() == args.len()
                && w.iter().zip(args).all(|(a, b)| same(&self.store, a, b))
        }) {
            if generic && env.kind == BodyKind::Installer {
                let message = format!(
                    "This implementation needs {effect} from where it is installed; this prototype routes the evidence of a generic effect only to functions and canonical implementations (spec §5.6.1)"
                );
                self.unroutable(message, span, plan);
                return;
            }
            // A closure's declared requirement is supplied by each of its calls.
            if generic
                && env.kind == BodyKind::Closure
                && let Some(closure) = env.closure
            {
                self.leave_to_callers(closure, effect, args, span, plan);
            }
            dynamic(plan, leftover, Target::Incoming);
            return;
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
            [] => {}
            [only] => {
                if depth >= MAX_DEPTH {
                    let message = format!(
                        "Resolving {effect} through canonical implementations does not terminate within {MAX_DEPTH} prerequisites (spec §5.6.3)"
                    );
                    self.unroutable(message, span, plan);
                    return;
                }
                let only = *only;
                let parts = parts(self.store.instantiate(&self.canonicals[only].scheme));
                let head = parts.first().cloned().map(tuple_items).unwrap_or_default();
                for (p, t) in head.iter().zip(args) {
                    let _ = self.store.unify(p, t);
                }
                let name = self.canonicals[only].name.clone();
                let prereqs = self.canonicals[only].prereqs.clone();
                plan.layers.push(EvidenceLayer::Canonical(name));
                plan.provides.push(effect.to_owned());
                let layer = plan.layers.len() - 1;
                plan.requests.push(Request {
                    start,
                    effect: effect.to_owned(),
                    target: Target::Layer(layer),
                    rebind: None,
                });
                for (prereq, args) in prereqs.iter().zip(parts.into_iter().skip(1)) {
                    let args: Vec<Ty> =
                        tuple_items(args).iter().map(|a| self.store.prune(a)).collect();
                    self.resolve_site(
                        env,
                        span,
                        prereq,
                        &args,
                        depth + 1,
                        layer + 1,
                        plan,
                        leftover,
                    );
                }
                return;
            }
            _ => {
                let names: BTreeSet<String> =
                    found.iter().map(|i| self.canonicals[*i].name.clone()).collect();
                let message = format!(
                    "{} canonical implementations of {effect} match this requirement; it is ambiguous (spec §5.6.3)",
                    names.len()
                );
                self.error(codes::CANONICAL, message, span);
                leftover.push((effect.to_owned(), None));
                return;
            }
        }
        // 5. Unresolved: it joins the row.
        match env.kind {
            BodyKind::Fn => {
                if let Some(owner) = &env.inferred_owner {
                    self.export(owner, effect, args.to_vec(), span);
                }
                dynamic(plan, leftover, Target::Incoming);
            }
            // A closure's own implicit parameter: resolved at each of its calls
            // (spec §5.6.1), which [`Pending::Invoke`] follows.
            BodyKind::Closure if generic => {
                if let Some(closure) = env.closure {
                    self.leave_to_callers(closure, effect, args, span, plan);
                }
                dynamic(plan, leftover, Target::Incoming);
            }
            BodyKind::Installer if generic => {
                let shown = self.fmt_instance(effect, args);
                let message = format!(
                    "This implementation requests {shown} from where it is installed; this prototype routes the evidence of a generic effect only to functions and canonical implementations (spec §5.6.1)"
                );
                self.unroutable(message, span, plan);
                leftover.push((effect.to_owned(), None));
            }
            BodyKind::Canonical if generic && !env.written => {
                let shown = self.fmt_instance(effect, args);
                let message = format!(
                    "This canonical implementation requests {shown} without declaring it as a prerequisite (spec §5.6.2)"
                );
                self.unroutable(message, span, plan);
                leftover.push((effect.to_owned(), None));
            }
            _ => dynamic(plan, leftover, Target::Incoming),
        }
    }

    fn unroutable(&mut self, message: String, span: Span, plan: &mut Plan) {
        self.error(codes::CANONICAL, message, span);
        plan.failed = true;
    }

    fn fmt_instance(&self, effect: &str, args: &[Ty]) -> String {
        if args.is_empty() {
            return effect.to_owned();
        }
        let args: Vec<String> = args.iter().map(|a| self.fmt(a)).collect();
        format!("{effect}<{}>", args.join(", "))
    }

    /// Make each request reach its evidence: a request whose installation or incoming
    /// evidence would be answered first by something nearer (an installation of the
    /// body, or a layer added for another request) is rebound to it, for its effect
    /// only, just outside the layer that makes it. Then check by walking the layers as
    /// the runtime does; a plan whose layers capture each other's requests is
    /// rejected, never run.
    fn route(&mut self, env: &SiteEnv, span: Span, plan: &mut Plan) {
        for r in 0..plan.requests.len() {
            let (start, target) = (plan.requests[r].start, plan.requests[r].target);
            let effect = plan.requests[r].effect.clone();
            let layered = plan.provides[start..].iter().any(|p| self.offers(p, &effect));
            let (hidden, source) = match target {
                Target::Layer(_) => continue,
                Target::With(i) => (
                    layered || env.withs[i + 1..].iter().any(|w| self.offers(&w.effect, &effect)),
                    Some(EvidenceSource::With(env.withs[i].anchor)),
                ),
                Target::Incoming => (
                    layered || env.withs.iter().any(|w| self.offers(&w.effect, &effect)),
                    env.entry.map(|entry| EvidenceSource::Incoming(entry, effect.clone())),
                ),
            };
            if !hidden {
                continue;
            }
            let Some(source) = source else {
                let message = format!(
                    "A nearer installation of {effect} would answer this request instead of the evidence chosen for it, and this prototype cannot rebind that evidence here (spec §5.6.1)"
                );
                self.unroutable(message, span, plan);
                return;
            };
            plan.layers.insert(start, EvidenceLayer::Rebind { source, effect: effect.clone() });
            plan.provides.insert(start, effect);
            for other in &mut plan.requests {
                if other.start > start {
                    other.start += 1;
                }
                if let Target::Layer(k) = &mut other.target
                    && *k >= start
                {
                    *k += 1;
                }
                if let Some(k) = &mut other.rebind
                    && *k >= start
                {
                    *k += 1;
                }
            }
            plan.requests[r].rebind = Some(start);
        }
        for r in &plan.requests {
            let first =
                (r.start..plan.layers.len()).find(|&k| self.offers(&plan.provides[k], &r.effect));
            let expected = match r.target {
                Target::Layer(k) => Some(k),
                Target::With(_) | Target::Incoming => r.rebind,
            };
            if first != expected {
                let message = format!(
                    "The installations selected for this requirement would answer each other's requests of {} with the wrong instance; this prototype rejects the program rather than misroute it (spec §5.6.1)",
                    r.effect
                );
                self.error(codes::CANONICAL, message, span);
                plan.failed = true;
                return;
            }
        }
    }
}

/// The size of a type (constructors and variables) and how often each variable occurs.
fn measure(store: &crate::types::Store, t: &Ty) -> (usize, HashMap<VarId, usize>) {
    fn go(store: &crate::types::Store, t: &Ty, size: &mut usize, occ: &mut HashMap<VarId, usize>) {
        *size += 1;
        match store.prune(t) {
            Ty::Var(v) => *occ.entry(v).or_default() += 1,
            Ty::Tuple(items) | Ty::Union(_, items) => {
                for i in &items {
                    go(store, i, size, occ);
                }
            }
            Ty::Option(i) | Ty::List(i) | Ty::Result(i, _) => go(store, &i, size, occ),
            Ty::Fn(params, ret, _) => {
                for p in &params {
                    go(store, p, size, occ);
                }
                go(store, &ret, size, occ);
            }
            Ty::Record(fields, rest) => {
                for f in fields.values() {
                    go(store, f, size, occ);
                }
                if let Some(r) = rest {
                    go(store, &r, size, occ);
                }
            }
            _ => {}
        }
    }
    let mut size = 0;
    let mut occ = HashMap::new();
    go(store, t, &mut size, &mut occ);
    (size, occ)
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
