//! Capture summaries (§6.4): the tracked roots a value can retain, field by field.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use telos_core::Span;

/// A tracked root: a stable symbolic identity in the analyzer's arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct RootId(pub(crate) u32);

/// What a root stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RootKind {
    Incoming,
    /// A scoped instance, `given h as c` (§6.3): valid only inside its installation.
    Instance,
    /// A task scope (the parameter of a `Task.scope` callback) or a task handle
    /// (`tasks.Fork(f)`): valid only inside its `Task.scope` call (§9).
    Handle,
    /// A `mut` location (§5.1): private to its frame unless promoted (§5.2).
    Cell,
    /// A one-shot continuation, `Op, k => ...` (§7): affine, and valid only
    /// inside its clause while the transfer API is open.
    Continuation,
    /// A parameter of a function or closure being summarized: a stand-in for whatever
    /// the caller passes (§6.4.1 "Generic calls").
    Param(usize),
    /// What invoking parameter `i` returns, in a summary: replaced at each call by the
    /// result of invoking the argument.
    ParamResult(usize),
}

/// The lexical context a root lives in, or a destination must outlive: the frames
/// (function, closure, handler or clause bodies) and `given` installations around it,
/// outermost first. Ids are unique across one analysis, so membership is meaningful
/// between any two contexts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ctx {
    pub(crate) frames: Vec<u32>,
    pub(crate) withs: Vec<u32>,
}

/// One root.
#[derive(Clone, Debug)]
pub(crate) struct RootInfo {
    pub(crate) kind: RootKind,
    /// The source name (`c`, `count`, `resume`, a parameter).
    pub(crate) name: String,
    /// Where it is introduced.
    pub(crate) intro: Span,
    /// Where it lives: its innermost frame owns it; an instance's innermost `given` is
    /// its own installation.
    pub(crate) ctx: Ctx,
}

impl RootInfo {
    /// The owning frame.
    pub(crate) fn frame(&self) -> u32 {
        self.ctx.frames.last().copied().unwrap_or(0)
    }

    /// Whether a destination that must outlive `dest` would outlive this root
    /// (§6.4.2): an instance must stay inside its installation, a cell or a
    /// continuation inside its frame.
    pub(crate) fn outlived_by(&self, dest: &Ctx) -> bool {
        match self.kind {
            RootKind::Instance | RootKind::Handle => {
                self.ctx.withs.last().is_some_and(|w| !dest.withs.contains(w))
            }
            RootKind::Incoming
            | RootKind::Cell
            | RootKind::Continuation
            | RootKind::Param(_)
            | RootKind::ParamResult(_) => !dest.frames.contains(&self.frame()),
        }
    }
}

/// How a value reaches a root: `field reader`, `the closure captures db`, ...
pub(crate) type Path = Rc<Vec<String>>;

/// Prefix `step` to a path.
pub(crate) fn step(step: impl Into<String>, path: &Path) -> Path {
    let mut v = Vec::with_capacity(path.len() + 1);
    v.push(step.into());
    v.extend(path.iter().cloned());
    Rc::new(v)
}

/// The capture summary of a value.
#[derive(Clone, Debug, Default)]
pub(crate) struct Val {
    /// Every root a retained copy keeps reachable, with one path to each.
    pub(crate) roots: BTreeMap<RootId, Path>,
    /// Separate summaries per record field or tuple position (`"0"`, `"1"`, ...), when
    /// the value's shape is known (§6.4.1 "Transitivity").
    pub(crate) parts: Option<BTreeMap<String, Val>>,
    /// What invoking it does, when it is a known callable.
    pub(crate) call: Option<Rc<Callable>>,
}

/// The contract of a callable (§6.4 "Result captures", "Retention constraints").
#[derive(Clone, Debug, Default)]
pub(crate) struct Callable {
    /// One [`RootKind::Param`] root per parameter.
    pub(crate) params: Vec<RootId>,
    /// What a result may retain, in terms of `params` and captured roots.
    pub(crate) ret: Val,
    /// Parameters retained beyond the call, and where.
    pub(crate) keeps: Vec<(usize, Ctx, Span)>,
    /// Parameters the callable may use more than once: an affine argument there is
    /// rejected (§12 "Pass an effect owning a one-shot continuation to a retry
    /// combinator").
    pub(crate) multi: BTreeSet<usize>,
}

impl Val {
    /// Owned data: no tracked roots.
    pub(crate) fn owned() -> Self {
        Self::default()
    }

    /// A value reaching exactly `root`.
    pub(crate) fn root(root: RootId, path: Path) -> Self {
        Self { roots: BTreeMap::from([(root, path)]), parts: None, call: None }
    }

    /// A composite with known parts; its roots are theirs, each path prefixed.
    pub(crate) fn composite(parts: BTreeMap<String, Val>, label: impl Fn(&str) -> String) -> Self {
        let mut roots = BTreeMap::new();
        for (k, v) in &parts {
            for (r, p) in &v.roots {
                roots.entry(*r).or_insert_with(|| step(label(k), p));
            }
        }
        Self { roots, parts: Some(parts), call: None }
    }

    /// The union of two possible values (a join, §6.4.1 "Alternatives").
    pub(crate) fn join(&self, other: &Self) -> Self {
        let mut roots = self.roots.clone();
        for (r, p) in &other.roots {
            roots.entry(*r).or_insert_with(|| p.clone());
        }
        let parts = match (&self.parts, &other.parts) {
            (Some(a), Some(b)) if a.len() == b.len() && a.keys().eq(b.keys()) => {
                Some(a.iter().map(|(k, v)| (k.clone(), v.join(&b[k]))).collect())
            }
            _ => None,
        };
        // A callable with no captured roots can still retain its argument or
        // invoke it twice. Only rely on a contract shared by both alternatives.
        let call = match (&self.call, &other.call) {
            (Some(a), Some(b)) if Rc::ptr_eq(a, b) => Some(a.clone()),
            _ => None,
        };
        Self { roots, parts, call }
    }

