//! Linking a module graph into one [`ast::Program`] (spec §11.5).
//!
//! Every name is resolved in its own module: locals first, then the module's
//! declarations and imports. Each top-level declaration of an ordinary module gets
//! the linked name `name@module-id`; the entry module and the built-in modules (`std/module`)
//! keep plain names, so a host still calls `main` and handles `Module`. `@` cannot occur
//! in source names, so linked names never collide. An alias or re-export maps to
//! the same linked name, which preserves identity. Linking renames and checks
//! visibility; it evaluates nothing.
//!
//! Union constructors, operations, fields and machine states keep their names:
//! they are found through their type, effect or machine, whose linked name differs.

use std::collections::{BTreeMap, HashMap, HashSet};

use telos_core::{Code, Diagnostic, Phase, SourceMap, Span};
use telos_syntax::ast::*;

use crate::graph::ModuleId;
use crate::{DUPLICATE_BINDING, OPAQUE_TYPE, PRIVATE_MEMBER, UNKNOWN_MEMBER, UNKNOWN_NAME};

/// One parsed module, as the graph hands it over.
#[derive(Clone, Debug)]
pub(crate) struct Parsed {
    pub(crate) id: ModuleId,
    pub(crate) module: Module,
    /// The module each import names (a position in the module list).
    pub(crate) imports: Vec<Option<usize>>,
    pub(crate) entry: bool,
    /// A built-in module (`std/module`): its declarations keep plain names.
    pub(crate) builtin: bool,
}

/// A linked program and the sources its spans point into.
#[derive(Clone, Debug)]
pub struct Linked {
    /// The program: every module's declarations, dependencies first, with linked names.
    pub program: Program,
    /// The modules' sources, the entry at base 0: render diagnostics with
    /// [`SourceMap::render`].
    pub sources: SourceMap,
    /// The modules' ids, in the order of their declarations in `program`.
    pub modules: Vec<ModuleId>,
    /// Where each top-level declaration comes from, in the order of `program`: its
    /// linked name, its module, the name that module gives it and its visibility. A
    /// machine's inline effect is listed (before the machine) with the machine's
    /// visibility. Hosts use it to present linked names by module (host contracts).
    pub declarations: Vec<Declaration>,
    /// Each module's id with the span base of its source, in source order.
    bases: Vec<(u32, ModuleId)>,
}

impl Linked {
    /// Render a diagnostic of the linked program (the checker's or the runtime's) as
    /// `origin:line:col: severity[code]: message`, in the module it points into, with
    /// linked names written as their modules spell them: `f` inside its own module,
    /// `util.f` (the id's last segment) elsewhere.
    #[must_use]
    pub fn render(&self, diagnostic: &Diagnostic) -> String {
        let mut d = diagnostic.clone();
        d.message = self.source_names(&d.message, d.span.map(|s| s.start));
        self.sources.render(&d)
    }

    /// `text` with each linked name `name@id` written for a reader in the module at
    /// `offset` (the entry without one).
    #[must_use]
    pub fn source_names(&self, text: &str, offset: Option<u32>) -> String {
        let here = offset
            .and_then(|o| self.bases.iter().rev().find(|(base, _)| *base <= o))
            .or_else(|| self.bases.first())
            .map(|(_, id)| id.as_str());
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('@') {
            let (before, after) = rest.split_at(at);
            let start = before
                .char_indices()
                .rev()
                .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
                .last()
                .map_or(before.len(), |(i, _)| i);
            let after = &after[1..];
            let end = after
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '/'))
                .unwrap_or(after.len());
            let module = &after[..end];
            out.push_str(&before[..start]);
            if start == before.len() || module.is_empty() {
                out.push_str(&before[start..]);
                out.push('@');
            } else {
                let name = &before[start..];
                if Some(module) != here {
                    let qualifier = module.rsplit('/').next().unwrap_or(module);
                    out.push_str(qualifier);
                    out.push('.');
                }
                out.push_str(name);
                rest = &after[end..];
                continue;
            }
            rest = after;
        }
        out.push_str(rest);
        out
    }
}

/// One top-level declaration of a linked program: see [`Linked::declarations`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    /// Its name in the linked program (`name@module-id`, or plain for the entry module
    /// and built-in modules).
    pub linked: String,
    /// The name its module declares.
    pub name: String,
    /// The module that declares it.
    pub module: ModuleId,
    /// The module's role in the graph.
    pub role: Role,
    /// Whether other modules can name it.
    pub visibility: Visibility,
}

/// What a module is to the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The module the host loaded: its declarations are the program's entries.
    Entry,
    /// A module the entry imports, directly or not.
    Import,
    /// A built-in module (`std/module`).
    Builtin,
}

/// A graph that did not link: its diagnostics and the sources they point into.
#[derive(Clone, Debug)]
pub struct Rejected {
    /// The errors, in graph order.
    pub diagnostics: Vec<Diagnostic>,
    /// The sources laid out so far.
    pub sources: SourceMap,
}

