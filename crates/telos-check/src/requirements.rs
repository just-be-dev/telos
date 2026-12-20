//! Requirement rows (§5, "Inference and interfaces"): the implicit implementations a
//! function, closure or handler needs when it runs.
//!
//! A row stores typed evidence and a monotone projection to effect names. Rows are connected by inclusion
//! edges `from ⊆ to` that may exclude names (a `given` handles its effect, a function
//! discharges the private cells it owns). Adding a name propagates it along the edges
//! at once, so a row always holds every name that reaches it. A row from a written
//! `requires` clause is bounded: a name outside the bound is recorded as a
//! [`Violation`] and stops there.
//!
//! The rows of a generalized declaration are copied on instantiation together with the
//! edges between them, which makes a function polymorphic in its callbacks' rows: the
//! row of `fn apply(f) { f() }` is whatever `f` requires at each call.
//!
//! Private mutable cells captured by a closure are tracked as `Heap#n` tokens (shown
//! as `Heap`, §5.1–5.2), one per `mut` declaration.
//!
//! A forked child's requirements reach the fork site twice: as themselves (the child
//! inherits the handler context, §9 rule 2) and as `Forked#E` tokens (shown as `E`)
//! through a forking edge, so a `given` can tell that tasks forked in its body perform
//! `E` (§9.2: a handler with `mut` state is not shared across tasks).

use std::collections::{BTreeSet, HashMap};

use telos_core::Span;

/// A requirement row (an index into [`Reqs`]).
pub(crate) type ReqId = usize;

/// The built-in effect of persistent mutable state (§5.2).
pub(crate) const HEAP: &str = "Heap";

/// The prefix of a token for an effect that forked children perform.
pub(crate) const FORKED: &str = "Forked#";

/// The effect a row name stands for: a cell token `Heap#n` is `Heap`, a fork token
/// `Forked#E` is `E`.
pub(crate) fn effect_of(name: &str) -> &str {
    if name.starts_with("Heap#") {
        HEAP
    } else if let Some(e) = name.strip_prefix(FORKED) {
        e
    } else {
        name
    }
}

/// What a name becomes across a forking edge: cells are checked by the ownership
/// pass, effects become fork tokens.
fn forked(name: &str) -> Option<String> {
    if name.starts_with("Heap#") {
        None
    } else if name.starts_with(FORKED) {
        Some(name.to_owned())
    } else {
        Some(format!("{FORKED}{name}"))
    }
}

/// Where a bounded row was declared: reported when the bound is exceeded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    pub(crate) span: Span,
    /// `bad`, `closure`, `machine door`.
    pub(crate) owner: String,
}

/// A name that reached a bounded row outside its bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Violation {
    pub(crate) origin: Origin,
    /// The effect (cell tokens are reported as `Heap`).
    pub(crate) effect: String,
    /// The row name that arrived: a cell token `Heap#n` names the captured cell.
    pub(crate) name: String,
}

#[derive(Clone, Debug)]
struct Edge {
    to: ReqId,
    except: BTreeSet<String>,
    /// A forking edge: names arrive as fork tokens.
    fork: bool,
}

/// The evidence layout of a callable row. Names alone cannot distinguish
/// two keys. Each instantiation substitutes these types together with the
/// function's inputs and result.
pub(crate) type Instances = Vec<(String, Vec<crate::types::Ty>)>;
#[derive(Clone, Debug, Default)]
pub(crate) struct Contract {
    pub instances: Instances,
    pub parameters: Vec<(usize, Instances)>,
    pub folds: Vec<Fold>,
}

#[derive(Clone, Debug)]
pub(crate) struct Fold {
    pub key: String,
    pub index: usize,
    /// Instantiated by the very same substitution as the enclosing signature.
    pub family: crate::types::Ty,
    pub packed: bool,
    pub needs: Instances,
    pub dispatch: bool,
}

