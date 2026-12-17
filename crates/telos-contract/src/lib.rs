//! Host contracts: what a host needs to know to call a checked Telos program, as a
//! versioned JSON document. A contract lists the program's entries (parameters,
//! result, the effects the host must grant, the instances of generic effects) and
//! every effect, type and error those entries reach, with the module each comes from.
//! Code generators (Rust, TypeScript, Effect TS) and dynamic inspection read the same
//! document; `telos inspect` prints it and `telos-wasm` answers `contract` with it.
//!
//! Nothing is re-checked here: the contract is read off a verified
//! [`CheckReport`]'s [`Signature`]s and [`Interfaces`](telos_check::interface). The
//! format is described in `docs/host-contract.md`; [`VERSION`] changes whenever a
//! field changes meaning or disappears (adding a field does not change it).

mod json;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use telos_check::interface::{Field, Instance, Interfaces, TypeTerm};
use telos_check::{CheckReport, DeclKind, Signature, Status};
use telos_modules::Linked;
use telos_syntax::ast::Visibility as AstVisibility;

pub use json::Json;

/// The `contract` field of every host contract.
pub const CONTRACT: &str = "telos.host-contract";
/// The format version, the `version` field.
pub const VERSION: u64 = 1;

/// The runtime operation every runtime provides; never a host capability (§5.1).
const HEAP: &str = "Heap";
/// The module named for declarations the implementation provides (the prelude `Wait`,
/// the traversal effects, the `File` library) rather than a module of the program.
pub const BUILTIN_MODULE: &str = "telos";

/// What a module is to the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// The module the host loaded: its functions are the entries.
    Entry,
    /// A module the entry imports, directly or not.
    Import,
    /// A built-in module (`std/...`) or a declaration of the implementation.
    Builtin,
}

impl Role {
    const fn name(self) -> &'static str {
        match self {
            Self::Entry => "entry",
            Self::Import => "import",
            Self::Builtin => "builtin",
        }
    }
}

/// Whether other modules can name a declaration (§11.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    /// `pub`.
    Public,
    /// No prefix: its own module only.
    Private,
    /// `pub opaque type`: the type is exported, its constructors are not.
    Opaque,
}

impl Visibility {
    const fn name(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::Opaque => "opaque",
        }
    }
}

/// Where one declaration of the checked program comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    /// The module id (`main`, `counters/local`, `std/list`, [`BUILTIN_MODULE`]).
    pub module: String,
    /// The name its module gives it.
    pub name: String,
    /// The module's role.
    pub role: Role,
    /// Its visibility.
    pub visibility: Visibility,
}

/// The origins of a program's declarations, by the name the checker knows them by.
#[derive(Clone, Debug)]
pub struct Origins {
    entry: String,
    modules: Vec<(String, Role)>,
    by_name: BTreeMap<String, Origin>,
    /// Whether names missing from `by_name` belong to the entry module (a single
    /// source) or to the implementation (a linked graph lists every module's names).
    single: bool,
}

impl Origins {
    /// The origins of a linked module graph: every module's declarations by linked
    /// name; anything else the checker knows is the implementation's.
    #[must_use]
    pub fn linked(linked: &Linked) -> Self {
        let mut by_name = BTreeMap::new();
        let mut modules: Vec<(String, Role)> = Vec::new();
        let mut entry = None;
        for d in &linked.declarations {
            let role = match d.role {
                telos_modules::Role::Entry => Role::Entry,
                telos_modules::Role::Import => Role::Import,
                telos_modules::Role::Builtin => Role::Builtin,
            };
            if role == Role::Entry {
                entry = Some(d.module.as_str().to_owned());
            }
            by_name.insert(
                d.linked.clone(),
                Origin {
                    module: d.module.as_str().to_owned(),
                    name: d.name.clone(),
                    role,
                    visibility: match d.visibility {
                        AstVisibility::Private => Visibility::Private,
                        AstVisibility::Public { .. } => Visibility::Public,
                        AstVisibility::Opaque { .. } => Visibility::Opaque,
                    },
                },
            );
        }
        for id in &linked.modules {
            let role =
                by_name.values().find(|o| o.module == id.as_str()).map_or(Role::Import, |o| o.role);
            if !modules.iter().any(|(m, _)| m == id.as_str()) {
                modules.push((id.as_str().to_owned(), role));
            }
        }
        // The entry module comes last in dependency order; list it first.
        modules.sort_by_key(|(_, role)| *role);
        let entry = entry
            .or_else(|| modules.iter().find(|(_, r)| *r == Role::Entry).map(|(m, _)| m.clone()))
            .unwrap_or_else(|| "main".to_owned());
        if !modules.iter().any(|(m, _)| *m == entry) {
            modules.insert(0, (entry.clone(), Role::Entry));
        }
        Self { entry, modules, by_name, single: false }
    }