// --- bindings -------------------------------------------------------------------------

/// A value-namespace declaration: function, installer, machine, effect, error, error set.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Value {
    linked: String,
}

/// A type declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TypeDef {
    linked: String,
    owner: usize,
    /// `pub opaque`: only `owner` constructs or matches it.
    opaque: bool,
}

/// A union constructor: unrenamed, found through its type.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Ctor {
    name: String,
    ty: String,
}

/// What one name means in one module, per namespace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Binding {
    value: Option<Value>,
    ty: Option<TypeDef>,
    ctor: Option<Ctor>,
    /// A qualifier: the module it names.
    module: Option<usize>,
}

impl Binding {
    fn is_module_only(&self) -> bool {
        self.module.is_some() && self.value.is_none() && self.ty.is_none() && self.ctor.is_none()
    }
}

#[derive(Default)]
struct Names {
    scope: BTreeMap<String, Binding>,
    exports: BTreeMap<String, Binding>,
}

fn error(code: Code, message: String, at: Span) -> Diagnostic {
    Diagnostic::error(Phase::Check, code, message).with_span(at)
}

/// Merge `new` into the binding of `name` in `table`; report a namespace bound twice
/// to different things. Constructors may share a name (`Door.Open`, `Valve.Open`):
/// they keep their plain names, and the checker resolves them through their types.
fn bind(
    table: &mut BTreeMap<String, Binding>,
    name: &str,
    new: Binding,
    at: Span,
    out: &mut Vec<Diagnostic>,
) {
    let old = table.entry(name.to_owned()).or_default();
    let clash = (old.value.is_some() && new.value.is_some() && old.value != new.value)
        || (old.ty.is_some() && new.ty.is_some() && old.ty != new.ty)
        || (old.module.is_some() && new.module.is_some() && old.module != new.module)
        || (old.module.is_some() && new.value.is_some())
        || (old.value.is_some() && new.module.is_some());
    if clash {
        let message = format!("{name} is bound twice in this module");
        out.push(error(DUPLICATE_BINDING, message, at));
        return;
    }
    old.value = old.value.take().or(new.value);
    old.ty = old.ty.take().or(new.ty);
    old.ctor = old.ctor.take().or(new.ctor);
    old.module = old.module.take().or(new.module);
}