    /// Fold several values with [`Val::join`].
    pub(crate) fn join_all<'a>(vals: impl IntoIterator<Item = &'a Val>) -> Self {
        let mut out: Option<Val> = None;
        for v in vals {
            out = Some(match out {
                None => v.clone(),
                Some(o) => o.join(v),
            });
        }
        out.unwrap_or_default()
    }

    /// The same roots, each reached through `label` first; shape and contract kept.
    pub(crate) fn via(&self, label: &str) -> Self {
        let mut v = self.clone();
        for p in v.roots.values_mut() {
            *p = step(label, p);
        }
        v
    }

    /// The same roots without shape or contract.
    pub(crate) fn opaque(&self) -> Self {
        Self { roots: self.roots.clone(), parts: None, call: None }
    }

    /// A field or position: precise when the shape is known, else everything.
    pub(crate) fn project(&self, key: &str, label: &str) -> Self {
        match self.parts.as_ref().and_then(|p| p.get(key)) {
            Some(v) => v.clone(),
            None => self.opaque().via(label),
        }
    }

    /// The root ids, for comparing summaries between iterations.
    pub(crate) fn shape_key(&self) -> String {
        let mut s = String::new();
        self.write_key(&mut s);
        s
    }

    fn write_key(&self, s: &mut String) {
        use std::fmt::Write;
        let _ = write!(s, "{:?}", self.roots.keys().map(|r| r.0).collect::<Vec<_>>());
        if let Some(parts) = &self.parts {
            s.push('{');
            for (k, v) in parts {
                s.push_str(k);
                s.push(':');
                v.write_key(s);
                s.push(',');
            }
            s.push('}');
        }
        if let Some(c) = &self.call {
            s.push_str("fn(");
            let _ = write!(s, "{:?}", c.params.iter().map(|r| r.0).collect::<Vec<_>>());
            c.ret.write_key(s);
            let _ =
                write!(s, "{:?}{:?})", c.keeps.iter().map(|k| k.0).collect::<Vec<_>>(), c.multi);
        }
    }

    /// The same value without `drop` (escapes already reported).
    pub(crate) fn without(&self, drop: &BTreeSet<RootId>) -> Self {
        if drop.is_empty() {
            return self.clone();
        }
        Self {
            roots: self
                .roots
                .iter()
                .filter(|(r, _)| !drop.contains(r))
                .map(|(r, p)| (*r, p.clone()))
                .collect(),
            parts: self
                .parts
                .as_ref()
                .map(|p| p.iter().map(|(k, v)| (k.clone(), v.without(drop))).collect()),
            call: self
                .call
                .as_ref()
                .map(|c| Rc::new(Callable { ret: c.ret.without(drop), ..(**c).clone() })),
        }
    }

    /// Replace roots by values (arguments for parameters), keeping paths readable.
    pub(crate) fn substitute(&self, map: &BTreeMap<RootId, Val>) -> Self {
        if map.is_empty() {
            return self.clone();
        }
        let mut roots = BTreeMap::new();
        for (r, p) in &self.roots {
            match map.get(r) {
                Some(v) => {
                    for (r2, p2) in &v.roots {
                        roots.entry(*r2).or_insert_with(|| {
                            let mut joined: Vec<String> = p.iter().cloned().collect();
                            joined.extend(p2.iter().cloned());
                            Rc::new(joined)
                        });
                    }
                }
                None => {
                    roots.entry(*r).or_insert_with(|| p.clone());
                }
            }
        }
        let parts = self
            .parts
            .as_ref()
            .map(|parts| parts.iter().map(|(k, v)| (k.clone(), v.substitute(map))).collect());
        let call = self.call.as_ref().map(|c| {
            Rc::new(Callable {
                params: c.params.clone(),
                ret: c.ret.substitute(map),
                keeps: c.keeps.clone(),
                multi: c.multi.clone(),
            })
        });
        Self { roots, parts, call }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Path {
        Rc::new(vec![s.to_owned()])
    }

    #[test]
    fn projecting_a_known_field_drops_the_other_fields_roots() {
        let reader = Val::root(RootId(1), p("captures db"));
        let parts = BTreeMap::from([("count".to_owned(), Val::owned()), ("reader".into(), reader)]);
        let bundle = Val::composite(parts, |k| format!("field {k}"));
        assert!(bundle.roots.contains_key(&RootId(1)));
        assert!(bundle.project("count", "field count").roots.is_empty());
        assert_eq!(bundle.roots[&RootId(1)].as_slice(), ["field reader", "captures db"]);
    }

    #[test]
    fn a_join_keeps_both_roots_and_drops_a_disagreeing_shape() {
        let a = Val::root(RootId(1), p("a"));
        let b = Val::composite(BTreeMap::from([("x".into(), Val::root(RootId(2), p("b")))]), |k| {
            k.to_owned()
        });
        let j = a.join(&b);
        assert_eq!(j.roots.keys().copied().collect::<Vec<_>>(), [RootId(1), RootId(2)]);
        assert!(j.parts.is_none());
        // Unknown shape: a projection keeps every root.
        assert_eq!(j.project("x", "field x").roots.len(), 2);
    }

    #[test]
    fn substitution_replaces_parameters_by_arguments() {
        let ret = Val::root(RootId(7), p("returns x"));
        let arg = Val::root(RootId(3), p("c"));
        let out = ret.substitute(&BTreeMap::from([(RootId(7), arg)]));
        assert_eq!(out.roots[&RootId(3)].as_slice(), ["returns x", "c"]);
    }
}
