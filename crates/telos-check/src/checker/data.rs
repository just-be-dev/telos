//! Data (§2.3): `type` declarations (transparent aliases and tagged unions), union
//! constructors, records, and absence (`T?`, `expr?`, `?.`, `??`).
//!
//! A union is nominal by name in [`Ty::Union`]; its alternatives, spreads expanded, live
//! in [`Store::unions`](crate::types::Store) and are instantiated on demand, so a
//! recursive union guarded by a constructor never expands infinitely. Aliases are
//! expanded where they are written; a cycle made only of aliases or spreads is rejected
//! (§2.3.5).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use telos_core::Span;
use telos_ir::FixedInt;
use telos_syntax::ast::{
    Alternative, Expr, ExprKind, FieldType, Ident, Pattern, PatternKind, RecordEntry, Selector,
    Type, TypeBody, TypeDecl, TypeKind,
};

use super::{Checker, CtorInfo, CtorKind, CtorSig};
use crate::codes;
use crate::report::{Insertion, Target as ReportTarget, Wrap};
use crate::types::{Alt, Ty, UnionDef};

/// Where `expr?` sends absence: the lexical return target's shape (§2.3.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Absence {
    /// Infer the return type from all exits of this function or closure.
    Infer,
    /// The target cannot be absent: `?` is rejected.
    #[default]
    Unavailable,
    /// The target returns `T?`: absence is `None`.
    Option,
    /// The target returns `Result<T?, E>`: absence is `Ok(None)`.
    ResultOption,
}

/// The coverage family of a union's constructors: the union matched against.
pub(super) fn union_family(name: &str) -> String {
    format!("union {name}")
}