#[derive(Clone, Debug)]
struct Slot {
    contract: Option<Contract>,
    // Only rows related as function *values* share a calling convention.
    // Ordinary requirement propagation (e.g. performing a call) never joins them.
    layout_parent: ReqId,
    layout: Option<Instances>,
    names: BTreeSet<String>,
    /// The written bound, with where it was written.
    bound: Option<(BTreeSet<String>, Origin)>,
    out: Vec<Edge>,
    level: u32,
}

/// All requirement rows of a check. Cloned with the [`Store`](crate::types::Store)
/// for trial unifications.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reqs {
    slots: Vec<Slot>,
    violations: Vec<Violation>,
}

impl Reqs {
    fn root(&self, mut q: ReqId) -> ReqId {
        while self.slots[q].layout_parent != q {
            q = self.slots[q].layout_parent;
        }
        q
    }

    pub(crate) fn layout(&self, q: ReqId) -> Option<&Instances> {
        self.slots[self.root(q)].layout.as_ref()
    }

    pub(crate) fn set_layout(&mut self, q: ReqId, layout: Instances) {
        let root = self.root(q);
        self.slots[root].layout = Some(layout);
    }

    /// Specialize a bounded callable in a union declaration without changing
    /// the declaration's keys or sharing its row across type applications.
    pub(crate) fn specialize(&mut self, q: ReqId, level: u32, layout: Instances) -> ReqId {
        let slot = &self.slots[q];
        let Some((names, origin)) = slot.bound.clone() else { return q };
        let fresh = self.bounded(names, origin, level);
        self.set_layout(fresh, layout);
        fresh
    }

    pub(crate) fn join_layouts(&mut self, a: ReqId, b: ReqId) {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        let (root, child) = (a.min(b), a.max(b));
        self.slots[child].layout_parent = root;
        let other = self.slots[child].layout.take();
        if self.slots[root].layout.as_ref().is_none_or(Vec::is_empty) && other.is_some() {
            self.slots[root].layout = other;
        }
    }

    pub(crate) fn contract(&self, r: ReqId) -> Option<&Contract> {
        self.slots[r].contract.as_ref()
    }
    pub(crate) fn contract_mut(&mut self, r: ReqId) -> &mut Contract {
        self.slots[r].contract.get_or_insert_with(Contract::default)
    }
    pub(crate) fn bounded_row(&self, r: ReqId) -> bool {
        self.slots[r].bound.is_some()
    }

    /// A fresh inferred row.
    pub(crate) fn fresh(&mut self, level: u32) -> ReqId {
        self.slots.push(Slot {
            contract: None,
            layout_parent: self.slots.len(),
            layout: None,
            names: BTreeSet::new(),
            bound: None,
            out: Vec::new(),
            level,
        });
        self.slots.len() - 1
    }

    /// A row bounded by a written `requires` clause. It also advertises the bound:
    /// callers see exactly the written effects.
    pub(crate) fn bounded(&mut self, names: BTreeSet<String>, origin: Origin, level: u32) -> ReqId {
        self.slots.push(Slot {
            contract: None,
            layout_parent: self.slots.len(),
            layout: None,
            names: names.clone(),
            bound: Some((names, origin)),
            out: Vec::new(),
            level,
        });
        self.slots.len() - 1
    }

    /// Drop the bound of a row that was rigid only while its declaration was checked
    /// (a requirement row variable, spec §5.8): it is then generalized like an
    /// inferred row.
    pub(crate) fn release(&mut self, r: ReqId) {
        self.slots[r].bound = None;
    }

    /// The names of a row, cell tokens included.
    pub(crate) fn raw(&self, r: ReqId) -> &BTreeSet<String> {
        &self.slots[r].names
    }

    /// The effects of a row as users read them (cell tokens become `Heap`), sorted.
    pub(crate) fn effects(&self, r: ReqId) -> Vec<String> {
        let set: BTreeSet<&str> = self.slots[r].names.iter().map(|n| effect_of(n)).collect();
        set.into_iter().map(str::to_owned).collect()
    }

