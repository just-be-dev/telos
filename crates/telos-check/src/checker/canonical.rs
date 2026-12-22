//! Implementation selection (spec §5.6.1–§5.6.3): canonical implementations, the
//! order in which a requirement finds its evidence, coherence, and the routing that
//! makes each request reach the instance chosen for it.
//!
//! Requirement rows carry typed instances; the type arguments of a requirement on a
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
//! An interface's first implicit slot uses the default effect name. Further
//! slots are private to the elaborated program. Calls bind these slots to the
//! evidence selected by key, including a shared binding when keys coincide.
//! The runtime finds evidence by slot name, nearest first. Where a nearer
//! installation of the same effect (another instance: `Display<Int?>` around a request
//! for `Display<Int>`) would answer instead of the chosen evidence, the site is
//! wrapped in a rebinding of that evidence: the chosen `given`'s installation, or the
//! evidence captured when the body was entered. Stored function values carry a
//! typed slot layout through their callable rows. Producers adapt to that layout
//! and indirect calls resolve its keys in the invocation environment.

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

/// Prefix for an abstract requirement's private slot. Its one tracked
/// argument is the interface variable shared with the function signature.
pub(super) const PARAM_SLOT: &str = "#param:";

/// Requirements with their type arguments: `[("Display", [Int])]`.
pub(super) type Tracked = crate::requirements::Instances;

/// Preserve declaration order within each interface. Repeated equal keys
/// have already been merged by row_parts.
pub(super) fn requirements(
    requires: Option<&telos_syntax::ast::Requires>,
    written: &[(String, Vec<Ty>)],
) -> Tracked {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for e in telos_syntax::ast::Requires::bound(requires).into_iter().flatten() {
        if !seen.insert(&e.name) {
            continue;
        }
        if let Some(param) =
            written.iter().find(|(n, _)| n.strip_prefix(PARAM_SLOT) == Some(&e.name))
        {
            out.push(param.clone());
            continue;
        }
        let before = out.len();
        out.extend(written.iter().filter(|(n, _)| n == &e.name).cloned());
        if before == out.len() {
            out.push((e.name.clone(), vec![]));
        }
    }
    out
}

/// The instances callable parameters declare, by parameter index.
pub(super) type ParamNeeds = Vec<(usize, Tracked)>;

/// A canonical implementation: `impl<Ts> Effect<Args> requires Prereqs { ... }`.
pub(super) struct Canonical {
    structural: bool,
    payloads: Vec<usize>,
    /// Its (made-up) declaration name, which the runtime installs.
    name: String,
    effect: String,
    /// `Tuple([Tuple(head args), Tuple(args of prerequisite 1), ...])`, generalized
    /// over the implementation's type parameters.
    scheme: Scheme,
    /// The effects of its prerequisites, in order.
    prereqs: Vec<String>,
    /// Whole callable rows in the key, instantiated afresh with the head.
    row_prereqs: Vec<ReqId>,
    /// The number of arguments of its head.
    arity: usize,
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
    /// Layout of a stored value, once its producers have been checked.
    Stored(ReqId),
}

/// A function value with generic requirements, as an expression produced it.
#[derive(Clone, Debug)]
pub(super) struct ValueNeeds {
    pub(super) needs: Needs,
    pub(super) span: Span,
}

/// What is decided at the end of the group, in the order it was checked: a closure's
/// requests come before its calls.
pub(super) enum Pending {
    Callbacks {
        values: Vec<(ValueNeeds, usize, ReqId)>,
        callee: ReqId,
        direct: Tracked,
        row: ReqId,
        span: Span,
        env: SiteEnv,
    },
    Site(Site),
    /// A call of a closure: its requirements are resolved here like a named callee's.
    Invoke {
        needs: Needs,
        row: ReqId,
        span: Span,
        env: SiteEnv,
    },
    /// Adapt the producer to a declared layout, or infer the storage layout.
    Store {
        needs: Needs,
        slot: ReqId,
        arity: usize,
        span: Span,
    },
}

/// A requirement whose evidence is chosen at the end of the group.
pub(super) struct Site {
    destination: Option<String>,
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
    Incoming(usize),
}

/// A request made from inside the layers around a site: the site's own (`start` 0)
/// or a canonical implementation's prerequisite (`start` past it).
#[derive(Debug)]
struct Request {
    start: usize,
    effect: String,
    /// A polymorphic callee receives the selected evidence under its formal slot.
    destination: Option<String>,
    target: Target,
    /// The rebinding layer added for it, if a nearer installation would hide its target.
    rebind: Option<usize>,
}