impl Checker<'_> {
    // --- declarations -----------------------------------------------------------------------------

    /// Collect `type` declarations, then expand every union's spreads and resolve every
    /// alias once, so cycles and unknown names are reported at the declaration.
    pub(super) fn declare_types(&mut self) {
        let program = self.program;
        for decl in &program.decls {
            let telos_syntax::ast::Decl::Type(t) = decl else { continue };
            let name = t.name.name.as_str();
            // `type Option<T> = | Some(T) | None` restates the built-in (§2.3).
            if matches!(name, "Option" | "Result") {
                continue;
            }
            if self.types.contains_key(name) || is_builtin_type(name) {
                let message = format!("Duplicate type declaration {name}");
                self.error(codes::DUPLICATE_DECLARATION, message, t.name.span);
                continue;
            }
            self.types.insert(name.to_owned(), t);
        }
        let decls: Vec<&TypeDecl> = self.types.values().copied().collect();
        for decl in decls {
            match &decl.body {
                TypeBody::Union(_) => {
                    self.union_def(decl, &mut Vec::new());
                }
                TypeBody::Alias(_) => {
                    let args: Vec<Type> = Vec::new();
                    if decl.params.is_empty() {
                        self.at_site(decl.span, |c| c.resolve_declared(decl, &args, decl.span));
                    } else {
                        // A generic alias is checked with its parameters as placeholders.
                        let params =
                            decl.params.iter().map(|p| (p.name.clone(), self.store.fresh()));
                        let params: HashMap<String, Ty> = params.collect();
                        let saved = std::mem::replace(&mut self.decl_params, params);
                        self.expanding.push(decl.name.name.clone());
                        if let TypeBody::Alias(body) = &decl.body {
                            self.at_site(decl.span, |c| c.resolve(body));
                        }
                        self.expanding.pop();
                        self.decl_params = saved;
                    }
                }
            }
        }
    }

    /// The alternatives of union `decl`, computed once; `visiting` holds the unions
    /// whose spreads are being expanded, to reject a cycle of spreads.
    fn union_def(&mut self, decl: &TypeDecl, visiting: &mut Vec<String>) -> Option<UnionDef> {
        let name = decl.name.name.clone();
        if let Some(def) = self.store.unions.get(&name) {
            return Some(def.clone());
        }
        if visiting.contains(&name) {
            let message = format!("Union {name} expands to itself through spreads only (§2.3.5)");
            self.error(codes::TYPE_DECLARATION, message, decl.span);
            return None;
        }
        let TypeBody::Union(alternatives) = &decl.body else { return None };
        visiting.push(name.clone());
        let mut params = Vec::new();
        let mut scope = HashMap::new();
        for p in &decl.params {
            let v = self.store.fresh();
            if let Ty::Var(id) = v {
                params.push(id);
            }
            scope.insert(p.name.clone(), v);
        }
        let saved = std::mem::replace(&mut self.decl_params, scope);
        let mut alts: Vec<Alt> = Vec::new();
        let mut failed = false;
        for alt in alternatives {
            match alt {
                Alternative::Ctor { name: ctor, fields, .. } => {
                    let fields = self
                        .at_site(decl.span, |c| fields.iter().map(|f| c.resolve(&f.ty)).collect());
                    self.add_alt(
                        &mut alts,
                        Alt { owner: name.clone(), name: ctor.name.clone(), fields },
                        decl,
                    );
                }
                Alternative::Spread(ty) => {
                    let Some(spread) = self.spread(ty, decl, visiting) else {
                        failed = true;
                        continue;
                    };
                    for alt in spread {
                        self.add_alt(&mut alts, alt, decl);
                    }
                }
            }
        }
        if let Some((_, depth)) = name.split_once("#row")
            && let Ok(depth) = depth.parse::<usize>()
        {
            alts.sort_by(|a, b| a.name.cmp(&b.name));
            alts = alts.into_iter().skip(depth).collect();
        }
        self.decl_params = saved;
        visiting.pop();
        if failed {
            return None;
        }
        let def = UnionDef { params, alts };
        Rc::make_mut(&mut self.store.unions).insert(name, def.clone());
        Some(def)
    }

    /// The instantiated alternatives a spread `..U<X>` contributes.
    fn spread(
        &mut self,
        ty: &Type,
        decl: &TypeDecl,
        visiting: &mut Vec<String>,
    ) -> Option<Vec<Alt>> {
        let TypeKind::Name { name, args } = &ty.kind else {
            self.error(codes::TYPE_DECLARATION, "Only a union can be spread into a union", ty.span);
            return None;
        };
        let Some(target) = self.types.get(&name.name).copied() else {
            let message = if self.decl_params.contains_key(&name.name) {
                format!("Spreading the variant row {} is not supported yet", name.name)
            } else {
                format!("Unknown union {}", name.name)
            };
            self.error(codes::TYPE_DECLARATION, message, ty.span);
            return None;
        };
        if !matches!(target.body, TypeBody::Union(_)) {
            let message = format!("{} is not a union and cannot be spread", name.name);
            self.error(codes::TYPE_DECLARATION, message, ty.span);
            return None;
        }
        if target.params.len() != args.len() {
            let message = format!("{} takes {} type argument(s)", name.name, target.params.len());
            self.error(codes::UNKNOWN_TYPE, message, decl.span);
            return None;
        }
        let args: Vec<Ty> = self.at_site(decl.span, |c| c.resolve_args(&name.name, args));
        self.union_def(target, visiting)?;
        Some(self.store.instantiate_alternatives(&name.name, &args))
    }

    /// Add `alt` to a union under construction: the same identity twice is one case.
    fn add_alt(&mut self, alts: &mut Vec<Alt>, alt: Alt, decl: &TypeDecl) {
        if let Some(existing) = alts.iter().find(|a| a.owner == alt.owner && a.name == alt.name) {
            let same = existing.fields.len() == alt.fields.len()
                && existing
                    .fields
                    .iter()
                    .zip(&alt.fields)
                    .all(|(a, b)| self.store.format(a) == self.store.format(b));
            if !same {
                let message = format!(
                    "{} includes {} twice with different payloads",
                    decl.name.name, alt.name
                );
                self.error(codes::TYPE_DECLARATION, message, decl.span);
            }
            return;
        }
        if alts.iter().any(|a| a.name == alt.name) {
            let message =
                format!("{} includes two constructors named {}", decl.name.name, alt.name);
            self.error(codes::TYPE_DECLARATION, message, decl.span);
            return;
        }
        alts.push(alt);
    }

    /// Register the constructors each union declares for patterns, in declaration order.
    pub(super) fn declare_ctors(&mut self) {
        let program = self.program;
        for decl in &program.decls {
            let telos_syntax::ast::Decl::Type(t) = decl else { continue };
            let TypeBody::Union(alternatives) = &t.body else { continue };
            if !self.types.get(&t.name.name).is_some_and(|d| std::ptr::eq(*d, t)) {
                continue;
            }
            for alt in alternatives {
                let Alternative::Ctor { name, fields, .. } = alt else { continue };
                let info = CtorInfo { family: union_family(&t.name.name), arity: fields.len() };
                let kind = CtorKind::Union { owner: t.name.name.clone(), name: name.name.clone() };
                self.base.push((name.name.clone(), CtorSig { info, kind }));
            }
        }
    }

    /// The declared unions with a constructor named `name`.
    fn owners_of(&self, name: &str) -> Vec<String> {
        self.base
            .iter()
            .filter(|(n, _)| n == name)
            .filter_map(|(_, s)| match &s.kind {
                CtorKind::Union { owner, .. } => Some(owner.clone()),
                _ => None,
            })
            .collect()
    }

    // --- type annotations ---------------------------------------------------------------------------

    /// A declared type name: an alias expands, a union names itself.
    pub(super) fn resolve_declared(&mut self, decl: &TypeDecl, args: &[Type], span: Span) -> Ty {
        let name = decl.name.name.as_str();
        if decl.params.len() != args.len() {
            let message = format!("{name} takes {} type argument(s)", decl.params.len());
            self.error(codes::UNKNOWN_TYPE, message, span);
            return Ty::Unknown;
        }
        let args = self.resolve_args(name, args);
        match &decl.body {
            TypeBody::Union(_) => Ty::Union(name.to_owned(), args),
            TypeBody::Alias(body) => {
                if self.expanding.iter().any(|n| n == name) {
                    let message = format!("Type {name} is defined in terms of itself (§2.3.5)");
                    self.error(codes::TYPE_DECLARATION, message, span);
                    return Ty::Unknown;
                }
                let scope: HashMap<String, Ty> =
                    decl.params.iter().map(|p| p.name.clone()).zip(args).collect();
                let saved = std::mem::replace(&mut self.decl_params, scope);
                self.expanding.push(name.to_owned());
                let t = self.resolve(body);
                self.expanding.pop();
                self.decl_params = saved;
                t
            }
        }
    }

    /// `{ name: T, ..R }`.
    pub(super) fn resolve_record(
        &mut self,
        fields: &[FieldType],
        rest: Option<&Ident>,
        span: Span,
    ) -> Ty {
        let mut out = BTreeMap::new();
        for f in fields {
            let t = self.resolve(&f.ty);
            if out.insert(f.name.name.clone(), t).is_some() {
                let at = self.type_at(span);
                self.error(codes::RECORD, format!("Field {} is written twice", f.name.name), at);
            }
        }
        let rest = rest.map(|r| {
            let t = self
                .decl_params
                .get(&r.name)
                .cloned()
                .or_else(|| {
                    self.type_params.iter().find(|(n, _)| n == &r.name).map(|(_, v)| v.clone())
                })
                .unwrap_or_else(|| self.store.fresh());
            Box::new(t)
        });
        Ty::Record(out, rest)
    }

    // --- constructors -------------------------------------------------------------------------------

    /// The value of the union constructor `name` (or `owner.name`), freshly
    /// instantiated: a function to the union, or the union itself without payload.
    pub(super) fn union_ctor(&mut self, owner: Option<&str>, name: &str, span: Span) -> Option<Ty> {
        let owner = match owner {
            Some(o) => o.to_owned(),
            None => {
                let owners = self.owners_of(name);
                match owners.as_slice() {
                    [] => return None,
                    [only] => only.clone(),
                    _ => {
                        let message = format!(
                            "{name} is declared by {}; write {}.{name} (§2.3.3)",
                            owners.join(" and "),
                            owners[0]
                        );
                        self.error(codes::TYPE_DECLARATION, message, span);
                        return Some(Ty::Unknown);
                    }
                }
            }
        };
        let (fields, result) = self.instantiate_ctor(&owner, name)?;
        Some(if fields.is_empty() { result } else { self.store.pure_fn(fields, result) })
    }

    /// Fresh field types of `owner`'s constructor `name` and the union type.
    pub(super) fn instantiate_ctor(&mut self, owner: &str, name: &str) -> Option<(Vec<Ty>, Ty)> {
        let def = self.store.unions.get(owner)?.clone();
        let args: Vec<Ty> = def.params.iter().map(|_| self.store.fresh()).collect();
        let alt = self
            .store
            .instantiate_alternatives(owner, &args)
            .into_iter()
            .find(|a| a.name == name)?;
        Some((alt.fields, Ty::Union(owner.to_owned(), args)))
    }

    /// `Union.Ctor`: a qualified constructor, if `object` names a union no value hides.
    pub(super) fn qualified_ctor(&mut self, object: &Expr, name: &str, at: Span) -> Option<Ty> {
        let ExprKind::Var(owner) = &object.kind else { return None };
        if self.scope.lookup(owner).is_some()
            || self.globals.contains_key(owner)
            || self.decls.contains_key(owner)
        {
            return None;
        }
        let decl = self.types.get(owner).copied()?;
        if !matches!(decl.body, TypeBody::Union(_)) {
            return None;
        }
        let found = self.union_ctor(Some(owner), name, at);
        if found.is_none() {
            self.error(codes::UNKNOWN_NAME, format!("{owner} has no constructor {name}"), at);
            return Some(Ty::Unknown);
        }
        found
    }

    /// A union constructor pattern against `ty`: the matched union decides which
    /// identity a short name means and instantiates its payload.
    pub(super) fn union_pattern_fields(
        &mut self,
        p: &Pattern,
        name: &str,
        ty: &Ty,
    ) -> Option<Vec<Ty>> {
        if let Ty::Union(union, args) = self.store.prune(ty) {
            let alts = self.store.instantiate_alternatives(&union, &args);
            let Some(alt) = alts.into_iter().find(|a| a.name == name) else {
                let message = format!("{name} is not a case of {}", self.fmt(ty));
                self.error(codes::PATTERN, message, p.span);
                return None;
            };
            return Some(alt.fields);
        }
        let owners = self.owners_of(name);
        let [owner] = owners.as_slice() else {
            let message = format!(
                "{name} is declared by {}; the matched type must say which (§2.3.3)",
                owners.join(" and ")
            );
            self.error(codes::TYPE_DECLARATION, message, p.span);
            return None;
        };
        let (fields, result) = self.instantiate_ctor(&owner.clone(), name)?;
        let context = format!("Pattern {} cannot match", super::coverage::format_pattern(p));
        self.unify(codes::PATTERN, p.span, &context, ty, &result).then_some(fields)
    }

    /// Give the constructors of every union in `columns` that union's family, in its
    /// order, so coverage compares against the matched union's alternatives (§2.3.4).
    pub(super) fn union_families(&self, columns: &[Ty], out: &mut super::coverage::Constructors) {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<Ty> = columns.to_vec();
        while let Some(t) = stack.pop() {
            match self.store.prune(&t) {
                Ty::Union(name, args) => {
                    if !seen.insert(name.clone()) {
                        continue;
                    }
                    let alts = self.store.alternatives(&name, &args);
                    out.retain(|(n, _)| !alts.iter().any(|a| &a.name == n));
                    for alt in alts {
                        let info =
                            CtorInfo { family: union_family(&name), arity: alt.fields.len() };
                        stack.extend(alt.fields.iter().cloned());
                        out.push((alt.name, info));
                    }
                }
                Ty::Tuple(items) => stack.extend(items),
                Ty::Option(item) => stack.push(*item),
                Ty::Result(ok, _) => stack.push(*ok),
                Ty::Record(fields, _) => stack.extend(fields.into_values()),
                _ => {}
            }
        }
    }

    // --- absence ------------------------------------------------------------------------------------

    /// What `expr?` does in a function declared to return `d`.
    pub(super) fn absence_target(&self, d: &Ty) -> Absence {
        match self.store.prune(d) {
            Ty::Option(_) => Absence::Option,
            Ty::Result(ok, _) if matches!(self.store.prune(&ok), Ty::Option(_)) => {
                Absence::ResultOption
            }
            _ => Absence::Unavailable,
        }
    }

    /// The payload type of an option operand, or `None` after reporting.
    fn option_payload(&mut self, t: &Ty, what: &str, at: Span) -> Option<Ty> {
        match self.store.prune(t) {
            Ty::Option(item) => Some(*item),
            Ty::Never | Ty::Unknown => None,
            Ty::Var(_) => {
                let item = self.store.fresh();
                self.unify(codes::TYPE_MISMATCH, at, "", t, &Ty::option(item.clone()));
                Some(item)
            }
            Ty::Result(..) => {
                let message = format!(
                    "{what} expects an option, got {}; use ! to propagate a Result's error (§8.2)",
                    self.fmt(t)
                );
                self.error(codes::ABSENCE, message, at);
                None
            }
            other => {
                let message = format!("{what} expects an option, got {}", self.fmt(&other));
                self.error(codes::ABSENCE, message, at);
                None
            }
        }
    }

    /// `operand?` (§2.3.1), the expression spanning `span`. For a `Result<T?, E>`
    /// target the `None` it returns is completed to `Ok(None)`, recorded as an
    /// insertion at `span`.
    pub(super) fn absent(&mut self, operand: &Expr, span: Span, at: Span) -> Ty {
        let t = self.expr(operand);
        let payload = self.option_payload(&t, "?", at);
        let target = self.transfer_boundary().map_or(Absence::Unavailable, |b| b.absence);
        if target == Absence::Unavailable {
            self.error(
                codes::ABSENCE,
                "? exits with absence, but the enclosing function's return type cannot be absent; declare T? or Result<T?, E> (§2.3.1)",
                at,
            );
        }
        if target == Absence::ResultOption {
            self.insertions.push(Insertion { span, wrap: Wrap::Ok, target: ReportTarget::Absence });
        } else if target == Absence::Infer {
            self.transfer_boundary().expect("inferred return boundary").absence_sites.push(span);
        }
        match payload {
            Some(p) => p,
            None if matches!(self.store.prune(&t), Ty::Never) => Ty::Never,
            None => Ty::Unknown,
        }
    }

    /// `object?.name`: `None` locally on absence, else the field, wrapped in `Some`
    /// unless it is optional itself.
    pub(super) fn optional_member(&mut self, object: &Expr, name: &str, at: Span) -> Ty {
        let t = self.expr(object);
        let Some(item) = self.option_payload(&t, "?.", at) else { return Ty::Unknown };
        let field = self.field(&item, name, at);
        match self.store.prune(&field) {
            Ty::Option(_) | Ty::Unknown => field,
            _ => Ty::option(field),
        }
    }

    /// `value ?? fallback`.
    pub(super) fn coalesce(&mut self, value: &Expr, fallback: &Expr, at: Span) -> Ty {
        let t = self.expr(value);
        let item = self.option_payload(&t, "??", at);
        self.context = item.as_ref().and_then(|t| self.literal_context(t));
        let f = self.expr(fallback);
        let Some(item) = item else { return Ty::Unknown };
        match self.store.join(&item, &f) {
            Ok(j) => j,
            Err(m) => {
                self.check(codes::TYPE_MISMATCH, at, "The fallback of ??", Err(m));
                Ty::Unknown
            }
        }
    }

    // --- records ------------------------------------------------------------------------------------

    /// Field `name` of a value of type `t`; an unknown record gains the field.
    pub(super) fn field(&mut self, t: &Ty, name: &str, at: Span) -> Ty {
        match self.store.prune(t) {
            t @ (Ty::Never | Ty::Unknown) => t,
            Ty::Var(_) => {
                let f = self.store.fresh();
                let rest = self.store.fresh();
                let shape = Ty::Record(
                    BTreeMap::from([(name.to_owned(), f.clone())]),
                    Some(Box::new(rest)),
                );
                self.unify(codes::TYPE_MISMATCH, at, "", t, &shape);
                f
            }
            r @ Ty::Record(..) => {
                let Some((fields, rest)) = self.store.record_view(&r) else { return Ty::Unknown };
                if let Some(f) = fields.get(name) {
                    return f.clone();
                }
                if rest.is_some() {
                    let f = self.store.fresh();
                    let tail = self.store.fresh();
                    let shape = Ty::Record(
                        BTreeMap::from([(name.to_owned(), f.clone())]),
                        Some(Box::new(tail)),
                    );
                    self.unify(codes::RECORD, at, "", &r, &shape);
                    return f;
                }
                let message = format!("{} has no field {name}", self.fmt(&r));
                self.error(codes::RECORD, message, at);
                Ty::Unknown
            }
            other => {
                let message = format!("Cannot read .{name} from {}", self.fmt(&other));
                self.error(codes::NOT_CALLABLE, message, at);
                Ty::Unknown
            }
        }
    }

    /// `{ name: e, ..r }`: entries in source order; a later explicit field replaces a
    /// spread field, spreads must be disjoint and cannot overwrite an explicit field.
    pub(super) fn record(&mut self, entries: &[RecordEntry], at: Span, hint: Option<Ty>) -> Ty {
        let mut fields: BTreeMap<String, Ty> = BTreeMap::new();
        let mut explicit: BTreeSet<String> = BTreeSet::new();
        let mut spread_fields: BTreeSet<String> = BTreeSet::new();
        let mut spreads = 0usize;
        let mut rest: Option<Ty> = None;
        let mut never = false;
        for entry in entries {
            match entry {
                RecordEntry::Field { name, value } => {
                    if let Some(Ty::Record(fields, _)) = hint.as_ref().map(|t| self.payload(t)) {
                        self.context = fields.get(&name.name).cloned();
                    }
                    let t = self.expr(value);
                    never |= matches!(self.store.prune(&t), Ty::Never);
                    if !explicit.insert(name.name.clone()) {
                        let message = format!("Field {} is written twice", name.name);
                        self.error(codes::RECORD, message, name.span);
                    }
                    fields.insert(name.name.clone(), t);
                }
                RecordEntry::Spread(e) => {
                    let t = self.expr(e);
                    never |= matches!(self.store.prune(&t), Ty::Never);
                    if matches!(self.store.prune(&t), Ty::Var(_)) {
                        let r = self.store.fresh();
                        self.unify(
                            codes::TYPE_MISMATCH,
                            e.anchor(),
                            "",
                            &t,
                            &Ty::Record(BTreeMap::new(), Some(Box::new(r))),
                        );
                    }
                    let Some((more, open)) = self.store.record_view(&t) else {
                        if !matches!(self.store.prune(&t), Ty::Never | Ty::Unknown) {
                            let message =
                                format!("Only a record can be spread, got {}", self.fmt(&t));
                            self.error(codes::RECORD, message, e.anchor());
                        }
                        continue;
                    };
                    spreads += 1;
                    if spreads > 1 && (open.is_some() || rest.is_some()) {
                        self.error(
                            codes::RECORD,
                            "The fields of these spreads are not known to be disjoint (§2.3.2)",
                            e.anchor(),
                        );
                    }
                    for (k, v) in more {
                        if explicit.contains(&k) {
                            let message = format!(
                                "A spread cannot overwrite the explicit field {k} (§2.3.2)"
                            );
                            self.error(codes::RECORD, message, e.anchor());
                            continue;
                        }
                        if !spread_fields.insert(k.clone()) {
                            let message = format!("Field {k} comes from two spreads (§2.3.2)");
                            self.error(codes::RECORD, message, e.anchor());
                        }
                        fields.insert(k, v);
                    }
                    if open.is_some() {
                        rest = open;
                    }
                }
            }
        }
        let _ = at;
        if never {
            return Ty::Never;
        }
        Ty::Record(fields, rest.map(Box::new))
    }

    /// A record pattern against `ty`: its named fields, and the record of the others.
    pub(super) fn record_pattern(
        &mut self,
        p: &Pattern,
        fields: &[telos_syntax::ast::FieldPattern],
        rest: Option<&Ident>,
        ty: &Ty,
        bound: &mut Vec<(String, Ty)>,
    ) -> bool {
        let mut named = BTreeMap::new();
        for f in fields {
            if named.insert(f.name.name.clone(), self.store.fresh()).is_some() {
                let message = format!("Field {} is named twice in one pattern", f.name.name);
                self.error(codes::PATTERN, message, p.span);
                return false;
            }
        }
        let tail = self.store.fresh();
        let shape = Ty::Record(named.clone(), Some(Box::new(tail.clone())));
        let context = format!("Pattern {} cannot match", super::coverage::format_pattern(p));
        if !self.unify(codes::PATTERN, p.span, &context, ty, &shape) {
            return false;
        }
        let mut ok = true;
        for f in fields {
            let t = named[&f.name.name].clone();
            match &f.pattern {
                Some(sub) => ok &= self.pattern_into(sub, &t, bound),
                None => bound.push((f.name.name.clone(), t)),
            }
        }
        if let Some(rest) = rest {
            bound.push((rest.name.clone(), Ty::Record(BTreeMap::new(), Some(Box::new(tail)))));
        }
        ok
    }

    // --- statements ---------------------------------------------------------------------------------

    /// Single-pattern bindings share the completion clause coverage check.
    /// Check the pattern first so inferred tuple and constructor types are known.
    fn bind_irrefutable(&mut self, pattern: &Pattern, ty: &Ty, span: Span, place: &str) {
        if self.check_binders(std::slice::from_ref(pattern), span) && self.pattern(pattern, ty) {
            self.irrefutable(pattern, ty, place);
        }
    }

    pub(super) fn let_pattern(&mut self, pattern: &Pattern, init: &Expr, span: Span) -> Ty {
        let t = self.expr(init);
        self.bind_irrefutable(pattern, &t, span, "A binding pattern");
        if matches!(self.store.prune(&t), Ty::Never) { Ty::Never } else { Ty::Unit }
    }

    pub(super) fn loop_binder(&mut self, binder: &Pattern, item: Ty) {
        match &binder.kind {
            PatternKind::Wild => {}
            PatternKind::Bind(name) => self.scope.define(&name.name, item, false),
            _ => self.bind_irrefutable(binder, &item, binder.span, "A for loop pattern"),
        }
    }

    /// The type a value assigned to `root` at `path` must have, as far as it is known,
    /// to type its integer literals (§2.3.9).
    fn place_type(&self, root: &Ident, path: &[Selector]) -> Option<Ty> {
        let mut t = self.store.prune(&self.scope.lookup(&root.name)?.ty);
        for step in path {
            t = match (step, &t) {
                (Selector::Field(name), Ty::Record(..)) => {
                    self.store.record_view(&t)?.0.get(&name.name)?.clone()
                }
                (Selector::Index { .. }, Ty::List(item)) => (**item).clone(),
                _ => return None,
            };
            t = self.store.prune(&t);
        }
        self.literal_context(&t)
    }

    /// `root.a[i].b = value` (§5.3, §5.3.1): replace a field or element of the value
    /// in the `mut` binding `root`. Indices are checked before the value, in source
    /// order, as they run.
    pub(super) fn set_field(
        &mut self,
        root: &Ident,
        path: &[Selector],
        value: &Expr,
        span: Span,
    ) -> Ty {
        let mut never = false;
        for selector in path {
            if let Selector::Index { index, .. } = selector {
                let i = self.expr(index);
                never |= matches!(self.store.prune(&i), Ty::Never);
                self.flow(codes::TYPE_MISMATCH, index.anchor(), "Index", &i, &Ty::Int);
            }
        }
        self.context = self.place_type(root, path);
        let t = self.expr(value);
        never |= matches!(self.store.prune(&t), Ty::Never);
        let Some(cell) = self.scope.lookup(&root.name).cloned() else {
            let global =
                self.globals.contains_key(&root.name) || self.decls.contains_key(&root.name);
            if global {
                let message = format!("Cannot assign to immutable binding {}", root.name);
                self.error(codes::IMMUTABLE_ASSIGN, message, span);
            } else {
                self.error(codes::UNKNOWN_NAME, format!("Unknown variable {}", root.name), span);
            }
            return Ty::Unknown;
        };
        if !cell.mutable {
            let message = format!(
                "Cannot update {} of immutable binding {}; declare it with mut (§5.3)",
                if path.iter().all(|s| matches!(s, Selector::Field(_))) {
                    "a field"
                } else {
                    "an element"
                },
                root.name
            );
            self.error(codes::IMMUTABLE_ASSIGN, message, span);
            return Ty::Unknown;
        }
        self.touch(&cell, root.span);
        let mut current = cell.ty.clone();
        let mut place = root.name.clone();
        for step in path {
            match step {
                Selector::Field(name) => {
                    current = self.field(&current, &name.name, name.span);
                    place.push('.');
                    place.push_str(&name.name);
                }
                Selector::Index { open, .. } => {
                    let item = self.store.fresh();
                    let list = Ty::list(item.clone());
                    let context = format!("Indexing {place}");
                    self.flow(codes::TYPE_MISMATCH, *open, &context, &current, &list);
                    current = item;
                    place.push_str("[_]");
                }
            }
        }
        let context = format!("Assignment to {place}");
        self.flow(codes::TYPE_MISMATCH, span, &context, &t, &current);
        if never { Ty::Never } else { Ty::Unit }
    }
}

fn is_builtin_type(name: &str) -> bool {
    matches!(
        name,
        "Int" | "BigInt" | "String" | "Bool" | "Unit" | "Never" | "Range" | "Stepped" | "Scalars"
    ) || FixedInt::named(name).is_some()
}
