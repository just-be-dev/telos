//! Infer interface positions across declaration signatures before resolving types.
//! A bare requirement remains a row unless another use fixes its kind.
use super::*;
use telos_syntax::ast::{Alternative, Requires, TypeBody};

type Slot = (String, usize);

#[derive(Default)]
pub(super) struct Kinds {
    interfaces: HashSet<Slot>,
    pub(super) parameters: HashSet<Span>,
}

#[derive(Default)]
struct Uses {
    // A use can be a value, a row, or the argument of another constructor.
    // Only the last propagates an interface constraint.
    links: Vec<(Slot, Option<Slot>, Span)>,
    rows: Vec<(Slot, Span)>,
    bare: Vec<(Slot, Span)>,
}

struct Scan<'a> {
    owner: &'a str,
    params: &'a [Ident],
    uses: &'a mut Uses,
}

impl Scan<'_> {
    fn slot(&self, id: &Ident) -> Option<Slot> {
        self.params.iter().position(|p| p.name == id.name).map(|i| (self.owner.to_owned(), i))
    }

    fn args(&mut self, name: &str, args: &[Type]) {
        for (i, t) in args.iter().enumerate() {
            self.ty(t, Some((name.to_owned(), i)));
        }
    }

    fn row(&mut self, id: &Ident) {
        if let Some(s) = self.slot(id) {
            self.uses.rows.push((s, id.span));
        }
    }

    fn requires(&mut self, r: Option<&Requires>) {
        let Some(r) = r else { return };
        for id in &r.spreads {
            self.row(id);
        }
        for (i, id) in r.effects.iter().flatten().enumerate() {
            if let Some(s) = self.slot(id) {
                self.uses.bare.push((s, id.span));
            }
            if let Some(args) = r.args.get(i) {
                self.args(&id.name, args);
            }
        }
    }

    fn ty(&mut self, t: &Type, position: Option<Slot>) {
        match &t.kind {
            TypeKind::Name { name, args } => {
                if let Some(s) = self.slot(name) {
                    self.uses.links.push((s, position, name.span));
                }
                self.args(&name.name, args);
            }
            TypeKind::Tuple(ts) | TypeKind::Union(ts) => {
                for t in ts {
                    self.ty(t, None);
                }
            }
            TypeKind::Record { fields, rest } => {
                for f in fields {
                    self.ty(&f.ty, None);
                }
                if let Some(r) = rest {
                    self.row(r);
                }
            }
            TypeKind::Fn { params, ret, requires } => {
                for p in params {
                    self.ty(p, None);
                }
                if let Some(t) = ret {
                    self.ty(t, None);
                }
                self.requires(requires.as_ref());
            }
            TypeKind::Full { payload, rows } => {
                self.ty(payload, None);
                for r in rows {
                    self.row(r);
                }
            }
            TypeKind::Spread(r) => self.row(r),
            TypeKind::Hole => {}
        }
    }
}

