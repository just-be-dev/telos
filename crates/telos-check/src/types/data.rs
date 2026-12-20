//! Records and tagged unions (§2.3.2, §2.3.3): row unification of record fields and
//! the widening of one union into another.

use std::collections::{BTreeMap, HashMap};

use super::{Mismatch, Mode, ReqId, Store, Ty, Unify, VarId};

/// One alternative of a tagged union: a constructor identity (the union that declares
/// it and its name) and its payload, instantiated.
#[derive(Clone, Debug)]
pub(crate) struct Alt {
    pub(crate) owner: String,
    pub(crate) name: String,
    pub(crate) fields: Vec<Ty>,
}

/// A union with its spreads expanded. Its parameters are variables that are never
/// bound; [`Store::alternatives`] substitutes the arguments for them.
#[derive(Clone, Debug)]
pub(crate) struct UnionDef {
    pub(crate) params: Vec<VarId>,
    pub(crate) alts: Vec<Alt>,
}

impl Store {
    /// A record type's fields with bound remainders merged in, and its open remainder
    /// (an unbound variable), or `None` when `t` is not a record.
    pub(crate) fn record_view(&self, t: &Ty) -> Option<(BTreeMap<String, Ty>, Option<Ty>)> {
        let Ty::Record(fields, rest) = self.prune(t) else { return None };
        let mut fields = fields;
        let mut rest = rest.map(|r| *r);
        while let Some(r) = rest.take() {
            match self.prune(&r) {
                Ty::Record(more, next) => {
                    for (k, v) in more {
                        fields.entry(k).or_insert(v);
                    }
                    rest = next.map(|n| *n);
                }
                tail => {
                    rest = Some(tail);
                    break;
                }
            }
        }
        Some((fields, rest))
    }

    /// A constructor and its pattern each instantiate the typed requirements
    /// in their payload. For example, Action<A> may contain a closure that
    /// requires Read<A> even when A occurs nowhere in the closure's result.
    pub(crate) fn instantiate_alternatives(&mut self, name: &str, args: &[Ty]) -> Vec<Alt> {
        let Some(def) = self.unions.get(name) else { return Vec::new() };
        if def.params.is_empty() {
            return self.alternatives(name, args);
        }
        let map: HashMap<VarId, Ty> =
            def.params.iter().copied().zip(args.iter().cloned()).collect();
        let mut rows = Vec::new();
        for field in def.alts.iter().flat_map(|a| &a.fields) {
            self.req_rows(field, &mut rows);
        }
        let mut replacements = HashMap::new();
        for q in rows {
            let Some(mut keys) = self.reqs.layout(q).cloned() else { continue };
            for (_, types) in &mut keys {
                for ty in types {
                    *ty = self.subst(ty, &map, &replacements);
                }
            }
            replacements.insert(q, self.reqs.specialize(q, self.level, keys));
        }
        self.alternatives_with(name, args, &replacements)
    }

    /// The alternatives of union `name` instantiated with `args`.
    pub(crate) fn alternatives(&self, name: &str, args: &[Ty]) -> Vec<Alt> {
        self.alternatives_with(name, args, &HashMap::new())
    }

    fn alternatives_with(&self, name: &str, args: &[Ty], rows: &HashMap<ReqId, ReqId>) -> Vec<Alt> {
        let Some(def) = self.unions.get(name) else { return Vec::new() };
        let map: HashMap<VarId, Ty> =
            def.params.iter().copied().zip(args.iter().cloned()).collect();
        def.alts
            .iter()
            .map(|a| Alt {
                owner: a.owner.clone(),
                name: a.name.clone(),
                fields: a.fields.iter().map(|f| self.subst(f, &map, rows)).collect(),
            })
            .collect()
    }

    /// `t` with the variables of `map` replaced.
    fn subst(&self, t: &Ty, map: &HashMap<VarId, Ty>, rows: &HashMap<ReqId, ReqId>) -> Ty {
        match self.prune(t) {
            Ty::Var(v) => map.get(&v).cloned().unwrap_or(Ty::Var(v)),
            Ty::Tuple(items) => Ty::Tuple(items.iter().map(|i| self.subst(i, map, rows)).collect()),
            Ty::Option(item) => Ty::option(self.subst(&item, map, rows)),
            Ty::List(item) => Ty::list(self.subst(&item, map, rows)),
            Ty::Result(ok, row) => Ty::result(self.subst(&ok, map, rows), row),
            Ty::Fn(params, ret, req) => Ty::func(
                params.iter().map(|p| self.subst(p, map, rows)).collect(),
                self.subst(&ret, map, rows),
                rows.get(&req).copied().unwrap_or(req),
            ),
            Ty::Record(fields, rest) => Ty::Record(
                fields.iter().map(|(k, f)| (k.clone(), self.subst(f, map, rows))).collect(),
                rest.map(|r| Box::new(self.subst(&r, map, rows))),
            ),
            Ty::Packed(f) => Ty::Packed(Box::new(self.subst(&f, map, rows))),
            Ty::Request(e, a) => Ty::Request(
                Box::new(self.subst(&e, map, rows)),
                Box::new(self.subst(&a, map, rows)),
            ),
            Ty::Interface(n, args) => {
                Ty::Interface(n, args.iter().map(|a| self.subst(a, map, rows)).collect())
            }
            Ty::Union(name, args) => {
                Ty::Union(name, args.iter().map(|a| self.subst(a, map, rows)).collect())
            }
            other => other,
        }
    }