    /// The origins of a program of one source, the module `module`: every
    /// declaration is the entry module's and public, except the implementation's own
    /// (the prelude `Wait`, the traversal effects, the `File` library).
    #[must_use]
    pub fn single(module: &str) -> Self {
        Self {
            entry: module.to_owned(),
            modules: vec![(module.to_owned(), Role::Entry)],
            by_name: BTreeMap::new(),
            single: true,
        }
    }

    /// The origin of the declaration the checker calls `name`.
    #[must_use]
    pub fn of(&self, name: &str) -> Origin {
        if let Some(o) = self.by_name.get(name) {
            return o.clone();
        }
        if self.single && !builtin_name(name) {
            return Origin {
                module: self.entry.clone(),
                name: name.to_owned(),
                role: Role::Entry,
                visibility: Visibility::Public,
            };
        }
        Origin {
            module: BUILTIN_MODULE.to_owned(),
            name: name.to_owned(),
            role: Role::Builtin,
            visibility: Visibility::Public,
        }
    }
}

/// Names the implementation declares for every program.
fn builtin_name(name: &str) -> bool {
    use telos_syntax::library;
    name.contains('#')
        || name == telos_syntax::prelude::wait().name.name
        || library::TRAVERSAL_EFFECTS.contains(&name)
        || [library::FILE, library::OPEN_FILE, library::REVERSED].contains(&name)
}

/// Why no contract was produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractError {
    /// The program is not verified: only a program a host can load has a contract.
    NotVerified(Status),
    /// A requested entry is not a function of the entry module.
    UnknownEntry(String),
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotVerified(status) => {
                write!(f, "the program is {status}; only a verified program has a host contract")
            }
            Self::UnknownEntry(name) => {
                write!(f, "no function {name} in the entry module")
            }
        }
    }
}

impl std::error::Error for ContractError {}

/// A declaration a contract refers to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Ref {
    Effect(String),
    Type(String),
    Error(String),
}