impl Checker<'_> {
    pub(super) fn infer_kinds(&mut self) {
        let mut uses = Uses::default();
        let mut ids = HashMap::new();
        for d in &self.program.decls {
            let params = match d {
                Decl::Fn(x) => &x.type_params,
                Decl::Impl(x) => &x.type_params,
                Decl::Effect(x) => &x.type_params,
                Decl::Type(x) => &x.params,
                _ => continue,
            };
            if params.is_empty() {
                continue;
            }
            let owner = &d.name().name;
            for (i, p) in params.iter().enumerate() {
                ids.insert((owner.clone(), i), p);
            }
            let mut s = Scan { owner, params, uses: &mut uses };
            match d {
                Decl::Fn(x) => {
                    for t in x.params.iter().filter_map(|p| p.ty.as_ref()).chain(x.ret.iter()) {
                        s.ty(t, None);
                    }
                    s.requires(x.requires.as_ref());
                }
                Decl::Impl(x) => {
                    s.args(&x.effect.name, &x.effect_args);
                    for t in x.params.iter().filter_map(|p| p.ty.as_ref()) {
                        s.ty(t, None);
                    }
                    s.requires(x.requires.as_ref());
                }
                Decl::Effect(x) => {
                    for c in &x.cases {
                        for t in c.params.iter().map(|p| &p.ty).chain(c.answer.iter()) {
                            s.ty(t, None);
                        }
                    }
                    for i in &x.includes {
                        s.args(&i.name.name, &i.args);
                    }
                }
                Decl::Type(x) => match &x.body {
                    TypeBody::Alias(t) => s.ty(t, None),
                    TypeBody::Union(alts) => {
                        for a in alts {
                            match a {
                                Alternative::Ctor { fields, .. } => {
                                    for f in fields {
                                        s.ty(&f.ty, None);
                                    }
                                }
                                Alternative::Spread(t) => s.ty(t, None),
                            }
                        }
                    }
                },
                _ => {}
            }
        }
        // Follow reverse edges once, including cyclic and forward references.
        let mut dependents: HashMap<&Slot, Vec<&Slot>> = HashMap::new();
        for (slot, target, _) in &uses.links {
            if let Some(target) = target {
                dependents.entry(target).or_default().push(slot);
            }
        }
        let mut interfaces = HashSet::new();
        let mut work = vec![("Effect".to_owned(), 0)];
        for d in &self.program.decls {
            if let Decl::Impl(i) = d
                && i.row
                    .as_ref()
                    .is_some_and(|r| matches!(r.member, telos_syntax::ast::RowMember::Operation(_)))
            {
                work.push((i.effect.name.clone(), 0));
            }
        }
        while let Some(key) = work.pop() {
            if let Some(next) = dependents.remove(&key) {
                work.extend(next.into_iter().cloned());
            }
            interfaces.insert(key);
        }
        let mut values = HashSet::new();
        for (slot, target, at) in &uses.links {
            if target.as_ref().is_some_and(|x| interfaces.contains(x)) {
                continue;
            }
            values.insert(slot.clone());
            if interfaces.contains(slot) {
                self.error(
                    codes::UNKNOWN_TYPE,
                    format!(
                        "{} is an effect parameter and cannot be used as a value type",
                        ids[slot].name
                    ),
                    *at,
                );
            }
        }
        for (slot, at) in &uses.rows {
            if interfaces.contains(slot) {
                self.error(
                    codes::REQUIREMENTS,
                    format!("{} is one effect and cannot be spread as a row", ids[slot].name),
                    *at,
                );
            }
        }
        for (slot, at) in uses.rows.iter().chain(&uses.bare) {
            if values.contains(slot) {
                self.error(
                    codes::REQUIREMENTS,
                    format!(
                        "{} is a value type and cannot be used as a requirement",
                        ids[slot].name
                    ),
                    *at,
                );
            }
        }
        for slot in &interfaces {
            if let Some(p) = ids.get(slot) {
                self.kinds.parameters.insert(p.span);
            }
        }
        self.kinds.interfaces = interfaces;
    }

    pub(super) fn resolve_args(&mut self, name: &str, args: &[Type]) -> Vec<Ty> {
        args.iter()
            .enumerate()
            .map(|(i, t)| {
                if self.kinds.interfaces.contains(&(name.to_owned(), i)) {
                    self.interface_arg(t)
                } else {
                    self.resolve(t)
                }
            })
            .collect()
    }

    pub(super) fn interface_arg(&mut self, t: &Type) -> Ty {
        // The expected interface kind disambiguates {} from an empty record.
        if matches!(&t.kind, TypeKind::Record { fields, rest: None } if fields.is_empty()) {
            return Ty::Interface("#empty_effect".into(), vec![]);
        }
        if let TypeKind::Name { name, args } = &t.kind {
            let n = &name.name;
            if args.is_empty() {
                if let Some(p) = self.decl_params.get(n) {
                    return p.clone();
                }
                if let Some((_, p)) = self.type_params.iter().find(|(k, _)| k == n) {
                    return p.clone();
                }
            }
            if let Some(Global::Effect(d)) = self.decls.get(n)
                && args.len() == d.type_params.len()
            {
                return Ty::Interface(n.clone(), self.resolve_args(n, args));
            }
        }
        self.error(codes::UNKNOWN_TYPE, "Expected an effect with all its type arguments", t.span);
        Ty::Unknown
    }
}