/// Link `modules` (entry first, then in source layout order).
pub(crate) fn link(
    mut modules: Vec<Parsed>,
    sources: SourceMap,
    reference: &mut dyn FnMut(Span, &str),
) -> Result<Linked, Rejected> {
    let mut out = Vec::new();
    let renamed = |m: &Parsed, name: &str| {
        if m.entry || m.builtin { name.to_owned() } else { format!("{name}@{}", m.id) }
    };
    let order = postorder(&modules);
    let mut names: Vec<Names> = modules.iter().map(|_| Names::default()).collect();
    // Plain names that only their own module may use: the entry's and built-in modules'
    // declarations and every module's constructors.
    let mut plain: HashMap<String, Vec<usize>> = HashMap::new();
    for &m in &order {
        let parsed = &modules[m];
        let mut table = Names::default();
        for (decl, vis) in parsed.module.program.decls.iter().zip(&parsed.module.visibility) {
            let declare = |name: &Ident,
                           binding: Binding,
                           table: &mut Names,
                           plain: &mut HashMap<String, Vec<usize>>,
                           out: &mut Vec<Diagnostic>| {
                plain.entry(name.name.clone()).or_default().push(m);
                if vis.is_public() {
                    bind(&mut table.exports, &name.name, binding.clone(), name.span, out);
                }
                bind(&mut table.scope, &name.name, binding, name.span, out);
            };
            let value = |name: &Ident| Binding {
                value: Some(Value { linked: renamed(parsed, &name.name) }),
                ..Binding::default()
            };
            match decl {
                Decl::Impl(d) if d.kind == ImplKind::Canonical => {}
                Decl::Type(d) => {
                    let opaque = matches!(vis, Visibility::Opaque { .. });
                    if opaque && !matches!(d.body, TypeBody::Union(_)) {
                        let message = format!(
                            "{} cannot be opaque: only a union type with constructors can be opaque in this implementation",
                            d.name.name
                        );
                        out.push(error(OPAQUE_TYPE, message, d.name.span));
                    }
                    let linked = renamed(parsed, &d.name.name);
                    let ty = TypeDef { linked: linked.clone(), owner: m, opaque };
                    declare(
                        &d.name,
                        Binding { ty: Some(ty), ..Binding::default() },
                        &mut table,
                        &mut plain,
                        &mut out,
                    );
                    if let TypeBody::Union(alternatives) = &d.body {
                        for alt in alternatives {
                            let Alternative::Ctor { name, .. } = alt else { continue };
                            plain.entry(name.name.clone()).or_default().push(m);
                            let ctor = Ctor { name: name.name.clone(), ty: linked.clone() };
                            let binding = Binding { ctor: Some(ctor), ..Binding::default() };
                            if vis.is_public() && !opaque {
                                bind(
                                    &mut table.exports,
                                    &name.name,
                                    binding.clone(),
                                    name.span,
                                    &mut out,
                                );
                            }
                            bind(&mut table.scope, &name.name, binding, name.span, &mut out);
                        }
                    }
                }
                Decl::Machine(d) => {
                    if let Some(inline) = &d.inline_effect {
                        declare(
                            &inline.name,
                            value(&inline.name),
                            &mut table,
                            &mut plain,
                            &mut out,
                        );
                    }
                    declare(&d.name, value(&d.name), &mut table, &mut plain, &mut out);
                }
                _ => declare(decl.name(), value(decl.name()), &mut table, &mut plain, &mut out),
            }
        }
        for (import, target) in parsed.module.imports.iter().zip(&parsed.imports) {
            let Some(target) = *target else { continue };
            let public = import.public.is_some();
            let Some(items) = &import.items else {
                let local =
                    import.alias.as_ref().unwrap_or_else(|| import.path.last().expect("a path"));
                let binding = Binding { module: Some(target), ..Binding::default() };
                if public {
                    bind(&mut table.exports, &local.name, binding.clone(), local.span, &mut out);
                }
                bind(&mut table.scope, &local.name, binding, local.span, &mut out);
                continue;
            };
            for item in items {
                let Some(binding) = member(&names, &modules, target, &item.name, &mut out) else {
                    continue;
                };
                let local = item.local();
                if public {
                    bind(&mut table.exports, &local.name, binding.clone(), local.span, &mut out);
                }
                bind(&mut table.scope, &local.name, binding, local.span, &mut out);
            }
        }
        names[m] = table;
    }
    let ids: Vec<ModuleId> = modules.iter().map(|m| m.id.clone()).collect();
    let bases = sources.iter().map(|(base, _)| base).zip(ids.iter().cloned()).collect();
    let mut decls = Vec::new();
    let mut declarations = Vec::new();
    for &m in &order {
        let parsed = &mut modules[m];
        let role = if parsed.entry {
            Role::Entry
        } else if parsed.builtin {
            Role::Builtin
        } else {
            Role::Import
        };
        for (decl, vis) in parsed.module.program.decls.iter().zip(&parsed.module.visibility) {
            let mut add = |name: &Ident| {
                declarations.push(Declaration {
                    // Canonical names already contain a graph-wide source offset.
                    // Match Renamer::decl so structural templates retain their owner.
                    linked: if matches!(decl, Decl::Impl(i) if i.kind == ImplKind::Canonical) {
                        name.name.clone()
                    } else {
                        renamed(parsed, &name.name)
                    },
                    name: name.name.clone(),
                    module: parsed.id.clone(),
                    role,
                    visibility: *vis,
                });
            };
            if let Decl::Machine(d) = decl
                && let Some(inline) = &d.inline_effect
            {
                add(&inline.name);
            }
            add(decl.name());
        }
        let mut renamer = Renamer {
            reference,
            me: m,
            rename_decls: !(parsed.entry || parsed.builtin),
            names: &names,
            ids: &ids,
            plain: &plain,
            locals: Vec::new(),
            type_params: Vec::new(),
            out: &mut out,
        };
        for decl in &mut parsed.module.program.decls {
            renamer.decl(decl);
        }
        // An exported effect exposes every included operation. Do not
        // let a private interface become public through a structural catalog.
        for (decl, vis) in parsed.module.program.decls.iter().zip(&parsed.module.visibility) {
            if vis.is_public()
                && let Decl::Effect(effect) = decl
            {
                for inc in &effect.includes {
                    if let Some(parent) = declarations.iter().find(|d| d.linked == inc.name.name)
                        && !parent.visibility.is_public()
                    {
                        out.push(error(
                            PRIVATE_MEMBER,
                            format!(
                                "Public effect {} includes private effect {}",
                                effect.name.name, parent.name
                            ),
                            inc.span,
                        ));
                    }
                }
            }
        }
        // A path can cross several transparent aliases before reaching an
        // opaque or private declaration. Check each hop after renaming.
        let aliases = decls
            .iter()
            .chain(&parsed.module.program.decls)
            .filter_map(|d| match d {
                Decl::Type(t) if matches!(t.body, TypeBody::Alias(_)) => Some(t.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let aliases = aliases.iter().map(|t| (t.name.name.as_str(), t)).collect::<HashMap<_, _>>();
        let hidden = declarations
            .iter()
            .filter(|d| {
                d.module != parsed.id
                    && (!d.visibility.is_public()
                        || matches!(d.visibility, Visibility::Opaque { .. }))
            })
            .map(|d| d.linked.as_str())
            .collect::<HashSet<_>>();
        telos_syntax::library::visit_expressions(&mut parsed.module.program, &mut |expr| {
            let ExprKind::Member { object, .. } = &expr.kind else { return };
            let (head, args) = match &object.kind {
                ExprKind::TypePath(t, _) => match &t.kind {
                    TypeKind::Name { name, args } => (name.name.as_str(), args.as_slice()),
                    _ => return,
                },
                ExprKind::Var(n) if aliases.contains_key(n.as_str()) => (n.as_str(), &[][..]),
                _ => return,
            };
            constructor_path(head, args, &aliases, |n| {
                if hidden.contains(n) {
                    out.push(error(
                        OPAQUE_TYPE,
                        format!("{n} is opaque or private outside its defining module"),
                        object.span,
                    ));
                }
            });
        });
        decls.append(&mut parsed.module.program.decls);
    }
    if !out.is_empty() {
        return Err(Rejected { diagnostics: out, sources });
    }
    // Structural matching must respect the same abstraction boundary as
    // spelling an imported constructor. Keep this information through linking.
    for decl in &mut decls {
        let Decl::Impl(i) = decl else { continue };
        let Some(row) = &mut i.row else { continue };
        let Some(owner) = declarations.iter().find(|d| d.linked == i.name.name) else { continue };
        for d in &declarations {
            if d.module != owner.module
                // The entry can instantiate imported defaults on its own
                // local families. Imported representations stay hidden.
                && ((!d.visibility.is_public() && d.role != Role::Entry)
                    || matches!(d.visibility, Visibility::Opaque { .. }))
            {
                row.hidden.insert(d.linked.clone());
            }
        }
    }
    let modules = order.iter().map(|m| ids[*m].clone()).collect();
    Ok(Linked { program: Program { decls }, sources, modules, declarations, bases })
}

/// The modules in dependency order: each after everything it imports.
fn postorder(modules: &[Parsed]) -> Vec<usize> {
    let mut done = vec![false; modules.len()];
    let mut order = Vec::with_capacity(modules.len());
    for root in 0..modules.len() {
        if done[root] {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
        done[root] = true;
        while let Some(&mut (node, ref mut next)) = stack.last_mut() {
            if let Some(target) = modules[node].imports.get(*next) {
                *next += 1;
                if let Some(t) = *target
                    && !done[t]
                {
                    done[t] = true;
                    stack.push((t, 0));
                }
            } else {
                order.push(node);
                stack.pop();
            }
        }
    }
    order
}

/// The public member `name` of module `m`, or a diagnostic.
fn member(
    names: &[Names],
    modules: &[Parsed],
    m: usize,
    name: &Ident,
    out: &mut Vec<Diagnostic>,
) -> Option<Binding> {
    if let Some(b) = names[m].exports.get(&name.name) {
        return Some(b.clone());
    }
    let id = &modules[m].id;
    let (code, message) = if names[m].scope.contains_key(&name.name) {
        (PRIVATE_MEMBER, format!("{} is private to module {id}", name.name))
    } else {
        (UNKNOWN_MEMBER, format!("module {id} has no member {}", name.name))
    };
    out.push(error(code, message, name.span));
    None
}

// --- renaming -------------------------------------------------------------------------

/// The static meaning of a `q.x.y` expression.
enum Path {
    /// Not a module path (a local, a value's field, any other expression).
    Not,
    /// A path whose error is reported.
    Failed,
    /// What it names.
    Found(Binding),
}

struct Renamer<'a> {
    reference: &'a mut dyn FnMut(Span, &str),
    me: usize,
    rename_decls: bool,
    names: &'a [Names],
    ids: &'a [ModuleId],
    plain: &'a HashMap<String, Vec<usize>>,
    locals: Vec<HashSet<String>>,
    type_params: Vec<HashSet<String>>,
    out: &'a mut Vec<Diagnostic>,
}

impl Renamer<'_> {
    fn error(&mut self, code: Code, message: String, at: Span) {
        self.out.push(error(code, message, at));
    }

    fn id(&self) -> &ModuleId {
        &self.ids[self.me]
    }

    // --- scopes ---

    fn push(&mut self) {
        self.locals.push(HashSet::new());
    }

    fn pop(&mut self) {
        self.locals.pop();
    }

    fn local(&mut self, name: &str) {
        if let Some(frame) = self.locals.last_mut() {
            frame.insert(name.to_owned());
        }
    }

    fn is_local(&self, name: &str) -> bool {
        self.locals.iter().any(|f| f.contains(name))
    }

    fn is_type_param(&self, name: &str) -> bool {
        self.type_params.iter().any(|f| f.contains(name))
    }

    fn binding(&self, name: &str) -> Option<Binding> {
        self.names[self.me].scope.get(name).cloned()
    }

    fn member(&mut self, m: usize, name: &Ident) -> Option<Binding> {
        if let Some(b) = self.names[m].exports.get(&name.name) {
            return Some(b.clone());
        }
        let id = &self.ids[m];
        let (code, message) = if self.names[m].scope.contains_key(&name.name) {
            (PRIVATE_MEMBER, format!("{} is private to module {id}", name.name))
        } else {
            (UNKNOWN_MEMBER, format!("module {id} has no member {}", name.name))
        };
        self.error(code, message, name.span);
        None
    }

    /// A name neither local nor bound here: fine unless another module declares it
    /// (then it needs an import); otherwise the checker reports it or finds it in the
    /// prelude.
    fn free(&mut self, name: &str, at: Span) {
        if let Some(owners) = self.plain.get(name)
            && !owners.contains(&self.me)
        {
            let owner = &self.ids[owners[0]];
            let message = format!(
                "{name} is not declared or imported in module {} (it is declared in {owner})",
                self.id()
            );
            self.error(UNKNOWN_NAME, message, at);
        }
    }

    fn rename_decl(&self, name: &mut Ident) {
        if self.rename_decls {
            name.name = format!("{}@{}", name.name, self.id());
        }
    }

    /// The opaque type `t` is used to construct or match outside its module.
    fn opaque_use(&mut self, t: &TypeDef, name: &str, at: Span) -> bool {
        if t.opaque && t.owner != self.me {
            let message = format!(
                "{name} is opaque: only module {} constructs or matches it",
                self.ids[t.owner]
            );
            self.error(OPAQUE_TYPE, message, at);
            return true;
        }
        false
    }

    /// `q.r.Name` as the parser spells a qualified name in types and patterns.
    fn dotted(&mut self, ident: &Ident) -> Option<Binding> {
        let mut segments = ident.name.split('.');
        let first = segments.next().unwrap_or_default();
        let at = ident.span;
        let Some(mut binding) = self.binding(first).filter(|_| !self.is_local(first)) else {
            let message = format!("{first} is not a module imported in module {}", self.id());
            self.error(UNKNOWN_NAME, message, at);
            return None;
        };
        for segment in segments {
            let Some(m) = binding.module.filter(|_| binding.is_module_only()) else {
                self.error(UNKNOWN_NAME, format!("{first} is not a module"), at);
                return None;
            };
            binding = self.member(m, &Ident { name: segment.to_owned(), span: at })?;
        }
        Some(binding)
    }

    // --- declarations ---

    fn decl(&mut self, decl: &mut Decl) {
        match decl {
            Decl::Fn(d) => {
                self.rename_decl(&mut d.name);
                self.fn_decl(d);
            }
            Decl::Impl(d) => {
                if d.kind != ImplKind::Canonical {
                    self.rename_decl(&mut d.name);
                }
                self.impl_decl(d);
            }
            Decl::Effect(d) => {
                self.rename_decl(&mut d.name);
                self.effect_decl(d);
            }
            Decl::Error(d) => {
                self.rename_decl(&mut d.name);
                self.push();
                self.params(&mut d.fields);
                self.pop();
            }
            Decl::ErrorSet(d) => {
                self.rename_decl(&mut d.name);
                for member in &mut d.members {
                    self.value_name(&mut member.name);
                }
            }
            Decl::Type(d) => {
                self.rename_decl(&mut d.name);
                self.type_params.push(d.params.iter().map(|p| p.name.clone()).collect());
                match &mut d.body {
                    TypeBody::Alias(t) => self.ty(t),
                    TypeBody::Union(alternatives) => {
                        for alt in alternatives {
                            match alt {
                                Alternative::Ctor { fields, .. } => {
                                    fields.iter_mut().for_each(|f| self.ty(&mut f.ty));
                                }
                                Alternative::Spread(t) => self.ty(t),
                            }
                        }
                    }
                }
                self.type_params.pop();
            }
            Decl::Machine(d) => {
                self.rename_decl(&mut d.name);
                self.machine(d);
            }
        }
    }

    fn fn_decl(&mut self, d: &mut FnDecl) {
        self.type_params.push(d.type_params.iter().map(|p| p.name.clone()).collect());
        self.push();
        self.params(&mut d.params);
        if let Some(t) = &mut d.ret {
            self.ty(t);
        }
        self.requires(d.requires.as_mut());
        self.block(&mut d.body);
        self.pop();
        self.type_params.pop();
    }

    fn effect_decl(&mut self, d: &mut EffectDecl) {
        self.type_params.push(d.type_params.iter().map(|p| p.name.clone()).collect());
        for case in &mut d.cases {
            for p in &mut case.params {
                self.ty(&mut p.ty);
            }
            if let Some(t) = &mut case.answer {
                self.ty(t);
            }
        }
        for include in &mut d.includes {
            self.value_name(&mut include.name);
            include.args.iter_mut().for_each(|t| self.ty(t));
        }
        self.type_params.pop();
    }

    fn impl_decl(&mut self, d: &mut ImplDecl) {
        let alias = d.row.as_ref().and_then(|r| r.alias.as_ref());
        self.type_params.push(d.type_params.iter().chain(alias).map(|p| p.name.clone()).collect());
        self.value_name(&mut d.effect);
        d.effect_args.iter_mut().for_each(|t| self.ty(t));
        self.push();
        if let Some(a) = alias {
            self.local(&a.name);
        }
        self.params(&mut d.params);
        self.requires(d.requires.as_mut());
        // `..base` spreads a parameter or a local; `..Effect` an effect, possibly
        // imported or qualified (§6.1.2).
        for spread in &mut d.spreads {
            if spread.name.contains('.') || !self.is_local(&spread.name) {
                self.value_name(spread);
            }
        }
        self.stmts(&mut d.init);
        for clause in &mut d.clauses {
            self.push();
            clause.patterns.iter_mut().for_each(|p| self.pattern(p));
            if let Some(resume) = &clause.resume {
                self.local(&resume.name);
            }
            self.expr(&mut clause.body);
            self.pop();
        }
        if let Some(c) = &mut d.completion {
            self.push();
            self.pattern(&mut c.pattern);
            self.expr(&mut c.body);
            self.pop();
        }
        self.pop();
        self.type_params.pop();
    }

    fn machine(&mut self, d: &mut MachineDecl) {
        if let Some(inline) = &mut d.inline_effect {
            self.rename_decl(&mut inline.name);
            self.effect_decl(inline);
        }
        self.value_name(&mut d.effect);
        self.push();
        self.params(&mut d.params);
        self.requires(d.requires.as_mut());
        match &mut d.state {
            MachineState::Cases(cases) => {
                for case in cases {
                    self.local(&case.name.name);
                    for f in &mut case.fields {
                        if let Some(t) = &mut f.ty {
                            self.ty(t);
                        }
                    }
                }
            }
            MachineState::Type(t) => self.ty(t),
        }
        self.stmts(&mut d.init);
        self.expr(&mut d.initial);
        for clause in &mut d.clauses {
            self.push();
            self.pattern(&mut clause.state);
            clause.patterns.iter_mut().for_each(|p| self.pattern(p));
            self.expr(&mut clause.body);
            self.pop();
        }
        self.pop();
    }

    /// Bind parameters in the current frame after resolving their types.
    fn params(&mut self, params: &mut [Param]) {
        for p in params.iter_mut() {
            if let Some(t) = &mut p.ty {
                self.ty(t);
            }
        }
        for p in params.iter() {
            self.local(&p.name.name);
        }
    }

    fn requires(&mut self, requires: Option<&mut Requires>) {
        let Some(r) = requires else { return };
        if let Some(effects) = &mut r.effects {
            for e in effects {
                self.value_name(e);
            }
        }
        for args in &mut r.args {
            args.iter_mut().for_each(|t| self.ty(t));
        }
    }

    /// An effect, error or error-set name (also written in type position).
    fn value_name(&mut self, name: &mut Ident) {
        if name.name.contains('.') {
            if let Some(b) = self.dotted(name) {
                match (b.value, b.ty) {
                    (Some(v), _) => {
                        (self.reference)(name.span, &v.linked);
                        name.name = v.linked;
                    }
                    (None, Some(t)) => name.name = t.linked,
                    (None, None) => {
                        let message = format!("{} is not an effect, error or type", name.name);
                        self.error(UNKNOWN_NAME, message, name.span);
                    }
                }
            }
            return;
        }
        if self.is_type_param(&name.name) {
            return;
        }
        match self.binding(&name.name) {
            Some(Binding { value: Some(v), .. }) => {
                (self.reference)(name.span, &v.linked);
                name.name = v.linked;
            }
            Some(Binding { ty: Some(t), .. }) => name.name = t.linked,
            Some(b) if b.is_module_only() => {
                let message = format!("{} is a module, not an effect or type", name.name);
                self.error(UNKNOWN_NAME, message, name.span);
            }
            _ => self.free(&name.name, name.span),
        }
    }

    // --- types ---

    fn ty(&mut self, t: &mut Type) {
        match &mut t.kind {
            TypeKind::Name { name, args } => {
                args.iter_mut().for_each(|t| self.ty(t));
                self.value_name(name);
            }
            TypeKind::Tuple(items) | TypeKind::Union(items) => {
                items.iter_mut().for_each(|t| self.ty(t));
            }
            TypeKind::Hole => {}
            TypeKind::Record { fields, .. } => fields.iter_mut().for_each(|f| self.ty(&mut f.ty)),
            TypeKind::Fn { params, ret, requires } => {
                params.iter_mut().for_each(|t| self.ty(t));
                if let Some(r) = ret {
                    self.ty(r);
                }
                self.requires(requires.as_mut());
            }
            // A row variable unless the module binds the name (an error set).
            TypeKind::Spread(name) => {
                if name.name.contains('.')
                    || (!self.is_type_param(&name.name) && self.binding(&name.name).is_some())
                {
                    self.value_name(name);
                }
            }
            TypeKind::Full { payload, .. } => self.ty(payload),
        }
    }

    // --- patterns ---

    fn pattern(&mut self, p: &mut Pattern) {
        match &mut p.kind {
            PatternKind::Wild | PatternKind::Lit(_) | PatternKind::Range { .. } => {}
            PatternKind::Bind(name) => self.local(name.name.trim_start_matches("..")),
            PatternKind::Tuple(items) | PatternKind::Or(items) => {
                items.iter_mut().for_each(|p| self.pattern(p));
            }
            PatternKind::Ctor { name, args } => {
                if let Some(k) = name.label() {
                    self.local(k);
                } else {
                    self.ctor_name(name);
                }
                args.iter_mut().for_each(|p| self.pattern(p));
            }
            PatternKind::Request { effect, args, .. } => {
                self.qualifier_name(effect);
                args.iter_mut().for_each(|p| self.pattern(p));
            }
            PatternKind::Alias { pattern, name, .. } => {
                self.pattern(pattern);
                self.local(&name.name);
            }
            PatternKind::Record { fields, rest } => {
                for f in fields {
                    match &mut f.pattern {
                        Some(p) => self.pattern(p),
                        None => self.local(&f.name.name),
                    }
                }
                if let Some(rest) = rest {
                    self.local(&rest.name);
                }
            }
        }
    }

    /// A constructor or error in a pattern.
    fn ctor_name(&mut self, name: &mut Ident) {
        let binding = if name.name.contains('.') {
            match self.dotted(name) {
                Some(b) => b,
                None => return,
            }
        } else if self.is_local(&name.name) {
            return;
        } else {
            match self.binding(&name.name) {
                Some(b) => b,
                None => return self.free(&name.name, name.span),
            }
        };
        if let Some(c) = binding.ctor {
            name.name = c.name;
        } else if let Some(v) = binding.value {
            name.name = v.linked;
        } else if let Some(t) = binding.ty {
            if !self.opaque_use(&t, &name.name, name.span) {
                let message = format!("{} is a type, not a constructor", name.name);
                self.error(UNKNOWN_NAME, message, name.span);
            }
        } else {
            let message = format!("{} is a module, not a constructor", name.name);
            self.error(UNKNOWN_NAME, message, name.span);
        }
    }

    /// The effect or union before `.Op` / `.Ctor` in a pattern.
    fn qualifier_name(&mut self, name: &mut Ident) {
        let binding = if name.name.contains('.') {
            match self.dotted(name) {
                Some(b) => b,
                None => return,
            }
        } else if self.is_local(&name.name) || self.is_type_param(&name.name) {
            return;
        } else {
            match self.binding(&name.name) {
                Some(b) => b,
                None => return self.free(&name.name, name.span),
            }
        };
        if let Some(v) = binding.value {
            name.name = v.linked;
        } else if let Some(t) = binding.ty {
            self.opaque_use(&t, &name.name, name.span);
            name.name = t.linked;
        } else if let Some(c) = binding.ctor {
            name.name = c.name;
        } else {
            let message = format!("{} is a module: name one of its members", name.name);
            self.error(UNKNOWN_NAME, message, name.span);
        }
    }

    // --- statements and expressions ---

    fn block(&mut self, b: &mut Block) {
        self.push();
        self.stmts(&mut b.stmts);
        self.pop();
    }

    fn stmts(&mut self, stmts: &mut [Stmt]) {
        for s in stmts {
            match &mut s.kind {
                StmtKind::Let { name, ty, init, .. } => {
                    if let Some(t) = ty {
                        self.ty(t);
                    }
                    self.expr(init);
                    self.local(&name.name);
                }
                StmtKind::Assign { value, .. } => self.expr(value),
                StmtKind::Expr(e) => self.expr(e),
                StmtKind::LetPattern { pattern, init } => {
                    self.expr(init);
                    self.pattern(pattern);
                }
                StmtKind::SetField { path, value, .. } => {
                    for selector in path {
                        if let Selector::Index { index, .. } = selector {
                            self.expr(index);
                        }
                    }
                    self.expr(value);
                }
            }
        }
    }

    fn arms(&mut self, arms: &mut [MatchArm]) {
        for arm in arms {
            self.push();
            self.pattern(&mut arm.pattern);
            if let Some(g) = &mut arm.guard {
                self.expr(g);
            }
            self.expr(&mut arm.body);
            self.pop();
        }
    }

    /// What `e` names if it is a path of module qualifiers.
    fn path(&mut self, e: &Expr) -> Path {
        match &e.kind {
            ExprKind::Var(n) if !self.is_local(n) => match self.binding(n) {
                Some(b) => Path::Found(b),
                None => Path::Not,
            },
            ExprKind::Member { object, name } => match self.path(object) {
                Path::Found(b) if b.is_module_only() => {
                    let m = b.module.expect("a module");
                    match self.member(m, name) {
                        Some(b) => Path::Found(b),
                        None => Path::Failed,
                    }
                }
                Path::Failed => Path::Failed,
                _ => Path::Not,
            },
            _ => Path::Not,
        }
    }

    /// `e` (a variable or a member path) names `b`: rewrite it as a variable.
    fn as_value(&mut self, e: &mut Expr, b: Binding, written: &str) {
        let at = e.span;
        let name = if let Some(v) = b.value {
            (self.reference)(e.anchor(), &v.linked);
            v.linked
        } else if let Some(c) = b.ctor {
            c.name
        } else if let Some(t) = b.ty {
            if self.opaque_use(&t, written, at) {
                return;
            }
            t.linked
        } else {
            let message = format!("{written} is a module, not a value: name one of its members");
            self.error(UNKNOWN_NAME, message, at);
            return;
        };
        e.kind = ExprKind::Var(name);
    }

    fn expr(&mut self, e: &mut Expr) {
        match &mut e.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Evidence(_)
            | ExprKind::Continue => {}
            ExprKind::TypePath(t, _) => self.ty(t),
            ExprKind::Incoming { effect, .. } => self.value_name(effect),
            ExprKind::Var(name) => {
                if self.is_local(name) {
                    return;
                }
                let written = name.clone();
                match self.binding(&written) {
                    Some(b) => self.as_value(e, b, &written),
                    None => self.free(&written, e.span),
                }
            }
            ExprKind::Member { object, name } => match self.path(object) {
                Path::Failed => {}
                Path::Not => self.expr(object),
                Path::Found(b) if b.is_module_only() => {
                    let m = b.module.expect("a module");
                    let written = name.name.clone();
                    if let Some(b) = self.member(m, name) {
                        self.as_value(e, b, &written);
                    }
                }
                Path::Found(b) => {
                    // `Effect.Op`, `Union.Ctor`, `Error.field`: rename the qualifier.
                    let linked = if let Some(v) = b.value {
                        (self.reference)(object.anchor(), &v.linked);
                        v.linked
                    } else if let Some(t) = b.ty {
                        self.opaque_use(&t, &t.linked, object.span);
                        t.linked
                    } else if let Some(c) = b.ctor {
                        c.name
                    } else {
                        return;
                    };
                    object.kind = ExprKind::Var(linked);
                }
            },
            ExprKind::Interp(parts) => {
                for p in parts {
                    if let InterpPart::Expr(e) = p {
                        self.expr(e);
                    }
                }
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Provision(items) => {
                items.iter_mut().for_each(|e| self.expr(e));
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::Lambda(l) => {
                self.push();
                self.params(&mut l.params);
                if let Some(t) = &mut l.ret {
                    self.ty(t);
                }
                self.requires(l.requires.as_mut());
                self.block(&mut l.body);
                self.pop();
            }
            ExprKind::If(i) => self.if_(i),
            ExprKind::Negate(e)
            | ExprKind::Request(e, _)
            | ExprKind::Propagate { operand: e, .. }
            | ExprKind::Forward { operand: e, .. }
            | ExprKind::Absent { operand: e, .. }
            | ExprKind::OptionalMember { object: e, .. } => self.expr(e),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Catch { operand, arms, .. } => {
                self.expr(operand);
                self.arms(arms);
            }
            ExprKind::CausedBy { error, cause, .. } => {
                self.expr(error);
                self.expr(cause);
            }
            ExprKind::Call { callee, args, .. } => {
                self.expr(callee);
                for a in args {
                    if let Arg::Expr(e) = a {
                        self.expr(e);
                    }
                }
            }
            ExprKind::Index { object, index, .. } => {
                self.expr(object);
                self.expr(index);
            }
            ExprKind::With(w) => {
                self.expr(&mut w.implementation);
                self.push();
                if let Some(alias) = &w.alias {
                    self.local(&alias.name);
                }
                self.expr(&mut w.body);
                self.pop();
            }
            ExprKind::Impl(d) => self.impl_decl(d),
            ExprKind::Match(m) => {
                self.expr(&mut m.scrutinee);
                self.arms(&mut m.arms);
            }
            ExprKind::Record(entries) => {
                for entry in entries {
                    match entry {
                        RecordEntry::Field { value, .. } => self.expr(value),
                        RecordEntry::Spread(e) => self.expr(e),
                    }
                }
            }
            ExprKind::Coalesce { value, fallback, .. } => {
                self.expr(value);
                self.expr(fallback);
            }
            ExprKind::Loop(l) => {
                self.push();
                match &mut l.kind {
                    LoopKind::Loop => {}
                    LoopKind::While(cond) => self.expr(cond),
                    LoopKind::For { binder, items, .. } => {
                        self.expr(items);
                        self.pattern(binder);
                    }
                }
                self.block(&mut l.body);
                self.pop();
            }
            ExprKind::Break(value) | ExprKind::Return(value) => {
                if let Some(e) = value {
                    self.expr(e);
                }
            }
        }
    }

    fn if_(&mut self, i: &mut If) {
        self.expr(&mut i.cond);
        self.block(&mut i.then);
        match &mut i.otherwise {
            None => {}
            Some(Else::Block(b)) => self.block(b),
            Some(Else::If(i)) => self.if_(i),
        }
    }
}