/// The host contract of the program `report` describes, as JSON: the functions
/// `entries` names (every function of the entry module when `None`) and everything
/// they reach.
///
/// # Errors
///
/// [`ContractError::NotVerified`] unless `report` is verified (warnings allowed), and
/// [`ContractError::UnknownEntry`] for a requested name that is not a function of the
/// entry module.
pub fn contract(
    report: &CheckReport,
    origins: &Origins,
    entries: Option<&[String]>,
) -> Result<Json, ContractError> {
    if report.status != Status::Verified {
        return Err(ContractError::NotVerified(report.status));
    }
    let available: Vec<(&String, &Signature)> = report
        .signatures
        .iter()
        .filter(|(name, sig)| {
            sig.kind == DeclKind::Function && origins.of(name).role == Role::Entry
        })
        .collect();
    let selected: Vec<(&String, &Signature)> = match entries {
        None => available,
        Some(names) => {
            let mut out = Vec::new();
            for name in names {
                let found = available.iter().find(|(n, _)| *n == name);
                match found {
                    Some(entry) if !out.iter().any(|(n, _)| *n == entry.0) => out.push(*entry),
                    Some(_) => {}
                    None => return Err(ContractError::UnknownEntry(name.clone())),
                }
            }
            out
        }
    };
    let interfaces = &report.interfaces;
    let mut reach = Reach { interfaces, origins, seen: BTreeSet::new(), work: Vec::new() };
    let entries_json: Vec<Json> = selected
        .iter()
        .map(|(name, sig)| {
            reach.signature(sig);
            entry_json(name, sig, origins)
        })
        .collect();
    reach.close();
    let modules = origins
        .modules
        .iter()
        .map(|(m, role)| Json::object([("id", Json::str(m)), ("role", Json::str(role.name()))]))
        .collect();
    let mut effects = Vec::new();
    let mut types = Vec::new();
    let mut errors = Vec::new();
    for r in &reach.seen {
        match r {
            Ref::Effect(n) => effects.push((n.clone(), effect_json(n, interfaces, origins))),
            Ref::Type(n) => {
                if let Some(t) = type_json(n, interfaces, origins) {
                    types.push((n.clone(), t));
                }
            }
            Ref::Error(n) => errors.push((n.clone(), error_json(n, interfaces, origins))),
        }
    }
    Ok(Json::object([
        ("contract", Json::str(CONTRACT)),
        ("version", Json::Uint(VERSION)),
        (
            "compatibility",
            Json::object([
                ("implementation", Json::str(concat!("telos-rust ", env!("CARGO_PKG_VERSION")))),
                ("std", Json::str(telos_modules::STD_VERSION)),
            ]),
        ),
        ("module", Json::str(&origins.entry)),
        ("modules", Json::Array(modules)),
        ("entries", Json::Array(entries_json)),
        ("effects", Json::Object(effects)),
        ("types", Json::Object(types)),
        ("errors", Json::Object(errors)),
    ]))
}

/// The declarations reachable from the selected entries.
struct Reach<'a> {
    interfaces: &'a Interfaces,
    origins: &'a Origins,
    seen: BTreeSet<Ref>,
    work: Vec<Ref>,
}

impl Reach<'_> {
    fn add(&mut self, r: Ref) {
        if self.seen.insert(r.clone()) {
            self.work.push(r);
        }
    }

    fn effect(&mut self, name: &str) {
        if name != HEAP {
            self.add(Ref::Effect(name.to_owned()));
        }
    }

    fn signature(&mut self, sig: &Signature) {
        for f in &sig.fields {
            self.field(f);
        }
        if let Some(r) = &sig.result_type {
            self.term(r);
        }
        if let Some(w) = &sig.written_result {
            self.written(w);
        }
        for e in host_requirements(sig) {
            self.effect(&e);
        }
        for i in &sig.instances {
            self.effect(&i.effect);
            i.args.iter().for_each(|a| self.term(a));
        }
    }

    fn field(&mut self, f: &Field) {
        self.term(&f.ty);
        if let Some(w) = &f.written {
            self.written(w);
        }
    }

    /// Aliases are expanded in checked types; a written annotation still names them.
    fn written(&mut self, text: &str) {
        for word in text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '@' | '/'))) {
            if self.interfaces.aliases.contains_key(word) {
                self.add(Ref::Type(word.to_owned()));
            }
        }
    }

    fn term(&mut self, t: &TypeTerm) {
        match t {
            TypeTerm::Union(name, args) => {
                self.add(Ref::Type(name.clone()));
                args.iter().for_each(|a| self.term(a));
            }
            TypeTerm::Result(ok, errors) => {
                self.term(ok);
                for e in errors {
                    self.add(Ref::Error(e.clone()));
                }
            }
            TypeTerm::Error(errors) => {
                for e in errors {
                    self.add(Ref::Error(e.clone()));
                }
            }
            TypeTerm::Tuple(items) => items.iter().for_each(|i| self.term(i)),
            TypeTerm::List(item) | TypeTerm::Option(item) => self.term(item),
            TypeTerm::Record { fields, rest } => {
                fields.iter().for_each(|(_, f)| self.term(f));
                if let Some(r) = rest {
                    self.term(r);
                }
            }
            TypeTerm::Fn { params, result, requires } => {
                params.iter().for_each(|p| self.term(p));
                self.term(result);
                requires.iter().for_each(|e| self.effect(e));
            }
            TypeTerm::Capability(e) => self.effect(e),
            _ => {}
        }
    }

    /// Follow every reached declaration to what it names.
    fn close(&mut self) {
        while let Some(r) = self.work.pop() {
            match r {
                Ref::Effect(name) => {
                    let Some(e) = self.interfaces.effects.get(&name) else { continue };
                    for op in &e.operations {
                        op.params.iter().for_each(|f| self.field(f));
                        self.term(&op.answer);
                        if let Some(w) = &op.written_answer {
                            self.written(w);
                        }
                    }
                    for i in &e.includes {
                        self.effect(i);
                    }
                }
                Ref::Type(name) => {
                    if let Some(u) = self.interfaces.unions.get(&name) {
                        if hidden(&name, self.origins) {
                            continue;
                        }
                        for alt in &u.alternatives {
                            alt.fields.iter().for_each(|f| self.field(f));
                        }
                    } else if let Some(a) = self.interfaces.aliases.get(&name) {
                        self.term(&a.target);
                    }
                }
                Ref::Error(name) => {
                    if let Some(e) = self.interfaces.errors.get(&name) {
                        e.fields.iter().for_each(|f| self.field(f));
                    }
                }
            }
        }
    }
}