    /// The number of violations recorded so far.
    pub(crate) fn violation_count(&self) -> usize {
        self.violations.len()
    }

    /// Report the violations recorded after the first `from` against `origin`
    /// instead of the bound they exceeded, when that bound is a callable type's: an
    /// argument that needs more than its parameter's callable type allows is
    /// reported where it is passed, not where the parameter was declared (which may
    /// be in another module).
    pub(crate) fn relocate_since(&mut self, from: usize, origin: &Origin) {
        for v in self.violations.iter_mut().skip(from) {
            if v.origin.owner == "callable type" {
                v.origin = origin.clone();
            }
        }
        let mut seen = Vec::new();
        self.violations.retain(|v| {
            let fresh = !seen.contains(v);
            if fresh {
                seen.push(v.clone());
            }
            fresh
        });
    }

    /// Take the violations recorded so far.
    pub(crate) fn take_violations(&mut self) -> Vec<Violation> {
        std::mem::take(&mut self.violations)
    }

    /// Add names to a row and everything it flows into.
    pub(crate) fn add<I: IntoIterator<Item = String>>(&mut self, r: ReqId, names: I) {
        let mut work: Vec<(ReqId, String)> = names.into_iter().map(|n| (r, n)).collect();
        while let Some((r, name)) = work.pop() {
            let slot = &self.slots[r];
            if slot.names.contains(&name) {
                continue;
            }
            if let Some((bound, origin)) = &slot.bound
                && !bound.contains(effect_of(&name))
            {
                let v = Violation {
                    origin: origin.clone(),
                    effect: effect_of(&name).into(),
                    name: name.clone(),
                };
                if !self.violations.contains(&v) {
                    self.violations.push(v);
                }
                continue;
            }
            let slot = &mut self.slots[r];
            slot.names.insert(name.clone());
            for e in &slot.out {
                if e.except.contains(&name) {
                    continue;
                }
                if !e.fork {
                    work.push((e.to, name.clone()));
                } else if let Some(n) = forked(&name) {
                    work.push((e.to, n));
                }
            }
        }
    }

    /// `from ⊆ to`, except the names in `except`.
    pub(crate) fn edge(&mut self, from: ReqId, to: ReqId, except: BTreeSet<String>) {
        if from == to {
            return;
        }
        let names: Vec<String> =
            self.slots[from].names.iter().filter(|n| !except.contains(*n)).cloned().collect();
        self.slots[from].out.push(Edge { to, except, fork: false });
        self.add(to, names);
    }

    /// `from` is a forked child's row and `to` the fork site's: every effect of
    /// `from` reaches `to` as a fork token.
    pub(crate) fn fork_edge(&mut self, from: ReqId, to: ReqId) {
        let names: Vec<String> = self.slots[from].names.iter().filter_map(|n| forked(n)).collect();
        self.slots[from].out.push(Edge { to, except: BTreeSet::new(), fork: true });
        self.add(to, names);
    }

    /// `from ⊆ to`.
    pub(crate) fn flow(&mut self, from: ReqId, to: ReqId) {
        self.edge(from, to, BTreeSet::new());
    }

    /// Two rows hold the same names from now on.
    pub(crate) fn equate(&mut self, a: ReqId, b: ReqId) {
        self.flow(a, b);
        self.flow(b, a);
    }

    /// Whether names added to `from` can reach `to` (ignoring exclusions and bounds).
    pub(crate) fn reaches(&self, from: ReqId, to: ReqId) -> bool {
        let mut seen = BTreeSet::new();
        let mut work = vec![from];
        while let Some(r) = work.pop() {
            if r == to {
                return true;
            }
            if seen.insert(r) {
                work.extend(self.slots[r].out.iter().map(|e| e.to));
            }
        }
        false
    }