/// The layers decided for a site and the requests they serve.
#[derive(Default)]
struct Plan {
    /// Rows still open at this site, including captured-cell tokens.
    forwarded: Vec<ReqId>,
    layers: Vec<EvidenceLayer>,
    /// The effect each layer provides.
    provides: Vec<String>,
    requests: Vec<Request>,
    // Equal keys at one call share a canonical installation, even if the
    // generic callee has separate slots for them.
    selected: Vec<(usize, String, Vec<Ty>, usize)>,
    // Active canonical layers and the number of constructor payloads
    // crossed on the way to each. Siblings are never recursive targets.
    active: Vec<(usize, usize)>,
    guards: usize,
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
            self.row_params.clear();
            let head = self.at_site(d.span, |this| {
                this.effect_args(&d.effect.name, &d.effect_args, d.effect.span)
            });
            // A prerequisite can forward a row only if the key determines
            // it. A determined output or a mixed row cannot supply that row.
            let mut key_rows = Vec::new();
            for key in head.iter().take(self.keys_of(&d.effect.name, head.len())) {
                self.store.req_rows(key, &mut key_rows);
            }
            let mut row_prereqs = Vec::new();
            if let Some(r) = &d.requires {
                for id in r.spreads.iter().chain(r.effects.iter().flatten()) {
                    if let Some((_, row)) = self.row_params.iter().find(|(n, _)| *n == id.name)
                        && key_rows.contains(row)
                    {
                        if !row_prereqs.contains(row) {
                            row_prereqs.push(*row);
                            self.store.reqs.release(*row);
                        }
                    } else if r.spreads.contains(id)
                        || self.row_params.iter().any(|(n, _)| *n == id.name)
                    {
                        self.error(codes::CANONICAL, "A forwarded requirement row must be the whole row of a callable in the implementation key", id.span);
                    }
                }
            }
            let mut parts = vec![Ty::Tuple(head.clone())];
            let mut prereqs = Vec::new();
            let mut payloads = Vec::new();
            if let Some(r) = &d.requires {
                for (i, e) in r.effects.iter().flatten().enumerate() {
                    if self.row_params.iter().any(|(n, _)| *n == e.name) {
                        continue;
                    }
                    let args = r.args.get(i).map(Vec::as_slice).unwrap_or_default();
                    let args = self.at_site(d.span, |this| {
                        this.effect_args_omitting(&e.name, args, e.span, super::Omit::Fresh)
                    });
                    // Keep the canonical scheme in the same slot order as its body.
                    let k = self.keys_of(&e.name, args.len());
                    if let Some(Ty::Tuple(earlier)) =
                        prereqs.iter().zip(&parts[1..]).find_map(|(n, part)| {
                            let Ty::Tuple(a) = part else { return None };
                            (n == &e.name
                                && a.len() == args.len()
                                && a[..k].iter().zip(&args).all(|(x, y)| same(&self.store, x, y)))
                            .then_some(part)
                        })
                    {
                        self.improve(&e.name, &args, earlier, "An earlier prerequisite", e.span);
                        continue;
                    }
                    if d.row.as_ref().is_some_and(|r| r.payload_requirements.contains(&i)) {
                        payloads.push(prereqs.len());
                    }
                    parts.push(Ty::Tuple(args));
                    prereqs.push(e.name.clone());
                }
            }
            self.check_coverage(d, &head, &prereqs, &parts[1..]);
            self.row_params.clear();
            self.type_params.clear();
            self.store.level = 0;
            self.canonicals.push(Canonical {
                structural: d.row.is_some(),
                payloads,
                name: d.name.name.clone(),
                effect: d.effect.name.clone(),
                scheme: Scheme { level: 0, ty: Ty::Tuple(parts) },
                prereqs,
                row_prereqs,
                arity: head.len(),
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
                // §5.6.6: heads overlap when their keys can match the same request,
                // whatever their determined arguments.
                let effect = self.canonicals[i].effect.clone();
                let k = self.keys_of(&effect, a.len());
                let overlap = a.len() == b.len()
                    && a[..k].iter().zip(&b[..k]).all(|(x, y)| {
                        let mut x = x.clone();
                        let mut y = y.clone();
                        select_label(
                            &trial,
                            std::slice::from_mut(&mut x),
                            std::slice::from_ref(&y),
                        );
                        select_label(
                            &trial,
                            std::slice::from_mut(&mut y),
                            std::slice::from_ref(&x),
                        );
                        trial.unify(&x, &y).is_ok()
                    });
                if overlap {
                    let message = if k < a.len() {
                        let names = self.effects.get(&effect).map(|s| s.param_names.clone());
                        let names = names.unwrap_or_default();
                        format!(
                            "This canonical implementation of {effect} overlaps an earlier one: both select on {}, and {effect} determines {} from {}, so a key has at most one canonical implementation whatever its determined arguments. For a second one, implement {effect} for a wrapper type or as a named implementation (spec §5.6.3, §5.6.6)",
                            trial.format_many(&a[..k]).join(", "),
                            names[k..].join(", "),
                            names[..k].join(", "),
                        )
                    } else {
                        format!(
                            "This canonical implementation of {effect} overlaps an earlier one: both can match the same request (spec §5.6.3)"
                        )
                    };
                    let span = self.canonicals[i].span;
                    self.error(codes::CANONICAL, message, span);
                }
            }
        }
        self.check_decrease();
    }

    /// Coverage (§5.6.6): in the head of a canonical implementation of an effect with
    /// determined parameters, each type variable of a determined argument occurs in a
    /// key argument, or is a determined argument of a prerequisite whose key
    /// arguments are covered. Otherwise a key would not fix its determined types.
    fn check_coverage(
        &mut self,
        d: &telos_syntax::ast::ImplDecl,
        head: &[Ty],
        prereqs: &[String],
        prereq_args: &[Ty],
    ) {
        let effect = d.effect.name.as_str();
        let k = self.keys_of(effect, head.len());
        if k >= head.len() {
            return;
        }
        let mut covered = HashSet::new();
        for a in &head[..k] {
            collect_vars(&self.store, a, &mut covered);
        }
        loop {
            let mut grew = false;
            for (prereq, args) in prereqs.iter().zip(prereq_args) {
                let args = tuple_items(args.clone());
                let pk = self.keys_of(prereq, args.len());
                let mut keys = HashSet::new();
                for a in &args[..pk] {
                    collect_vars(&self.store, a, &mut keys);
                }
                if !keys.is_subset(&covered) {
                    continue;
                }
                let mut out = HashSet::new();
                for a in &args[pk..] {
                    collect_vars(&self.store, a, &mut out);
                }
                for v in out {
                    grew |= covered.insert(v);
                }
            }
            if !grew {
                break;
            }
        }
        let mut determined = HashSet::new();
        for a in &head[k..] {
            collect_vars(&self.store, a, &mut determined);
        }
        let mut loose: Vec<String> = self
            .type_params
            .iter()
            .filter(|(_, t)| match self.store.prune(t) {
                Ty::Var(v) => determined.contains(&v) && !covered.contains(&v),
                _ => false,
            })
            .map(|(n, _)| n.clone())
            .collect();
        loose.dedup();
        if loose.is_empty() {
            return;
        }
        let names = self.effects.get(effect).map(|s| s.param_names.clone()).unwrap_or_default();
        let keys: Vec<String> = head[..k].iter().map(|t| self.fmt(t)).collect();
        let message = format!(
            "This canonical implementation of {effect} does not determine {}: {effect} determines {} from {}, so each type variable of a determined argument must occur in the key {} or be determined by a prerequisite whose key does (spec §5.6.6)",
            loose.join(", "),
            names[k..].join(", "),
            names[..k].join(", "),
            keys.join(", "),
        );
        self.error(codes::CANONICAL, message, d.span);
    }

    /// The number of key arguments of `effect` among `len` (§5.6.6): all of them for
    /// an effect without determined parameters.
    pub(super) fn keys_of(&self, effect: &str, len: usize) -> usize {
        self.key_count(effect).unwrap_or(len).min(len)
    }

    /// A canonical implementation has no installation state, prompt or resumption of
    /// its own, and constructing it runs no user code (§5.6.2): reject setup
    /// statements, explicit continuation binders and a completion clause.
    fn check_canonical_form(&mut self, d: &telos_syntax::ast::ImplDecl) {
        let effect = &d.effect.name;
        let keys = self.keys_of(effect, d.effect_args.len());
        for t in &d.effect_args[keys..] {
            if let telos_syntax::ast::TypeKind::Record { fields, .. } = &t.kind
                && fields.iter().any(|f| f.name.label().is_some())
            {
                self.error(
                    codes::CANONICAL,
                    "A field label must be selected by an implementation key",
                    t.span,
                );
            }
        }
        for stmt in &d.init {
            // Incoming receivers and a statically selected spelling are bindings,
            // not user setup code.
            use telos_syntax::ast::{ExprKind, StmtKind};
            if let StmtKind::Let { init, .. } = &stmt.kind
                && (matches!(init.kind, ExprKind::Incoming { .. })
                    || d.type_params.iter().any(|p| p.span == stmt.span))
            {
                continue;
            }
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

    /// Structural decrease along recursive prerequisite paths (§5.6.3). Each
    /// prerequisite is compared with the head on their keys, by the number of type
    /// constructors and variables and the occurrences of each variable (the Paterson
    /// measure): *smaller* (fewer in total, no variable more often), *no larger* (no
    /// more in total, no variable more often), or neither. A prerequisite whose
    /// effect can lead back to the implementation's own effect must be no larger, and
    /// every such cycle must take at least one smaller step: a cycle of
    /// no-larger steps alone is rejected. Along any resolution path the measure then
    /// never grows and shrinks infinitely often, so resolution terminates; a step
    /// leaving every cycle cannot return to it. (An adapter effect that forwards to
    /// `Iterate` at the same source, `impl Second<S, T, St> requires Iterate<S, T,
    /// St>`, is a no-larger step; the cycle through it closes with a smaller one.)
    fn check_decrease(&mut self) {
        #[derive(PartialEq)]
        enum Step {
            Smaller,
            NoLarger,
            Larger,
        }
        let mut graph: HashMap<String, BTreeSet<String>> = HashMap::new();
        for c in &self.canonicals {
            graph.entry(c.effect.clone()).or_default().extend(c.prereqs.iter().cloned());
        }
        let reaches = |graph: &HashMap<String, BTreeSet<String>>, from: &str, to: &str| {
            let mut seen = HashSet::new();
            let mut work = vec![from.to_owned()];
            while let Some(e) = work.pop() {
                if e == to {
                    return true;
                }
                if seen.insert(e.clone()) {
                    work.extend(graph.get(&e).into_iter().flatten().cloned());
                }
            }
            false
        };
        let mut steps = Vec::new();
        for c in &self.canonicals {
            let mut trial = self.store.clone();
            let parts = parts(trial.instantiate(&c.scheme));
            let Some(head) = parts.first() else { continue };
            // §5.6.6: decrease is measured on keys; determined arguments are outputs.
            let head = self.key_part(&c.effect, head);
            let structural = c.structural;
            let (head_size, head_occ) = measure(&trial, &head, structural);
            for (index, (prereq, args)) in c.prereqs.iter().zip(parts.iter().skip(1)).enumerate() {
                // Constructor payloads are subvalues even when their type
                // expands back to the enclosing union. Resolution checks
                // regularity and closes these edges at the use site.
                if c.payloads.contains(&index) {
                    continue;
                }
                if !reaches(&graph, prereq, &c.effect) {
                    continue;
                }
                let args = self.key_part(prereq, args);
                let (size, occ) = measure(&trial, &args, structural);
                // Family suffixes retain the same type arguments. Their
                // ordering is given by the number of consumed members.
                if structural
                    && let (Ty::Tuple(h), Ty::Tuple(a)) = (&head, &args)
                    && match (h.as_slice(), a.as_slice()) {
                        ([Ty::Interface(from, _)], [Ty::Interface(to, _)]) => {
                            to == "#empty_effect" || crate::lift::proper_suffix(to, from)
                        }
                        ([Ty::Union(from, _)], [Ty::Union(to, _)]) => {
                            crate::lift::proper_suffix(to, from)
                        }
                        _ => false,
                    }
                {
                    continue;
                }
                let bounded = occ.iter().all(|(v, n)| head_occ.get(v).is_some_and(|m| n <= m));
                let step = match (bounded, size.cmp(&head_size)) {
                    (true, std::cmp::Ordering::Less) => Step::Smaller,
                    (true, std::cmp::Ordering::Equal) => Step::NoLarger,
                    _ => Step::Larger,
                };
                steps.push((c.effect.clone(), prereq.clone(), step, c.span));
            }
        }
        // The cycles of no-larger steps alone.
        let mut flat: HashMap<String, BTreeSet<String>> = HashMap::new();
        for (effect, prereq, step, _) in &steps {
            if *step == Step::NoLarger {
                flat.entry(effect.clone()).or_default().insert(prereq.clone());
            }
        }
        let mut bad = Vec::new();
        for (effect, prereq, step, span) in steps {
            let wrong = match step {
                Step::Smaller => false,
                Step::NoLarger => reaches(&flat, &prereq, &effect),
                Step::Larger => true,
            };
            if wrong {
                bad.push((effect, prereq, span));
            }
        }
        for (effect, prereq, span) in bad {
            let message = format!(
                "Resolving {effect} through this canonical implementation does not terminate in general: its prerequisite {prereq} can lead back to {effect} but is not structurally smaller than the head (spec §5.6.3)"
            );
            self.error(codes::CANONICAL, message, span);
        }
    }

    /// The key arguments of `Tuple(args)` of `effect`, as a tuple.
    fn key_part(&self, effect: &str, args: &Ty) -> Ty {
        let items = tuple_items(args.clone());
        let k = self.keys_of(effect, items.len());
        Ty::Tuple(items[..k].to_vec())
    }

    /// After a group: remember, generalized with the signature of `decl`, the
    /// arguments of its tracked requirements (written, or exported by inference) so
    /// each call resolves them (§5.6.3).
    pub(super) fn export_requirements(&mut self, decl: &telos_syntax::ast::FnDecl, sig: &Ty) {
        let name = decl.name.name.as_str();
        let written = self.decl_effect_args.get(name).cloned().unwrap_or_default();
        let mut tracked = requirements(decl.requires.as_ref(), &written);
        tracked.retain(|(e, _)| self.tracked_effect(e));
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
        let shared = self.group_alias.get(name).map_or(name, String::as_str);
        let exports = self.inferred_exports.get(shared).cloned().unwrap_or_default();
        for (e, args, span) in exports {
            // Only the keys need a caller: the evidence chosen by key fixes the
            // determined arguments (§5.6.6).
            let k = self.keys_of(&e, args.len());
            let mut vars = HashSet::new();
            for a in &args[..k] {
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
        if let Ty::Fn(_, _, q) = sig {
            let c = self.store.reqs.contract_mut(*q);
            c.instances = tracked;
            c.parameters = params;
        }
    }

    pub(super) fn instantiate_tracked(&mut self, name: &str) -> Option<(Ty, Tracked, ParamNeeds)> {
        let scheme = self.globals.get(name)?;
        let Ty::Fn(_, _, q) = &scheme.ty else { return None };
        if self.store.reqs.contract(*q).is_none() {
            let tracked = self.group_tracked.get(name)?.clone();
            let sig = self.store.instantiate(scheme);
            return Some((
                sig,
                tracked,
                self.decl_param_needs.get(name).cloned().unwrap_or_default(),
            ));
        }
        let sig = self.store.instantiate(scheme);
        let Ty::Fn(_, _, q) = &sig else { return None };
        let c = self.store.reqs.contract(*q)?;
        Some((sig, c.instances.clone(), c.parameters.clone()))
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
        let bound = telos_syntax::ast::Requires::bound(requires);
        let declared = requirements(requires, written);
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
        effect.starts_with(PARAM_SLOT)
            || self.effects.get(effect).is_some_and(|s| s.generic.is_some())
    }

    /// Record a requirement of `effect<args>` at `span`, joining the current row
    /// unless a canonical implementation is selected at the end of the group.
    pub(super) fn require_at(&mut self, effect: &str, args: Vec<Ty>, span: Span) {
        let Some(row) = self.current_req() else { return };
        // A `for` loop's `Start` and `Next` requests share their anchor: they are one
        // requirement, resolved once (iteration design D.4).
        let earlier = self.sites.iter().find_map(|p| match p {
            Pending::Site(s) if s.span == span && s.effect == effect && s.row == row => {
                Some(s.args.clone())
            }
            _ => None,
        });
        if let Some(earlier) = earlier
            && self.traversal_sources.contains_key(&span)
        {
            let _ = self.unify_args(&earlier, &args);
            return;
        }
        let env = self.site_env.clone();
        self.improve_now(&env, effect, &args, 0);
        self.sites.push(Pending::Site(Site {
            destination: None,
            effect: effect.to_owned(),
            args,
            row,
            span,
            env,
        }));
    }

    /// Improve a request's determined arguments where it is recorded, when its
    /// evidence is already certain (§5.6.6, iteration design D.4 step 3): its keys
    /// contain no inference variable and no `given` of the body offers the effect, so
    /// the declared requirement or the canonical implementation that matches them now
    /// is the one chosen at the end of the group. The types then flow into the rest
    /// of the body, and a mismatch is reported at its use. Only determined arguments
    /// are touched; a key is never made more specific. Anything less certain, or a
    /// conflict, is left to the decision at the end of the group, which reports it.
    fn improve_now(&mut self, env: &SiteEnv, effect: &str, args: &[Ty], depth: usize) {
        let k = self.keys_of(effect, args.len());
        if k >= args.len() || depth > MAX_DEPTH {
            return;
        }
        if args[..k].iter().any(|a| self.has_flexible(a))
            || env.withs.iter().any(|w| self.offers(&w.effect, effect))
        {
            return;
        }
        let declared = env
            .declared
            .iter()
            .filter(|(e, _)| e == effect)
            .enumerate()
            .find(|(_, (_, w))| {
                w.len() == args.len()
                    && w[..k].iter().zip(args).all(|(a, b)| same(&self.store, a, b))
            })
            .map(|(index, (_, w))| (index, w.clone()));
        if let Some((_, written)) = declared {
            let _ = self.try_unify_all(&written[k..], &args[k..]);
            return;
        }
        let found: Vec<usize> = (0..self.canonicals.len())
            .filter(|&i| self.canonical_matches(i, effect, &args[..k]))
            .collect();
        let [only] = found.as_slice() else { return };
        let parts = parts(self.store.instantiate(&self.canonicals[*only].scheme));
        let mut head = parts.first().cloned().map(tuple_items).unwrap_or_default();
        select_label(&self.store, &mut head, &args[..k]);
        if head.len() != args.len()
            || !self.try_unify_all(&head[..k], &args[..k])
            || !self.try_unify_all(&head[k..], &args[k..])
        {
            return;
        }
        let prereqs = self.canonicals[*only].prereqs.clone();
        for (prereq, args) in prereqs.iter().zip(parts.into_iter().skip(1)) {
            self.improve_now(env, prereq, &tuple_items(args), depth + 1);
        }
    }

    /// Unify the pairs if all of them can be; otherwise change nothing.
    fn try_unify_all(&mut self, a: &[Ty], b: &[Ty]) -> bool {
        let mut trial = self.store.clone();
        if a.len() != b.len() || !a.iter().zip(b).all(|(x, y)| trial.unify(x, y).is_ok()) {
            return false;
        }
        for (x, y) in a.iter().zip(b) {
            let _ = self.store.unify(x, y);
        }
        true
    }

    /// Whether `t` mentions an inference variable (a written type parameter is rigid
    /// and does not count).
    fn has_flexible(&self, t: &Ty) -> bool {
        let mut vars = HashSet::new();
        collect_vars(&self.store, t, &mut vars);
        vars.into_iter().any(|v| self.store.rigid_of(&Ty::Var(v)).is_none())
    }

    /// Whether canonical implementation `i` of `effect` matches the key arguments
    /// `keys` one way: only its own type variables bind (§5.6.3).
    fn canonical_matches(&self, i: usize, effect: &str, keys: &[Ty]) -> bool {
        let c = &self.canonicals[i];
        if c.effect != effect {
            return false;
        }
        let mut trial = self.store.clone();
        let (instance, rows) = trial.instantiate_rows(&c.scheme);
        let open: Vec<_> = c.row_prereqs.iter().filter_map(|q| rows.get(q).copied()).collect();
        let parts = parts(instance);
        let mut pattern_vars = HashSet::new();
        for p in &parts {
            collect_vars(&trial, p, &mut pattern_vars);
        }
        let head = parts.first().cloned().map(tuple_items).unwrap_or_default();
        let mut subst = HashMap::new();
        head.len() >= keys.len()
            && head
                .iter()
                .zip(keys)
                .all(|(p, t)| matches(&trial, p, t, &pattern_vars, &open, &mut subst))
    }

    /// Improvement (§5.6.6): unify the determined arguments of a request of
    /// `effect<request>` with those of the evidence selected for it by key. A
    /// mismatch is a type error at the request (`span`); no other evidence is tried.
    /// `evidence` says what supplied them, for the message.
    fn improve(
        &mut self,
        effect: &str,
        request: &[Ty],
        supplied: &[Ty],
        evidence: &str,
        span: Span,
    ) -> bool {
        let k = self.keys_of(effect, request.len());
        if request.len() != supplied.len() {
            return true;
        }
        let names = self.determined_names(effect);
        for (i, (r, e)) in request.iter().zip(supplied).enumerate().skip(k) {
            let mut trial = self.store.clone();
            if trial.unify(r, e).is_ok() {
                let _ = self.store.unify(r, e);
                continue;
            }
            let name = names.get(i - k).cloned().unwrap_or_default();
            let shown = self.store.format_many(&[e.clone(), r.clone()]);
            let key = self.fmt_instance(effect, &request[..k]);
            let message = format!(
                "{evidence} for {key} determines {name} = {}, but this request needs {name} = {}: {effect} determines {} from its key, so no other implementation is tried (spec §5.6.6)",
                shown[0],
                shown[1],
                names.join(", "),
            );
            self.error(codes::TYPE_MISMATCH, message, span);
            return false;
        }
        true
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

    /// Store a callable behind a fresh row. Its consumer may specify a different
    /// slot order from the producer, so adapt only this occurrence.
    pub(super) fn store_value(&mut self, ty: Ty, value: ValueNeeds) -> Ty {
        let Ty::Fn(params, ret, req) = self.store.prune(&ty) else { return ty };
        let slot = self.store.req();
        self.store.reqs.flow(req, slot);
        self.store.reqs.set_layout(slot, Vec::new());
        self.sites.push(Pending::Store {
            needs: value.needs,
            slot,
            arity: params.len(),
            span: value.span,
        });
        Ty::Fn(params, ret, slot)
    }

    fn value_instances(&self, needs: Needs) -> Tracked {
        match needs {
            Needs::Fixed(n) => n,
            Needs::Closure(c) => {
                self.closures[c].iter().map(|(e, a, _)| (e.clone(), a.clone())).collect()
            }
            Needs::Stored(q) => self.store.reqs.layout(q).cloned().unwrap_or_default(),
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
    pub(super) fn invoke_closure(&mut self, needs: Needs, req: ReqId, span: Span) {
        let Some(here) = self.current_req() else { return };
        let generic: BTreeSet<String> =
            self.effects.values().filter(|s| s.generic.is_some()).map(|s| s.name.clone()).collect();
        self.store.reqs.edge(req, here, generic);
        let env = self.site_env.clone();
        self.sites.push(Pending::Invoke { needs, row: here, span, env });
    }

    /// Match after ordinary argument inference. The parameter and its argument
    /// may enumerate the same keys in different orders, or use only a subset.
    fn match_needs(&mut self, needs: Needs, declared: Tracked, span: Span, arity: usize) {
        let needs = self.value_instances(needs);
        let mut mapping = Vec::new();
        let mut next = HashMap::new();
        for (effect, args) in needs {
            let k = self.keys_of(&effect, args.len());
            let candidates: Vec<_> =
                declared.iter().filter(|(e, _)| e == &effect).map(|(_, a)| a).collect();
            let found = candidates
                .iter()
                .position(|a| {
                    a.len() == args.len()
                        && a[..k].iter().zip(&args).all(|(x, y)| same(&self.store, x, y))
                })
                .or_else(|| {
                    (candidates.len() == 1
                        && candidates[0].len() == args.len()
                        && self.unify_args(&candidates[0][..k], &args[..k]))
                    .then_some(0)
                });
            if let Some(i) = found {
                self.improve(
                    &effect,
                    &args,
                    candidates[i],
                    "The callable type's declared instance",
                    span,
                );
                let j = next.entry(effect.clone()).or_insert(0);
                mapping.push((slot_name(&effect, i), slot_name(&effect, *j)));
                *j += 1;
            } else {
                let shown = self.fmt_instance(&effect, &args);
                let message = if candidates.is_empty() {
                    format!(
                        "This function value needs {shown}, which its destination does not declare (spec §5.6.1)"
                    )
                } else {
                    let options = candidates
                        .iter()
                        .map(|a| self.fmt_instance(&effect, a))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    format!(
                        "This function value needs {shown}, but its destination declares {options} (spec §5.6.1)"
                    )
                };
                self.error(codes::CANONICAL, message, span);
            }
        }
        if mapping.iter().any(|(a, b)| a != b) {
            self.canonical_wraps.push(CanonicalWrap {
                span,
                layers: vec![EvidenceLayer::Adapter { arity, mapping }],
            });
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
                Step::Other(Pending::Invoke { needs, row, span, env }) => {
                    let group: Vec<Site> = self
                        .value_instances(needs)
                        .into_iter()
                        .map(|(effect, args)| Site {
                            destination: None,
                            effect,
                            args,
                            row,
                            span,
                            env: env.clone(),
                        })
                        .collect();
                    if !group.is_empty() {
                        self.decide_group(group);
                    }
                }
                Step::Other(Pending::Callbacks { values, direct, row, span, env, callee }) => {
                    // The callback body has now been checked. Resolve its slots
                    // and the callee's own slots in one plan at the invocation.
                    let mut group: Vec<_> = direct
                        .into_iter()
                        .map(|(effect, args)| Site {
                            destination: None,
                            effect,
                            args,
                            row,
                            span,
                            env: env.clone(),
                        })
                        .collect();
                    for (i, (value, arity, input)) in values.into_iter().enumerate() {
                        let needs = self.value_instances(value.needs);
                        let mut mapping = vec![];
                        let mut slots = HashMap::new();
                        for (j, (effect, args)) in needs.into_iter().enumerate() {
                            if self.store.reqs.intercepted(input, callee, &effect) {
                                self.error(codes::CANONICAL,format!("The callback crosses a handler or fork for {effect}. Declare its instance on the callback parameter"),value.span);
                                continue;
                            }
                            let slot = slots.entry(effect.clone()).or_insert(0);
                            let dest = format!("#callback{}_{i}_{j}", span.start);
                            mapping.push((dest.clone(), slot_name(&effect, *slot)));
                            *slot += 1;
                            group.push(Site {
                                destination: Some(dest),
                                effect,
                                args,
                                row,
                                span,
                                env: env.clone(),
                            });
                        }
                        if !mapping.is_empty() {
                            self.canonical_wraps.push(CanonicalWrap {
                                span: value.span,
                                layers: vec![EvidenceLayer::Adapter { arity, mapping }],
                            });
                        }
                    }
                    if !group.is_empty() {
                        self.decide_group(group)
                    }
                }
                Step::Other(Pending::Store { needs, slot, arity, span }) => {
                    let declared = self.store.reqs.layout(slot).cloned().unwrap_or_default();
                    if declared.is_empty() {
                        let layout = self.value_instances(needs);
                        self.store.reqs.set_layout(slot, layout);
                    } else {
                        self.match_needs(needs, declared, span, arity);
                    }
                }
                Step::Other(Pending::Site(_)) => {}
            }
        }
    }

    /// Decide the sites of one call or request.
    fn decide_group(&mut self, mut group: Vec<Site>) {
        // Model<F> may determine F even when the source lists F first.
        group.sort_by_key(|site| site.effect.starts_with(PARAM_SLOT));
        {
            let span = group[0].span;
            let env = group[0].env.clone();
            let mut plan = Plan::default();
            for site in &group {
                let args: Vec<Ty> = site.args.iter().map(|a| self.store.prune(a)).collect();
                let mut leftover = Vec::new();
                if plan.failed {
                    return;
                }
                // Instantiation copies the interface variable with the signature.
                // Resolve after argument inference, then install it in the callee's
                // private slot, even when two parameters choose the same family.
                let mut destination = site.destination.clone();
                let (effect, actual) = if site.effect.starts_with(PARAM_SLOT)
                    || site.effect == telos_syntax::prelude::PERFORM_SLOT
                {
                    destination.get_or_insert_with(|| site.effect.clone());
                    match args.as_slice() {
                        [Ty::Interface(name, keys)] => (name, keys),
                        [Ty::Var(v)] => {
                            let incoming = site.env.declared.iter().find(|(name, keys)| {
                                name.starts_with(PARAM_SLOT) && matches!(
                                    keys.as_slice(), [key] if matches!(self.store.prune(key), Ty::Var(w) if w == *v)
                                )
                            });
                            let Some((name, _)) = incoming else {
                                if let Some(owner) = &site.env.inferred_owner
                                    && self.members.rows.contains(owner)
                                    && let Some((key, _)) =
                                        self.fn_type_params.get(owner).and_then(|ps| {
                                            ps.iter().find(|(_, t)| matches!(t,Ty::Var(w) if w==v))
                                        })
                                {
                                    let key = key.clone();
                                    self.row_need(owner, &key, &key, None, span);
                                    continue;
                                }
                                self.error(
                                    codes::AMBIGUOUS,
                                    "Cannot determine the effect argument here. Supply a typed request or declare the effect parameter in requires",
                                    span,
                                );
                                return;
                            };
                            plan.requests.push(Request {
                                start: 0,
                                effect: name.clone(),
                                destination,
                                target: Target::Incoming(0),
                                rebind: None,
                            });
                            continue;
                        }
                        _ => {
                            self.error(codes::UNKNOWN_TYPE, "Expected an effect argument", span);
                            return;
                        }
                    }
                } else {
                    (&site.effect, &args)
                };
                let index = plan.requests.len();
                self.resolve_site(&site.env, span, effect, actual, 0, 0, &mut plan, &mut leftover);
                if let Some(r) = plan.requests.get_mut(index) {
                    r.destination = destination;
                }
                // Keep an inclusion edge for effects learned later, e.g. at
                // instantiation of a generic consumer. Keyed requests have
                // already been resolved individually in the consumer scope.
                for q in plan.forwarded.drain(..) {
                    let typed = self
                        .store
                        .reqs
                        .layout(q)
                        .into_iter()
                        .flatten()
                        .map(|(e, _)| e.clone())
                        .collect();
                    self.store.reqs.edge(q, site.row, typed);
                }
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

    /// Route the calls of the group to its inferred members, whose requirements are
    /// known only now (spec §5.6.1). The inferred members share one layout, so their
    /// calls of each other pass their evidence on unchanged. A caller with a written
    /// `requires` clause has its own layout: the callee's requirements are decided at
    /// the call as a named callee's are, and so are a closure's, by key, as long as
    /// they need no slot the closure's invocations did not already pass.
    pub(super) fn route_group_calls(&mut self) {
        for (callee, env, span, row) in std::mem::take(&mut self.group_calls) {
            let Some(shared) = self.group_alias.get(&callee).cloned() else { continue };
            let needed = self.inferred_exports.get(&shared).cloned().unwrap_or_default();
            if let Some(owner) = &env.inferred_owner
                && self.group_alias.get(owner) == Some(&shared)
            {
                continue;
            }
            let Some(closure) = env.closure else {
                let group: Vec<Site> = needed
                    .into_iter()
                    .filter(|(e, _, _)| self.tracked_effect(e))
                    .map(|(effect, args, _)| Site {
                        destination: None,
                        effect,
                        args,
                        row,
                        span,
                        env: env.clone(),
                    })
                    .collect();
                if !group.is_empty() {
                    self.decide_group(group);
                }
                continue;
            };
            // The closure's slots were passed to its invocations when its sites were
            // decided, so the callee's keys are routed to slots the closure already
            // has (by key, in any order, §5.6.1), to its written requirements or to an
            // installation of that key around the call; a key none of them supplies
            // would need a slot the invocations did not pass.
            let mut group = Vec::new();
            for (effect, args, _) in needed {
                if !self.generic_effect(&effect) {
                    continue;
                }
                let k = self.keys_of(&effect, args.len());
                let installed =
                    env.withs.iter().filter_map(|w| Some((&w.effect, w.args.as_ref()?)));
                let declared = env.declared.iter().map(|(e, a)| (e, a));
                let slots = self.closures[closure].iter().map(|(e, a, _)| (e, a));
                let known = installed.chain(declared).chain(slots).any(|(e, a)| {
                    *e == effect
                        && a.len() == args.len()
                        && a[..k].iter().zip(&args).all(|(x, y)| same(&self.store, x, y))
                });
                if !known {
                    let shown = self.fmt_instance(&effect, &args);
                    let message = format!(
                        "This closure calls {callee}, which is in the recursion group being checked and whose requirements are inferred; it needs {shown}, which the closure neither requires nor installs around the call, and this prototype cannot add it to the closure's instances of {effect} after the closure's calls were decided. Write a requires clause for {callee} or the closure (spec §5.6.1)"
                    );
                    self.error(codes::CANONICAL, message, span);
                    continue;
                }
                group.push(Site { destination: None, effect, args, row, span, env: env.clone() });
            }
            if !group.is_empty() {
                self.decide_group(group);
            }
        }
    }

    /// Allocate a slot only for a new key. In particular, two unsolved key
    /// variables are distinct until ordinary inference proves them equal.
    fn residual_slot(&mut self, env: &SiteEnv, effect: &str, args: &[Ty], span: Span) -> usize {
        let k = self.keys_of(effect, args.len());
        let exports = if let Some(owner) = &env.inferred_owner {
            let shared = self.group_alias.get(owner).unwrap_or(owner).clone();
            self.inferred_exports.entry(shared).or_default()
        } else if let Some(closure) = env.closure {
            &mut self.closures[closure]
        } else {
            return 0;
        };
        let mut index = 0;
        for (e, existing, _) in exports.iter() {
            if e != effect {
                continue;
            }
            if existing.len() == args.len()
                && existing[..k].iter().zip(args).all(|(x, y)| same(&self.store, x, y))
            {
                let prior = existing.clone();
                self.improve(effect, args, &prior, "An earlier request of this body", span);
                return index;
            }
            index += 1;
        }
        exports.push((effect.to_owned(), args.to_vec(), span));
        index
    }

    /// Whether `t` is known: no inference variable and no unknown part.
    fn known_type(&self, t: &Ty) -> bool {
        let mut vars = HashSet::new();
        self.store.free_vars(t, &mut vars);
        vars.is_empty() && !self.store.has_unknown(t)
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
            plan.requests.push(Request {
                start,
                effect: effect.to_owned(),
                target,
                destination: None,
                rebind: None,
            });
            let row = match target {
                Target::Incoming(_) => passed_on.flatten(),
                _ => None,
            };
            leftover.push((effect.to_owned(), row));
        };
        // A flexible key cannot be chosen by the order of unrelated defaults.
        let k = self.keys_of(effect, args.len());
        if args[..k].iter().any(|a| self.has_flexible(a)) {
            let mut possible: Vec<&[Ty]> = Vec::new();
            for candidate in env
                .withs
                .iter()
                .filter(|w| w.effect == effect)
                .filter_map(|w| w.args.as_ref())
                .chain(env.declared.iter().filter(|(e, _)| e == effect).map(|(_, a)| a))
            {
                if candidate.len() != args.len() {
                    continue;
                }
                let key = &candidate[..k];
                let mut trial = self.store.clone();
                if key.iter().zip(args).all(|(x, y)| trial.unify(x, y).is_ok())
                    && !possible
                        .iter()
                        .any(|a| a.iter().zip(key).all(|(x, y)| same(&self.store, x, y)))
                {
                    possible.push(key);
                }
            }
            if possible.len() > 1 {
                self.error(codes::AMBIGUOUS,format!("Several keys of {effect} match this request. Annotate the argument or result type to select one (spec §5.6.1)"),span);
                plan.failed = true;
                return;
            }
        }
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
            // §5.6.6: by key only; the determined arguments are then improved.
            let k = self.keys_of(effect, args.len());
            if written.len() == args.len() && self.unify_args(&written[..k], &args[..k]) {
                let written = written.clone();
                self.improve(effect, args, &written, "The installation around it", span);
                dynamic(plan, leftover, Target::With(i));
                return;
            }
        }
        // 3. A declared incoming requirement, by key (§5.6.6).
        let k = self.keys_of(effect, args.len());
        let declared = env
            .declared
            .iter()
            .filter(|(e, _)| e == effect)
            .enumerate()
            .find(|(_, (_, w))| {
                w.len() == args.len()
                    && w[..k].iter().zip(args).all(|(a, b)| same(&self.store, a, b))
            })
            .map(|(index, (_, w))| (index, w.clone()));
        // A flexible key takes the one declared key it can be (the check above
        // rejected several), as it takes an installation of this body.
        let declared = declared.or_else(|| {
            if !args[..k].iter().any(|a| self.has_flexible(a)) {
                return None;
            }
            let (slot, written) = env
                .declared
                .iter()
                .filter(|(e, _)| e == effect)
                .enumerate()
                .find(|(_, (_, w))| {
                    let mut trial = self.store.clone();
                    w.len() == args.len()
                        && w[..k].iter().zip(args).all(|(a, b)| trial.unify(a, b).is_ok())
                })
                .map(|(index, (_, w))| (index, w.clone()))?;
            self.unify_args(&written[..k], &args[..k]).then_some((slot, written))
        });
        if let Some((slot, written)) = declared {
            self.improve(effect, args, &written, "The declared requirement", span);
            if generic && env.kind == BodyKind::Installer {
                let message = format!(
                    "This implementation needs {effect} from where it is installed; this prototype routes the evidence of a generic effect only to functions and canonical implementations (spec §5.6.1)"
                );
                self.unroutable(message, span, plan);
                return;
            }
            dynamic(plan, leftover, Target::Incoming(slot));
            return;
        }
        if self.has_member(args) {
            if let Some(owner) = &env.inferred_owner
                && self.members.rows.contains(owner)
            {
                self.member_need(owner, effect, args, span);
            } else {
                self.unroutable(format!("This label arm requires {effect} for each member outside the declared requirements"),span,plan);
            }
            return;
        }
        if env.inferred_owner.as_ref().is_some_and(|n| n.starts_with("#members:"))
            && self.members.rows.deferred.contains(&(span.start, effect.into()))
        {
            let slot = self.residual_slot(env, effect, args, span);
            dynamic(plan, leftover, Target::Incoming(slot));
            return;
        }
        if env.kind == BodyKind::Canonical && env.inferred_owner.is_some() {
            let slot = self.residual_slot(env, effect, args, span);
            dynamic(plan, leftover, Target::Incoming(slot));
            return;
        }
        // 4. The unique matching canonical implementation.
        // Matched one way on the keys (§5.6.3, §5.6.6).
        let found: Vec<usize> = (0..self.canonicals.len())
            .filter(|&i| {
                self.canonicals[i].arity == args.len()
                    && self.canonical_matches(i, effect, &args[..k])
            })
            .collect();
        match found.as_slice() {
            [] => {}
            [only] => {
                for &(layer, guards) in plan.active.iter().rev() {
                    let (_, prior_effect, prior, _) = &plan.selected[layer];
                    if guards == plan.guards || prior_effect != effect || prior.len() != args.len()
                    {
                        continue;
                    }
                    if prior.iter().zip(args).all(|(x, y)| same(&self.store, x, y)) {
                        plan.requests.push(Request {
                            start,
                            effect: effect.to_owned(),
                            destination: None,
                            target: Target::Layer(layer),
                            rebind: None,
                        });
                        return;
                    }
                    // A non-regular family such as Grow<T> containing
                    // Grow<(T,T)> can expand exponentially before MAX_DEPTH.
                    if let ([old], [new]) = (prior.as_slice(), args)
                        && let (Ty::Union(a, _), Ty::Union(b, _)) =
                            (self.store.prune(old), self.store.prune(new))
                        && a == b
                        && measure(&self.store, new, false).0 > measure(&self.store, old, false).0
                    {
                        self.unroutable(format!("Resolving {effect} for {a} does not terminate structurally: recursive type arguments grow (spec §5.6.3)"),span,plan);
                        return;
                    }
                }
                if depth >= MAX_DEPTH {
                    let message = format!(
                        "Resolving {effect} through canonical implementations does not terminate within {MAX_DEPTH} prerequisites (spec §5.6.3)"
                    );
                    self.unroutable(message, span, plan);
                    return;
                }
                if let Some((_, _, prior, layer)) =
                    plan.selected.iter().find(|(parent, e, a, _)| {
                        *parent == start
                            && e == effect
                            && a.len() == args.len()
                            && a[..k].iter().zip(args).all(|(x, y)| same(&self.store, x, y))
                    })
                {
                    self.improve(effect, args, prior, "The same key at this call", span);
                    plan.requests.push(Request {
                        start,
                        effect: effect.to_owned(),
                        destination: None,
                        target: Target::Layer(*layer),
                        rebind: None,
                    });
                    return;
                }
                let only = *only;
                let (scheme, rows) = self.store.instantiate_rows(&self.canonicals[only].scheme);
                let parts = parts(scheme);
                let mut head = parts.first().cloned().map(tuple_items).unwrap_or_default();
                let mut name = self.canonicals[only].name.clone();
                if let Some(field) = select_label(&self.store, &mut head, &args[..k]) {
                    let binding = crate::report::LabelUse { owner: name, field, call: None };
                    name = binding.specialized();
                    self.labels.push(binding);
                }
                for (p, t) in head.iter().zip(args).take(k) {
                    let _ = self.store.unify(p, t);
                }
                let prereqs = self.canonicals[only].prereqs.clone();
                plan.layers.push(EvidenceLayer::Canonical(name));
                plan.provides.push(effect.to_owned());
                let layer = plan.layers.len() - 1;
                plan.selected.push((start, effect.to_owned(), args.to_vec(), layer));
                plan.requests.push(Request {
                    start,
                    effect: effect.to_owned(),
                    destination: None,
                    target: Target::Layer(layer),
                    rebind: None,
                });
                plan.active.push((layer, plan.guards));
                for (index, (prereq, args)) in
                    prereqs.iter().zip(parts.into_iter().skip(1)).enumerate()
                {
                    let guard = usize::from(self.canonicals[only].payloads.contains(&index));
                    plan.guards += guard;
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
                    plan.guards -= guard;
                    if plan.failed {
                        break;
                    }
                }
                for row in self.canonicals[only].row_prereqs.clone() {
                    let q = rows[&row];
                    plan.forwarded.push(q);
                    let needs = self.store.reqs.layout(q).cloned().unwrap_or_default();
                    for (e, a) in needs {
                        self.resolve_site(env, span, &e, &a, depth + 1, layer + 1, plan, leftover);
                    }
                }
                plan.active.pop();
                // Improvement, once the prerequisites have fixed what they determine.
                self.improve(effect, args, &head, "The canonical implementation", span);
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
        // 5. Unresolved. A `for` loop's source of a known type that nothing traverses
        // is an error (iteration design D.4 step 5).
        if depth == 0
            && let Some(&source) = self.traversal_sources.get(&span)
            && let Some(key) = args.first()
            && self.known_type(key)
        {
            let shown = self.store.format(key);
            let message = format!(
                "for expects a source with an Iterate implementation, found {shown}: no implementation of Iterate<{shown}, _, _> is in scope (spec §2.2)"
            );
            self.error(codes::TYPE_MISMATCH, message, source);
            leftover.push((effect.to_owned(), None));
            return;
        }
        // The traversal effects are the language's: no host provides them, so a
        // request whose key is known and that no evidence answers is an error here,
        // wherever it came from (a consumer called with `5`, a view's prerequisite),
        // rather than a requirement left to the host (iteration design D.4 step 5).
        if telos_syntax::library::TRAVERSAL_EFFECTS.contains(&effect)
            && args.first().is_some_and(|key| self.known_type(key))
        {
            let shown = self.store.format(&args[0]);
            let message = format!(
                "No implementation of {effect}<{shown}> is in scope: {shown} cannot be {} (spec {})",
                if effect == telos_syntax::library::ITERATE { "traversed" } else { "reversed" },
                if effect == telos_syntax::library::ITERATE { "\u{a7}2.2" } else { "\u{a7}2.3.8" },
            );
            if depth == 0 {
                self.traversal_misses.push((effect.to_owned(), shown, span));
                self.error(codes::TYPE_MISMATCH, message, span);
            } else {
                self.consequential.push((effect.to_owned(), shown, message, span));
            }
            leftover.push((effect.to_owned(), None));
            return;
        }
        // A source whose type is not known, in a body whose requirements are not
        // inferred, cannot select evidence and cannot pass the choice to callers.
        if depth == 0
            && env.kind == BodyKind::Fn
            && env.inferred_owner.is_none()
            && let Some(&source) = self.traversal_sources.get(&span)
            && let Some(Ty::Var(_)) = args.first().map(|k| self.store.prune(k))
        {
            let message = "Cannot tell what is being iterated: the type of this expression is not known here. Annotate it, or declare requires Iterate<S, T> for its type (spec §2.2)";
            self.error(codes::CANONICAL, message, source);
            plan.failed = true;
            return;
        }
        // A name-only row bound cannot authorize a different key.
        if generic && env.declared.iter().any(|(e, _)| e == effect) {
            let shown = self.fmt_instance(effect, args);
            self.unroutable(format!("No declared key matches {shown} (spec §5.6.1)"), span, plan);
            return;
        }
        // Otherwise it joins the row.
        match env.kind {
            BodyKind::Fn | BodyKind::Closure if generic || env.kind == BodyKind::Fn => {
                let slot = self.residual_slot(env, effect, args, span);
                dynamic(plan, leftover, Target::Incoming(slot));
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
            _ => dynamic(plan, leftover, Target::Incoming(0)),
        }
    }

    fn unroutable(&mut self, message: String, span: Span, plan: &mut Plan) {
        self.error(codes::CANONICAL, message, span);
        plan.failed = true;
    }

    /// An instance as written: trailing determined arguments that are unknown or
    /// stand for an omitted argument, and occur in no other argument, are left out
    /// (§5.6.6), so `Iterate<S>` reads as the signature that declared it.
    pub(super) fn fmt_instance(&self, effect: &str, args: &[Ty]) -> String {
        let k = self.keys_of(effect, args.len());
        let mut end = args.len();
        while end > k {
            let Ty::Var(v) = self.store.prune(&args[end - 1]) else { break };
            let omitted =
                self.store.rigid_of(&Ty::Var(v)).is_none() || self.omitted_vars.contains(&v);
            let mut elsewhere = HashSet::new();
            for a in &args[..end - 1] {
                collect_vars(&self.store, a, &mut elsewhere);
            }
            if !omitted || elsewhere.contains(&v) {
                break;
            }
            end -= 1;
        }
        if end == 0 {
            return effect.to_owned();
        }
        let args = self.store.format_many(&args[..end]);
        format!("{effect}<{}>", args.join(", "))
    }

    /// Make each request reach its evidence: a request whose installation or incoming
    /// evidence would be answered first by something nearer (an installation of the
    /// body, or a layer added for another request) is rebound to it, for its effect
    /// only, just outside the layer that makes it. Then check by walking the layers as
    /// the runtime does; a plan whose layers capture each other's requests is
    /// rejected, never run.
    fn route(&mut self, env: &SiteEnv, span: Span, plan: &mut Plan) {
        // The fast path below handles one slot per interface. When a boundary
        // repeats an interface, or a sibling subtree would intercept a later
        // prerequisite, materialize an explicit frame for each callee.
        let mut seen = HashSet::new();
        if plan.requests.iter().any(|r| {
            r.destination.is_some()
                || matches!(r.target,Target::Incoming(i) if i>0)
                || !seen.insert((r.start, &r.effect))
                || matches!(r.target, Target::Layer(i) if i < r.start || plan.provides[r.start..i]
                    .iter().any(|p| self.offers(p, &r.effect)))
        }) {
            match keyed_layers(plan, env, span, 0) {
                Ok(layers) => plan.layers = layers,
                Err(message) => self.unroutable(message, span, plan),
            }
            return;
        }
        for r in 0..plan.requests.len() {
            let (start, target) = (plan.requests[r].start, plan.requests[r].target);
            let effect = plan.requests[r].effect.clone();
            let layered = plan.provides[start..].iter().any(|p| self.offers(p, &effect));
            let (hidden, source) = match target {
                Target::Layer(_) => continue,
                Target::With(i) => (
                    layered || env.withs[i + 1..].iter().any(|w| self.offers(&w.effect, &effect)),
                    Some(EvidenceSource::With(env.withs[i].anchor, effect.clone())),
                ),
                Target::Incoming(_) => (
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
                Target::With(_) | Target::Incoming(_) => r.rebind,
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

/// Slot zero is the ordinary default. Other slots are private to elaborated
/// code and carry no types at runtime.
fn slot_name(effect: &str, index: usize) -> String {
    if index == 0 { effect.to_owned() } else { format!("{effect}#slot{index}") }
}

/// Build inside out: bind all the callee's slots together, then surround them
/// with each canonical installation and its own prerequisite frame. Sibling
/// prerequisites cannot redirect a request made through a captured slot.
fn keyed_layers(
    plan: &Plan,
    env: &SiteEnv,
    span: Span,
    start: usize,
) -> Result<Vec<EvidenceLayer>, String> {
    let mut slots = HashMap::new();
    let mut layers = Vec::new();
    let mut outer = Vec::new();
    let mut bound = HashSet::new();
    for request in plan.requests.iter().filter(|r| r.start == start) {
        let effect = &request.effect;
        let dest = request.destination.as_ref().unwrap_or(effect);
        let index = slots.entry(dest).or_insert(0);
        let slot = slot_name(dest, *index);
        *index += 1;
        let source = match request.target {
            Target::Layer(i) => {
                let alias = format!("#canonical{}_{}", span.start, i);
                if i < start {
                    layers.push(EvidenceLayer::Recursive { alias, slot });
                    continue;
                }
                if bound.insert(i) {
                    let EvidenceLayer::Canonical(name) = &plan.layers[i] else { unreachable!() };
                    outer.push(EvidenceLayer::Bind { name: name.clone(), alias: alias.clone() });
                    outer.extend(keyed_layers(plan, env, span, i + 1)?);
                }
                layers.push(EvidenceLayer::Forward { alias, slot });
                continue;
            }
            Target::With(i) => EvidenceSource::With(env.withs[i].anchor, effect.clone()),
            Target::Incoming(i) => EvidenceSource::Incoming(
                env.entry.ok_or_else(|| format!("Cannot capture incoming {effect} here"))?,
                slot_name(effect, i),
            ),
        };
        layers.push(EvidenceLayer::Rebind { source, effect: slot });
    }
    layers.extend(outer);
    Ok(layers)
}

/// The size of a type (constructors and variables) and how often each variable occurs.
fn measure(
    store: &crate::types::Store,
    t: &Ty,
    structural: bool,
) -> (usize, HashMap<VarId, usize>) {
    fn go(
        store: &crate::types::Store,
        t: &Ty,
        size: &mut usize,
        occ: &mut HashMap<VarId, usize>,
        path: &mut Vec<String>,
        structural: bool,
    ) {
        *size += 1;
        match store.prune(t) {
            Ty::Var(v) => *occ.entry(v).or_default() += 1,
            Ty::Union(name, args)
                if structural && path.len() < 64 && *size < 4096 && !path.contains(&name) =>
            {
                let members = store.alternatives(&name, &args);
                path.push(name);
                for member in members {
                    *size += 1;
                    for field in member.fields {
                        go(store, &field, size, occ, path, structural);
                    }
                }
                path.pop();
            }
            Ty::Tuple(items) | Ty::Interface(_, items) | Ty::Union(_, items) => {
                for i in &items {
                    go(store, i, size, occ, path, structural);
                }
            }
            Ty::Request(f, a) => {
                go(store, &f, size, occ, path, structural);
                go(store, &a, size, occ, path, structural);
            }
            Ty::Packed(i) | Ty::Option(i) | Ty::List(i) | Ty::Result(i, _) => {
                go(store, &i, size, occ, path, structural)
            }
            Ty::Fn(params, ret, _) => {
                for p in &params {
                    go(store, p, size, occ, path, structural);
                }
                go(store, &ret, size, occ, path, structural);
            }
            Ty::Record(fields, rest) => {
                for f in fields.values() {
                    go(store, f, size, occ, path, structural);
                }
                if let Some(r) = rest {
                    go(store, &r, size, occ, path, structural);
                }
            }
            _ => {}
        }
    }
    let mut size = 0;
    let mut occ = HashMap::new();
    let mut path = Vec::new();
    go(store, t, &mut size, &mut occ, &mut path, structural);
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
        Ty::Tuple(items) | Ty::Interface(_, items) | Ty::Union(_, items) => {
            for i in &items {
                collect_vars(store, i, out);
            }
        }
        Ty::Request(f, a) => {
            collect_vars(store, &f, out);
            collect_vars(store, &a, out);
        }
        Ty::Packed(i) | Ty::Option(i) | Ty::List(i) | Ty::Result(i, _) => {
            collect_vars(store, &i, out)
        }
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
pub(super) fn same(store: &crate::types::Store, a: &Ty, b: &Ty) -> bool {
    let a = store.prune(a);
    let b = store.prune(b);
    match (&a, &b) {
        (Ty::Var(x), Ty::Var(y)) => x == y,
        (Ty::Int, Ty::Int)
        | (Ty::Float, Ty::Float)
        | (Ty::Str, Ty::Str)
        | (Ty::Bool, Ty::Bool)
        | (Ty::Unit, Ty::Unit)
        | (Ty::Range, Ty::Range)
        | (Ty::Never, Ty::Never) => true,
        (Ty::Fn(xs, x, r), Ty::Fn(ys, y, s)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(a, b)| same(store, a, b))
                && same(store, x, y)
                && store.reqs.raw(*r) == store.reqs.raw(*s)
        }
        (Ty::Packed(e), Ty::Packed(f)) => same(store, e, f),
        (Ty::Request(e, x), Ty::Request(f, y)) => same(store, e, f) && same(store, x, y),
        (Ty::Error(r), Ty::Error(s)) => store.find_row(*r) == store.find_row(*s),
        (Ty::Live(x), Ty::Live(y))
        | (Ty::State(x), Ty::State(y))
        | (Ty::Effect(x), Ty::Effect(y)) => x == y,
        (Ty::View(x), Ty::View(y)) => x == y,
        (Ty::Fixed(x), Ty::Fixed(y)) => x == y,
        (Ty::Option(x), Ty::Option(y)) | (Ty::List(x), Ty::List(y)) => same(store, x, y),
        (Ty::Tuple(xs), Ty::Tuple(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| same(store, x, y))
        }
        (Ty::Interface(n, xs), Ty::Interface(m, ys)) | (Ty::Union(n, xs), Ty::Union(m, ys)) => {
            n == m && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| same(store, x, y))
        }
        (Ty::Result(x, r), Ty::Result(y, s)) => {
            same(store, x, y) && store.find_row(*r) == store.find_row(*s)
        }
        (Ty::Record(..), Ty::Record(..)) => {
            let (xs, xr) = store.record_view(&a).expect("record variant");
            let (ys, yr) = store.record_view(&b).expect("record variant");
            xs.len() == ys.len()
                && xs.iter().zip(&ys).all(|((n, x), (m, y))| n == m && same(store, x, y))
                && match (xr, yr) {
                    (None, None) => true,
                    (Some(x), Some(y)) => same(store, &x, &y),
                    _ => false,
                }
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
    open: &[ReqId],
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
        (Ty::Record(..), Ty::Record(..)) => {
            let (fields, tail) = store.record_view(&p).expect("record variant");
            let (mut actual, tail_ty) = store.record_view(&t).expect("record variant");
            if tail_ty.is_some() {
                return same(store, &p, &t);
            }
            for (key, ty) in fields {
                let selected = if key.starts_with('[') {
                    actual.pop_first().map(|(_, v)| v)
                } else {
                    actual.remove(&key)
                };
                let Some(value) = selected else { return false };
                if !matches(store, &ty, &value, vars, open, subst) {
                    return false;
                }
            }
            match tail {
                Some(r) => matches(store, &r, &Ty::Record(actual, None), vars, open, subst),
                None => actual.is_empty(),
            }
        }
        (Ty::Option(x), Ty::Option(y)) | (Ty::List(x), Ty::List(y)) => {
            matches(store, x, y, vars, open, subst)
        }
        (Ty::Fn(xs, x, r), Ty::Fn(ys, y, _)) => {
            (open.contains(r) || same(store, &p, &t))
                && xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| matches(store, x, y, vars, open, subst))
                && matches(store, x, y, vars, open, subst)
        }
        (Ty::Tuple(xs), Ty::Tuple(ys)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| matches(store, x, y, vars, open, subst))
        }
        (Ty::Interface(n, xs), Ty::Interface(m, ys)) | (Ty::Union(n, xs), Ty::Union(m, ys)) => {
            n == m
                && xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| matches(store, x, y, vars, open, subst))
        }
        (Ty::Result(x, r), Ty::Result(y, s)) => {
            matches(store, x, y, vars, open, subst) && store.find_row(*r) == store.find_row(*s)
        }
        _ => same(store, &p, &t),
    }
}

/// Resolve the label from a closed input before ordinary record unification.
/// record_view uses a BTreeMap, independent of construction and alias order.
pub(super) fn select_label(
    store: &crate::types::Store,
    patterns: &mut [Ty],
    actual: &[Ty],
) -> Option<String> {
    let field = patterns.iter().zip(actual).find_map(|(p, t)| {
        let Ty::Record(fields, _) = p else { return None };
        if !fields.keys().any(|n| n.starts_with('[')) {
            return None;
        }
        let (map, rest) = store.record_view(t)?;
        if rest.is_some() {
            return None;
        }
        map.into_keys().next()
    })?;
    for p in patterns {
        replace_label(p, &field);
    }
    Some(field)
}

pub(super) fn replace_label(ty: &mut Ty, field: &str) {
    match ty {
        Ty::Record(fields, _) => {
            if let Some(key) = fields.keys().find(|k| k.starts_with('[')).cloned() {
                let v = fields.remove(&key).expect("selected field");
                fields.insert(field.to_owned(), v);
            }
        }
        Ty::Tuple(ts) => {
            for t in ts {
                replace_label(t, field)
            }
        }
        Ty::List(t) | Ty::Option(t) | Ty::Result(t, _) => replace_label(t, field),
        _ => {}
    }
}

pub(super) fn has_label(t: &Ty) -> bool {
    matches!(t, Ty::Record(fields, _) if fields.keys().any(|n| n.starts_with('[')))
}