/// An opaque type of another module: a host sees the type, not its constructors.
fn hidden(name: &str, origins: &Origins) -> bool {
    let o = origins.of(name);
    o.visibility == Visibility::Opaque && o.role != Role::Entry
}

/// The effects a host grants to start `sig`: the written row in its order, or the
/// inferred row sorted, without `Heap` (as `telos::Program::requirements`).
fn host_requirements(sig: &Signature) -> Vec<String> {
    let row = sig.declared.as_ref().unwrap_or(&sig.requires);
    let mut seen = BTreeSet::new();
    row.iter().filter(|r| r.as_str() != HEAP && seen.insert(r.as_str())).cloned().collect()
}

fn origin_fields(name: &str, origins: &Origins) -> Vec<(&'static str, Json)> {
    let o = origins.of(name);
    vec![
        ("name", Json::str(&o.name)),
        ("module", Json::str(&o.module)),
        ("visibility", Json::str(o.visibility.name())),
    ]
}

fn entry_json(name: &str, sig: &Signature, origins: &Origins) -> Json {
    let requires = host_requirements(sig);
    let mut fields = origin_fields(name, origins);
    fields.extend([
        ("type", Json::str(&sig.ty)),
        ("type_params", Json::strings(&sig.type_vars)),
        ("params", Json::Array(sig.fields.iter().map(field_json).collect())),
        ("result", sig.result_type.as_ref().map_or(Json::Null, type_json_term)),
        ("written_result", sig.written_result.as_ref().map_or(Json::Null, Json::str)),
        ("requires", Json::strings(&requires)),
        ("row", Json::str(if sig.declared.is_some() { "declared" } else { "inferred" })),
        ("instances", Json::Array(sig.instances.iter().map(instance_json).collect())),
        (
            "callback_params",
            Json::Array(sig.callback_params.iter().map(|i| Json::Uint(*i as u64)).collect()),
        ),
        ("start", Json::str(if requires.is_empty() { "call" } else { "start" })),
        ("unsupported", Json::strings(unsupported(sig))),
    ]);
    Json::object(fields)
}

