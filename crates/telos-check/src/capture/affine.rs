//! Affine use along control-flow paths (§7, §6.4.2 "Multiplicity").
//!
//! A one-shot continuation, and a parameter being summarized, may be consumed once:
//! called, passed on, returned or stored. A let alias, a record holding it or a
//! closure capturing it does not consume it; using the alias, the record or calling
//! the closure does. Mutually exclusive branches may each consume it (§12.4 "Resume
//! once on each of two mutually exclusive branches"); after a join where only some
//! paths consumed it, a further use is a use after a possible move (§12.4 "Merge a
//! consumed path and a live path, then resume unconditionally").

use std::collections::BTreeMap;

use telos_core::Span;

use super::value::RootId;

/// How a root has been used on the paths reaching a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    /// Consumed on every path, first at this span.
    Used(Span),
    /// Consumed on some paths, at this span.
    Maybe(Span),
}

/// The affine state at a program point.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct State {
    /// Roots consumed so far; absent roots are live.
    pub(crate) uses: BTreeMap<RootId, Use>,
    /// No path reaches this point (after `return`, `break` or `continue`).
    pub(crate) diverged: bool,
}

/// What a second use conflicts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Conflict {
    /// Consumed on every path reaching the use.
    Twice(Span),
    /// Consumed on some path reaching the use.
    Possibly(Span),
}

impl State {
    /// Consume `root` at `at`; report an earlier use.
    pub(crate) fn consume(&mut self, root: RootId, at: Span) -> Option<Conflict> {
        if self.diverged {
            return None;
        }
        match self.uses.insert(root, Use::Used(at)) {
            None => None,
            Some(Use::Used(first)) => {
                self.uses.insert(root, Use::Used(first));
                Some(Conflict::Twice(first))
            }
            Some(Use::Maybe(first)) => Some(Conflict::Possibly(first)),
        }
    }

    /// The state after either `self` or `other` (a branch join). Diverged states
    /// contribute nothing.
    pub(crate) fn join(&self, other: &Self) -> Self {
        if self.diverged {
            return other.clone();
        }
        if other.diverged {
            return self.clone();
        }
        let mut uses = BTreeMap::new();
        for (r, u) in &self.uses {
            let joined = match (u, other.uses.get(r)) {
                (Use::Used(s), Some(Use::Used(_))) => Use::Used(*s),
                (Use::Used(s) | Use::Maybe(s), _) => Use::Maybe(*s),
            };
            uses.insert(*r, joined);
        }
        for (r, u) in &other.uses {
            if !self.uses.contains_key(r) {
                let (Use::Used(s) | Use::Maybe(s)) = u;
                uses.insert(*r, Use::Maybe(*s));
            }
        }
        Self { uses, diverged: false }
    }

    /// A state no path reaches.
    pub(crate) fn unreachable() -> Self {
        Self { uses: BTreeMap::new(), diverged: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(n: u32) -> Span {
        Span { start: n, end: n + 1 }
    }

    #[test]
    fn a_second_use_on_one_path_conflicts() {
        let mut s = State::default();
        assert_eq!(s.consume(RootId(0), at(1)), None);
        assert_eq!(s.consume(RootId(0), at(2)), Some(Conflict::Twice(at(1))));
    }

    #[test]
    fn exclusive_branches_may_each_use_once() {
        let mut a = State::default();
        let mut b = State::default();
        a.consume(RootId(0), at(1));
        b.consume(RootId(0), at(2));
        let mut j = a.join(&b);
        assert_eq!(j.uses[&RootId(0)], Use::Used(at(1)));
        assert_eq!(j.consume(RootId(0), at(3)), Some(Conflict::Twice(at(1))));
    }

    #[test]
    fn a_use_after_a_join_with_a_live_path_is_a_possible_reuse() {
        let mut a = State::default();
        a.consume(RootId(0), at(1));
        let mut j = a.join(&State::default());
        assert_eq!(j.consume(RootId(0), at(5)), Some(Conflict::Possibly(at(1))));
    }

    #[test]
    fn diverged_branches_do_not_join() {
        let mut a = State::default();
        a.consume(RootId(0), at(1));
        let j = State::unreachable().join(&a);
        assert_eq!(j.uses[&RootId(0)], Use::Used(at(1)));
    }
}