    /// A private callback adapter may only forward evidence along ordinary
    /// inclusion edges. A local handler or fork needs a decision at the
    /// inner invocation, where the corresponding key must be declared.
    pub(crate) fn intercepted(&self, from: ReqId, to: ReqId, effect: &str) -> bool {
        let mut work = vec![from];
        let mut seen = BTreeSet::new();
        while let Some(r) = work.pop() {
            if !seen.insert(r) || r == to {
                continue;
            }
            for e in &self.slots[r].out {
                if (e.fork || e.except.contains(effect)) && self.reaches(e.to, to) {
                    return true;
                }
                work.push(e.to);
            }
        }
        false
    }

    /// Copy the rows deeper than `level` reachable from `r`, with the edges between
    /// them (instantiation of a generalized declaration). Bounded rows are shared.
    pub(crate) fn copy(
        &mut self,
        r: ReqId,
        level: u32,
        at: u32,
        map: &mut HashMap<ReqId, ReqId>,
    ) -> ReqId {
        if let Some(c) = map.get(&r) {
            return *c;
        }
        let slot = &self.slots[r];
        if (slot.bound.is_some() && slot.contract.is_none() && self.layout(r).is_none())
            || slot.level <= level
        {
            return r;
        }
        let bound = slot.bound.clone();
        let names = slot.names.clone();
        let edges = slot.out.clone();
        let c = self.fresh(at);
        self.slots[c].names = names;
        self.slots[c].bound = bound;
        map.insert(r, c);
        for e in edges {
            let to = self.copy(e.to, level, at, map);
            self.slots[c].out.push(Edge { to, except: e.except, fork: e.fork });
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin() -> Origin {
        Origin { span: Span::new(0, 1), owner: "f".into() }
    }

    #[test]
    fn names_propagate_along_edges_minus_exclusions() {
        let mut r = Reqs::default();
        let body = r.fresh(1);
        let outer = r.fresh(1);
        r.edge(body, outer, BTreeSet::from(["Counter".to_owned()]));
        r.add(body, ["Counter".to_owned(), "Log".to_owned()]);
        assert_eq!(r.effects(outer), ["Log"]);
    }

    #[test]
    fn a_bound_records_violations() {
        let mut r = Reqs::default();
        let body = r.fresh(1);
        let declared = r.bounded(BTreeSet::new(), origin(), 1);
        r.flow(body, declared);
        r.add(body, ["Counter".to_owned()]);
        let v = r.take_violations();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].effect, "Counter");
        assert!(r.raw(declared).is_empty());
    }

    #[test]
    fn a_forking_edge_turns_effects_into_fork_tokens() {
        let mut r = Reqs::default();
        let child = r.fresh(1);
        let site = r.fresh(1);
        let outer = r.fresh(1);
        r.fork_edge(child, site);
        r.edge(site, outer, BTreeSet::from(["Forked#Log".to_owned()]));
        r.add(child, ["Counter".to_owned(), "Log".to_owned(), "Heap#1".to_owned()]);
        let raw: Vec<&str> = r.raw(site).iter().map(String::as_str).collect();
        assert_eq!(raw, ["Forked#Counter", "Forked#Log"]);
        assert_eq!(r.effects(site), ["Counter", "Log"]);
        let raw: Vec<&str> = r.raw(outer).iter().map(String::as_str).collect();
        assert_eq!(raw, ["Forked#Counter"]);
    }

    #[test]
    fn copies_keep_internal_edges() {
        let mut r = Reqs::default();
        let param = r.fresh(1);
        let result = r.fresh(1);
        r.flow(param, result);
        let mut map = HashMap::new();
        let p2 = r.copy(param, 0, 1, &mut map);
        let r2 = r.copy(result, 0, 1, &mut map);
        r.add(p2, ["Counter".to_owned()]);
        assert_eq!(r.effects(r2), ["Counter"]);
        assert!(r.raw(result).is_empty());
    }
}