    /// Records relate field by field; a field one side lacks goes into the other
    /// side's open remainder, or is a mismatch when that side is closed.
    pub(super) fn relate_records(&mut self, a: &Ty, e: &Ty, mode: Mode) -> Unify {
        let (Some((fa, ta)), Some((fe, te))) = (self.record_view(a), self.record_view(e)) else {
            return Err(self.mismatch(a, e));
        };
        for (k, x) in &fa {
            if let Some(y) = fe.get(k) {
                self.relate_in(x, y, mode, a, e)?;
            }
        }
        let only_a: BTreeMap<String, Ty> = fa
            .iter()
            .filter(|(k, _)| !fe.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let only_e: BTreeMap<String, Ty> = fe
            .iter()
            .filter(|(k, _)| !fa.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let missing = |s: &Self, field: &str| {
            Mismatch::shape(format!(
                "field {field} is missing (expected {}, found {})",
                s.format(e),
                s.format(a)
            ))
        };
        let extra = |s: &Self, field: &str| {
            Mismatch::shape(format!(
                "unexpected field {field} (expected {}, found {})",
                s.format(e),
                s.format(a)
            ))
        };
        let var = |t: &Option<Ty>| match t {
            Some(Ty::Var(v)) => Some(*v),
            _ => None,
        };
        match (var(&ta), var(&te)) {
            (None, None) => {
                if let Some(k) = only_e.keys().next() {
                    return Err(missing(self, k));
                }
                if let Some(k) = only_a.keys().next() {
                    return Err(extra(self, k));
                }
                Ok(())
            }
            (None, Some(w)) => {
                if let Some(k) = only_e.keys().next() {
                    return Err(missing(self, k));
                }
                self.bind_var(w, &Ty::Record(only_a, None))
            }
            (Some(v), None) => {
                if let Some(k) = only_a.keys().next() {
                    return Err(extra(self, k));
                }
                self.bind_var(v, &Ty::Record(only_e, None))
            }
            (Some(v), Some(w)) if v == w => {
                if let Some(k) = only_e.keys().next() {
                    return Err(missing(self, k));
                }
                if let Some(k) = only_a.keys().next() {
                    return Err(extra(self, k));
                }
                Ok(())
            }
            (Some(v), Some(w)) if only_e.is_empty() && self.rigid_of(&Ty::Var(v)).is_some() => {
                self.bind_var(w, &Ty::Record(only_a, Some(Box::new(Ty::Var(v)))))
            }
            (Some(v), Some(w)) if only_a.is_empty() && self.rigid_of(&Ty::Var(w)).is_some() => {
                self.bind_var(v, &Ty::Record(only_e, Some(Box::new(Ty::Var(w)))))
            }
            (Some(v), Some(w)) => {
                let rest = self.fresh();
                self.bind_var(v, &Ty::Record(only_e, Some(Box::new(rest.clone()))))?;
                self.bind_var(w, &Ty::Record(only_a, Some(Box::new(rest))))
            }
        }
    }

    /// The same union relates its arguments. Flowing into another union (widening,
    /// §2.3.4) needs every alternative of the source in the target, with the same
    /// identity and payload.
    pub(super) fn relate_unions(&mut self, a: &Ty, e: &Ty, mode: Mode) -> Unify {
        let (Ty::Union(x, xs), Ty::Union(y, ys)) = (self.prune(a), self.prune(e)) else {
            return Err(self.mismatch(a, e));
        };
        if x == y {
            for (p, q) in xs.iter().zip(&ys) {
                self.relate_in(p, q, Mode::Unify, a, e)?;
            }
            return Ok(());
        }
        if mode == Mode::Unify {
            return Err(self.mismatch(a, e));
        }
        let target = self.instantiate_alternatives(&y, &ys);
        for alt in self.instantiate_alternatives(&x, &xs) {
            let Some(t) = target.iter().find(|t| t.owner == alt.owner && t.name == alt.name) else {
                return Err(Mismatch::shape(format!(
                    "{} is not a case of {} (expected {}, found {})",
                    alt.name,
                    y,
                    self.format(e),
                    self.format(a)
                )));
            };
            for (p, q) in alt.fields.iter().zip(&t.fields) {
                self.relate_in(p, q, Mode::Flow, a, e)?;
            }
        }
        Ok(())
    }

    pub(super) fn write_record(
        &self,
        t: &Ty,
        names: &mut HashMap<VarId, String>,
        out: &mut String,
    ) {
        let Some((fields, rest)) = self.record_view(t) else { return };
        out.push_str("{ ");
        let mut first = true;
        for (k, f) in &fields {
            if !first {
                out.push_str(", ");
            }
            first = false;
            out.push_str(k);
            out.push_str(": ");
            self.write(f, names, out);
        }
        if let Some(rest) = rest {
            if !first {
                out.push_str(", ");
            }
            out.push_str("..");
            self.write(&rest, names, out);
        }
        out.push_str(if fields.is_empty() && first { "}" } else { " }" });
    }
}