/// Why a host cannot call `sig` with host values: a parameter whose type has no
/// host value (a function, a handler, a capability), or a type the checker did not
/// establish.
fn unsupported(sig: &Signature) -> Vec<String> {
    let mut out = Vec::new();
    for (i, f) in sig.fields.iter().enumerate() {
        let label = f.name.clone().unwrap_or_else(|| format!("#{}", i + 1));
        if let Some(what) = not_host_input(&f.ty) {
            out.push(format!("parameter {label}: {what} has no host value"));
        }
    }
    if sig.result_type.as_ref().is_some_and(has_unknown) {
        out.push("result: the type is not established".to_owned());
    }
    out
}

fn not_host_input(t: &TypeTerm) -> Option<String> {
    match t {
        TypeTerm::Fn { .. } => Some("a function".to_owned()),
        TypeTerm::Capability(e) => Some(format!("the capability {e}")),
        TypeTerm::Internal { kind, .. } => Some(format!("a {kind}")),
        TypeTerm::View(v) => Some(format!("the view {v}")),
        TypeTerm::Unknown => Some("a type that is not established".to_owned()),
        TypeTerm::Tuple(items) | TypeTerm::Union(_, items) => items.iter().find_map(not_host_input),
        TypeTerm::List(item) | TypeTerm::Option(item) | TypeTerm::Result(item, _) => {
            not_host_input(item)
        }
        TypeTerm::Record { fields, .. } => fields.iter().find_map(|(_, f)| not_host_input(f)),
        _ => None,
    }
}

fn has_unknown(t: &TypeTerm) -> bool {
    match t {
        TypeTerm::Unknown => true,
        TypeTerm::Tuple(items) | TypeTerm::Union(_, items) => items.iter().any(has_unknown),
        TypeTerm::List(item) | TypeTerm::Option(item) | TypeTerm::Result(item, _) => {
            has_unknown(item)
        }
        TypeTerm::Record { fields, rest } => {
            fields.iter().any(|(_, f)| has_unknown(f)) || rest.as_deref().is_some_and(has_unknown)
        }
        TypeTerm::Fn { params, result, .. } => {
            params.iter().any(has_unknown) || has_unknown(result)
        }
        _ => false,
    }
}

fn field_json(f: &Field) -> Json {
    Json::object([
        ("name", f.name.as_ref().map_or(Json::Null, Json::str)),
        ("type", type_json_term(&f.ty)),
        ("written", f.written.as_ref().map_or(Json::Null, Json::str)),
    ])
}

fn instance_json(i: &Instance) -> Json {
    Json::object([
        ("effect", Json::str(&i.effect)),
        ("args", Json::Array(i.args.iter().map(type_json_term).collect())),
    ])
}

fn kind(k: &'static str) -> (&'static str, Json) {
    ("kind", Json::str(k))
}

/// A checked type as JSON: `{"kind": ...}` with the fields of that kind. Declared
/// unions, errors and effects are named by their key in the contract's `types`,
/// `errors` and `effects`.
#[must_use]
pub fn type_json_term(t: &TypeTerm) -> Json {
    match t {
        TypeTerm::Int => Json::object([kind("int")]),
        TypeTerm::Float => Json::object([kind("float")]),
        TypeTerm::String => Json::object([kind("string")]),
        TypeTerm::Bool => Json::object([kind("bool")]),
        TypeTerm::Unit => Json::object([kind("unit")]),
        TypeTerm::Never => Json::object([kind("never")]),
        TypeTerm::Range => Json::object([kind("range")]),
        TypeTerm::View(v) => Json::object([kind("view"), ("name", Json::str(v))]),
        TypeTerm::Tuple(items) => Json::object([
            kind("tuple"),
            ("items", Json::Array(items.iter().map(type_json_term).collect())),
        ]),
        TypeTerm::List(item) => Json::object([kind("list"), ("item", type_json_term(item))]),
        TypeTerm::Option(item) => Json::object([kind("option"), ("item", type_json_term(item))]),
        TypeTerm::Result(ok, errors) => Json::object([
            kind("result"),
            ("ok", type_json_term(ok)),
            ("errors", Json::strings(errors)),
        ]),
        TypeTerm::Error(errors) => Json::object([kind("error"), ("errors", Json::strings(errors))]),
        TypeTerm::Record { fields, rest } => Json::object([
            kind("record"),
            (
                "fields",
                Json::Array(
                    fields
                        .iter()
                        .map(|(n, t)| {
                            Json::object([("name", Json::str(n)), ("type", type_json_term(t))])
                        })
                        .collect(),
                ),
            ),
            ("rest", rest.as_deref().map_or(Json::Null, type_json_term)),
        ]),
        TypeTerm::Union(name, args) => Json::object([
            kind("named"),
            ("ref", Json::str(name)),
            ("args", Json::Array(args.iter().map(type_json_term).collect())),
        ]),
        TypeTerm::Var(v) => Json::object([kind("var"), ("name", Json::str(v))]),
        TypeTerm::Fn { params, result, requires } => Json::object([
            kind("function"),
            ("params", Json::Array(params.iter().map(type_json_term).collect())),
            ("result", type_json_term(result)),
            ("requires", Json::strings(requires.iter().filter(|r| r.as_str() != HEAP))),
        ]),
        TypeTerm::Capability(e) => Json::object([kind("capability"), ("effect", Json::str(e))]),
        TypeTerm::Internal { kind: k, text } => {
            Json::object([kind("internal"), ("of", Json::str(*k)), ("text", Json::str(text))])
        }
        TypeTerm::Unknown => Json::object([kind("unknown")]),
    }
}

fn effect_json(name: &str, interfaces: &Interfaces, origins: &Origins) -> Json {
    let mut fields = origin_fields(name, origins);
    let Some(e) = interfaces.effects.get(name) else {
        fields.push(("declared", Json::Bool(false)));
        return Json::object(fields);
    };
    let operations = e
        .operations
        .iter()
        .map(|op| {
            Json::object([
                ("name", Json::str(&op.name)),
                ("params", Json::Array(op.params.iter().map(field_json).collect())),
                ("answer", type_json_term(&op.answer)),
                ("written_answer", op.written_answer.as_ref().map_or(Json::Null, Json::str)),
            ])
        })
        .collect();
    fields.extend([
        ("type_params", Json::strings(&e.type_params)),
        ("keys", Json::Uint(e.keys as u64)),
        ("includes", Json::strings(&e.includes)),
        ("operations", Json::Array(operations)),
    ]);
    Json::object(fields)
}

fn type_json(name: &str, interfaces: &Interfaces, origins: &Origins) -> Option<Json> {
    let mut fields = origin_fields(name, origins);
    if let Some(u) = interfaces.unions.get(name) {
        fields.push(kind("union"));
        fields.push(("type_params", Json::strings(&u.type_params)));
        if hidden(name, origins) {
            fields.push(("alternatives", Json::Null));
        } else {
            let alts = u
                .alternatives
                .iter()
                .map(|a| {
                    Json::object([
                        ("name", Json::str(&a.name)),
                        ("owner", Json::str(&a.owner)),
                        ("fields", Json::Array(a.fields.iter().map(field_json).collect())),
                    ])
                })
                .collect();
            fields.push(("alternatives", Json::Array(alts)));
        }
        return Some(Json::object(fields));
    }
    let a = interfaces.aliases.get(name)?;
    fields.push(kind("alias"));
    fields.push(("type_params", Json::strings(&a.type_params)));
    fields.push(("target", type_json_term(&a.target)));
    Some(Json::object(fields))
}

fn error_json(name: &str, interfaces: &Interfaces, origins: &Origins) -> Json {
    let mut fields = origin_fields(name, origins);
    let payload = interfaces
        .errors
        .get(name)
        .map_or_else(Vec::new, |e| e.fields.iter().map(field_json).collect());
    fields.push(("fields", Json::Array(payload)));
    Json::object(fields)
}
