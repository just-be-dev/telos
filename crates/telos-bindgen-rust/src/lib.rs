//! The `rust` target of `telos bind` (`docs/telos-bind.md`, "The rust target").
//!
//! It writes one Rust module, `bindings.rs` by default, over the `telos-host` crate:
//!
//! - a `Script` handle: `load` the program's sources with a check that its host
//!   contract is the bound one, then one method per entry, typed from the contract;
//! - a trait per effect, one method per operation, which the host implements to
//!   answer requests (`HostResult<Answer>`: an `Err` cancels the execution at that
//!   request and runs its cleanup);
//! - an enum per union, a newtype per opaque type of another module, a struct per
//!   closed record shape and per error, an enum per set of errors a result can hold,
//!   a type alias per alias, each with an exact codec to and from host values;
//! - a private dispatch function per required effect, routing a request to the
//!   trait method and decoding its payload.
//!
//! A type with no Rust form (a function, an open record, an effect without a
//! declaration) is [`GenerateError::Unsupported`]; nothing is stubbed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use telos_bindgen::model::{Contract, Entry, Field, Role, Start, Type, TypeBody};
use telos_bindgen::names::{self, Case, DeclarationNames, RUST_RESERVED, Scope};
use telos_bindgen::{Bindings, GenerateError, Generator, Input, OptionSpec, header};

/// The `rust` target.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rust;

/// The longest tuple with a codec in `telos-host`.
const MAX_TUPLE: usize = 12;

/// Names the generated module declares or uses unqualified in the type namespace.
const TYPE_NAMESPACE: &[&str] =
    &["Script", "Option", "Result", "Vec", "String", "Box", "Some", "None", "Ok", "Err", "Self"];

/// Methods of `Script` besides the entries.
const SCRIPT_METHODS: &[&str] = &["load", "program", "from_program"];

impl Generator for Rust {
    fn target(&self) -> &'static str {
        "rust"
    }

    fn description(&self) -> &'static str {
        "Rust host bindings on the telos-host crate: entries, effect traits, types, codecs"
    }

    fn options(&self) -> &'static [OptionSpec] {
        &[OptionSpec {
            name: "module",
            value: "NAME",
            description: "the generated module's name, written as NAME.rs (default: bindings)",
        }]
    }

    fn generate(&self, input: &Input<'_>) -> Result<Bindings, GenerateError> {
        let module = input.options.get("module").unwrap_or("bindings");
        if module.is_empty() || names::identifier(module, Case::Snake, RUST_RESERVED) != module {
            return Err(GenerateError::InvalidOption {
                name: "module".to_owned(),
                reason: format!("`{module}` is not a snake_case Rust module name"),
            });
        }
        let text = Gen::new(input.contract)?.emit()?;
        let mut bindings = Bindings::new();
        bindings.add(&format!("{module}.rs"), text)?;
        Ok(bindings)
    }
}

/// Type variables in scope: Telos name to Rust type.
type Vars = BTreeMap<String, String>;

/// A closed record shape, with its type variables numbered by first appearance.
struct Shape {
    /// The record with variables renamed `0`, `1`, ...
    key: Type,
    /// The Rust struct's name.
    name: String,
}

/// The state of one generation.
struct Gen<'c> {
    contract: &'c Contract,
    /// Rust names of effects, types and errors, by key.
    decl: BTreeMap<String, String>,
    /// Closed record shapes, in order of first appearance.
    shapes: Vec<Shape>,
    /// The aliases named for a shape (the struct carries their name).
    shape_aliases: BTreeSet<String>,
    /// Aliases emitted as `pub type`, usable for fields that wrote them.
    aliases: BTreeMap<String, String>,
    /// Error sets of two or more errors (sorted keys) and their enum's name.
    error_sets: BTreeMap<Vec<String>, String>,
    /// The type-namespace scope of the module.
    types: Scope,
    /// Unions and errors reachable from each (not through a list).
    reach: BTreeMap<String, BTreeSet<String>>,
}

impl<'c> Gen<'c> {
    fn new(contract: &'c Contract) -> Result<Self, GenerateError> {
        let names = DeclarationNames::new(contract);
        let mut types = Scope::with(TYPE_NAMESPACE);
        let mut decl = BTreeMap::new();
        let keys =
            contract.effects.keys().chain(contract.types.keys()).chain(contract.errors.keys());
        for key in keys {
            let name = types.claim(&names.identifier(key, Case::Pascal, RUST_RESERVED));
            decl.insert(key.clone(), name);
        }
        let mut g = Self {
            contract,
            decl,
            shapes: Vec::new(),
            shape_aliases: BTreeSet::new(),
            aliases: BTreeMap::new(),
            error_sets: BTreeMap::new(),
            types,
            reach: BTreeMap::new(),
        };
        g.collect();
        g.reachability();
        g.alias_names();
        Ok(g)
    }

    /// Every type of the contract, in a deterministic order.
    fn all_types(&self) -> Vec<&'c Type> {
        let c = self.contract;
        let mut out = Vec::new();
        for e in &c.entries {
            out.extend(e.params.iter().map(|f| &f.ty));
            out.extend(e.result.iter());
            out.extend(e.instances.iter().flat_map(|i| &i.args));
        }
        for e in c.effects.values() {
            for op in &e.operations {
                out.extend(op.params.iter().map(|f| &f.ty));
                out.push(&op.answer);
            }
        }
        for t in c.types.values() {
            match &t.body {
                TypeBody::Union { alternatives, .. } => {
                    out.extend(
                        alternatives.iter().flatten().flat_map(|a| &a.fields).map(|f| &f.ty),
                    );
                }
                TypeBody::Alias { target, .. } => out.push(target),
            }
        }
        for e in c.errors.values() {
            out.extend(e.fields.iter().map(|f| &f.ty));
        }
        out
    }

    /// Register record shapes and error sets, and name them.
    fn collect(&mut self) {
        let mut records = Vec::new();
        let mut sets = BTreeSet::new();
        for t in self.all_types() {
            walk(t, &mut |t| match t {
                Type::Record { rest: None, .. } => {
                    let (key, _) = normalize(t);
                    if !records.contains(&key) {
                        records.push(key);
                    }
                }
                Type::Result { errors, .. } | Type::Error { errors } => {
                    let set = sorted(errors);
                    if set.len() > 1 {
                        sets.insert(set);
                    }
                }
                _ => {}
            });
        }
        // A record an alias stands for exactly takes the alias's name.
        let mut named: BTreeMap<usize, String> = BTreeMap::new();
        for (key, decl) in &self.contract.types {
            if let TypeBody::Alias { type_params, target } = &decl.body
                && type_params.is_empty()
                && let Type::Record { rest: None, .. } = target
            {
                let (shape, vars) = normalize(target);
                if let Some(i) = records.iter().position(|r| *r == shape)
                    && vars.is_empty()
                    && !named.contains_key(&i)
                {
                    named.insert(i, self.decl[key].clone());
                    self.shape_aliases.insert(key.clone());
                }
            }
        }
        for (i, key) in records.into_iter().enumerate() {
            let name = named.remove(&i).unwrap_or_else(|| {
                let Type::Record { fields, .. } = &key else { unreachable!("a record shape") };
                let mut words = vec!["record".to_owned()];
                for f in fields {
                    words.extend(names::words(&f.name));
                }
                if fields.is_empty() {
                    words.insert(0, "empty".to_owned());
                }
                self.types.claim(&names::from_words(&words, Case::Pascal, RUST_RESERVED))
            });
            self.shapes.push(Shape { key, name });
        }
        for set in sets {
            let words: Vec<String> = set
                .iter()
                .enumerate()
                .flat_map(|(i, k)| {
                    let mut w = if i > 0 { vec!["or".to_owned()] } else { Vec::new() };
                    w.extend(names::words(&self.decl[k]));
                    w
                })
                .collect();
            let name = self.types.claim(&names::from_words(&words, Case::Pascal, RUST_RESERVED));
            self.error_sets.insert(set, name);
        }
    }

    /// Which unions and errors each one contains without indirection.
    fn reachability(&mut self) {
        let mut direct: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (key, t) in &self.contract.types {
            if let TypeBody::Union { alternatives: Some(alts), .. } = &t.body {
                let mut set = BTreeSet::new();
                for f in alts.iter().flat_map(|a| &a.fields) {
                    contains(&f.ty, &mut set);
                }
                direct.insert(key.clone(), set);
            }
        }
        for (key, e) in &self.contract.errors {
            let mut set = BTreeSet::new();
            for f in &e.fields {
                contains(&f.ty, &mut set);
            }
            direct.insert(key.clone(), set);
        }
        for key in direct.keys() {
            let mut seen = BTreeSet::new();
            let mut todo: Vec<&String> = direct[key].iter().collect();
            while let Some(k) = todo.pop() {
                if seen.insert(k.clone())
                    && let Some(next) = direct.get(k)
                {
                    todo.extend(next);
                }
            }
            self.reach.insert(key.clone(), seen);
        }
    }

    /// Whether a field of `owner` with type `ty` needs a `Box` (it leads back to
    /// `owner`).
    fn boxed(&self, owner: &str, ty: &Type) -> bool {
        let mut set = BTreeSet::new();
        contains(ty, &mut set);
        set.iter().any(|k| k == owner || self.reach.get(k).is_some_and(|r| r.contains(owner)))
    }

    /// Decide which non-generic aliases are emitted as `pub type`.
    fn alias_names(&mut self) {
        let mut aliases = BTreeMap::new();
        for (key, decl) in &self.contract.types {
            if self.shape_aliases.contains(key) {
                aliases.insert(key.clone(), self.decl[key].clone());
                continue;
            }
            if let TypeBody::Alias { type_params, target } = &decl.body
                && type_params.is_empty()
                && self.ty(target, &Vars::new()).is_ok()
            {
                aliases.insert(key.clone(), self.decl[key].clone());
            }
        }
        self.aliases = aliases;
    }

    /// The Rust type of `t`, or why it has none.
    fn ty(&self, t: &Type, vars: &Vars) -> Result<String, String> {
        Ok(match t {
            Type::Int => "rt::Int".to_owned(),
            Type::Float => "f64".to_owned(),
            Type::String => "String".to_owned(),
            Type::Bool => "bool".to_owned(),
            Type::Unit => "()".to_owned(),
            Type::Never => "::std::convert::Infallible".to_owned(),
            Type::Range => "::std::ops::RangeInclusive<rt::Int>".to_owned(),
            Type::Tuple { items } if items.is_empty() => "()".to_owned(),
            Type::Tuple { items } if items.len() > MAX_TUPLE => {
                return Err(format!("a tuple of more than {MAX_TUPLE} items has no codec"));
            }
            Type::Tuple { items } => {
                let items =
                    items.iter().map(|t| self.ty(t, vars)).collect::<Result<Vec<_>, _>>()?;
                if items.len() == 1 {
                    format!("({},)", items[0])
                } else {
                    format!("({})", items.join(", "))
                }
            }
            Type::List { item } => format!("Vec<{}>", self.ty(item, vars)?),
            Type::Option { item } => format!("Option<{}>", self.ty(item, vars)?),
            Type::Result { ok, errors } => {
                format!("Result<{}, {}>", self.ty(ok, vars)?, self.error_set(errors)?)
            }
            Type::Error { errors } => self.error_set(errors)?,
            Type::Record { rest: Some(r), .. } => {
                return Err(format!("an open record (`..{r}`) has no Rust type"));
            }
            Type::Record { .. } => {
                let (key, args) = normalize(t);
                let shape = self
                    .shapes
                    .iter()
                    .find(|s| s.key == key)
                    .ok_or_else(|| format!("the record `{t}` was not collected"))?;
                let args = args
                    .iter()
                    .map(|v| vars.get(v).cloned().ok_or_else(|| unbound(v)))
                    .collect::<Result<Vec<_>, _>>()?;
                format!("{}{}", shape.name, angle(&args))
            }
            Type::Named { reference, args } => {
                let Some(decl) = self.contract.types.get(reference) else {
                    return Err(format!("`{reference}` is not a type of the contract"));
                };
                if !matches!(decl.body, TypeBody::Union { .. }) {
                    return Err(format!("`{reference}` is an alias, not a union"));
                }
                let args = args.iter().map(|t| self.ty(t, vars)).collect::<Result<Vec<_>, _>>()?;
                format!("{}{}", self.decl[reference], angle(&args))
            }
            Type::Var { name } => vars.get(name).cloned().ok_or_else(|| unbound(name))?,
            Type::Function { .. } => return Err("a function has no host value".to_owned()),
            Type::Capability { effect } => {
                return Err(format!("the capability {effect} has no host value"));
            }
            Type::View { name } => return Err(format!("the view {name} has no host value")),
            Type::Internal { text, .. } => return Err(format!("`{text}` has no host value")),
            Type::Unknown => return Err("the type was not established".to_owned()),
        })
    }

    /// The Rust type of a field: the alias it wrote when there is one.
    fn field_ty(&self, f: &Field, vars: &Vars) -> Result<String, String> {
        if let Some(alias) = f.written_alias(self.contract)
            && let Some(name) = self.aliases.get(alias)
        {
            return Ok(name.clone());
        }
        self.ty(&f.ty, vars)
    }

    /// The Rust type of a result or answer: the alias it wrote when there is one.
    fn written_ty(&self, t: &Type, written: Option<&str>, vars: &Vars) -> Result<String, String> {
        if let Some(name) = written.and_then(|w| self.aliases.get(w)) {
            return Ok(name.clone());
        }
        self.ty(t, vars)
    }

    /// The Rust type of an error set.
    fn error_set(&self, errors: &[String]) -> Result<String, String> {
        let set = sorted(errors);
        match set.as_slice() {
            [] => Ok("rt::ErrorValue".to_owned()),
            [one] => self.decl.get(one).cloned().ok_or_else(|| format!("`{one}` is not an error")),
            _ => self
                .error_sets
                .get(&set)
                .cloned()
                .ok_or_else(|| "an uncollected error set".to_owned()),
        }
    }

    fn emit(&self) -> Result<String, GenerateError> {
        let c = self.contract;
        let mut out = header("rust", c, "//");
        out.push_str(&module_doc(c));
        out.push_str(
            "#![allow(clippy::large_enum_variant, clippy::too_many_arguments, \
             clippy::type_complexity)]\n\nuse ::telos_host as rt;\nuse ::telos_host::Codec as _;\n",
        );
        self.consts(&mut out);
        self.script(&mut out)?;
        for (key, e) in &c.effects {
            self.effect(&mut out, key, e)?;
        }
        for key in c.types.keys() {
            self.type_decl(&mut out, key)?;
        }
        for shape in &self.shapes {
            self.record(&mut out, shape)?;
        }
        for key in c.errors.keys() {
            self.error(&mut out, key)?;
        }
        for (set, name) in &self.error_sets {
            self.error_enum(&mut out, set, name);
        }
        self.dispatchers(&mut out)?;
        Ok(out)
    }

    fn consts(&self, out: &mut String) {
        let c = self.contract;
        let modules: Vec<String> = c
            .modules
            .iter()
            .filter(|m| m.role == Role::Entry)
            .chain(c.modules.iter().filter(|m| m.role == Role::Import))
            .map(|m| format!("{:?}", m.id))
            .collect();
        let entries: Vec<String> = c.entries.iter().map(|e| format!("{:?}", e.name)).collect();
        let _ = write!(
            out,
            "\n/// The entry module's id.\npub const MODULE: &str = {:?};\n\
             \n/// The modules whose sources [`Script::load`] needs, entry first (`std/...` \
             modules are bundled).\npub const MODULES: &[&str] = &[{}];\n\
             \n/// The bound entries.\npub const ENTRIES: &[&str] = &[{}];\n\
             \n/// The fingerprint of the bound host contract, for reference: [`Script::load`] \
             compares\n/// [`CONTRACT`] itself (see the `telos-host` crate docs).\n\
             pub const FINGERPRINT: &str = {:?};\n\
             \n/// The host contract these bindings were generated from (canonical JSON).\n\
             pub const CONTRACT: &str = {:?};\n",
            c.module,
            modules.join(", "),
            entries.join(", "),
            c.fingerprint(),
            c.canonical()
        );
    }

    fn script(&self, out: &mut String) -> Result<(), GenerateError> {
        let c = self.contract;
        let _ = write!(
            out,
            r#"
/// The loaded script `{module}`, with one method per bound entry.
#[derive(Clone, Debug)]
pub struct Script {{
    program: rt::Program,
}}

impl Script {{
    /// Load the script from its modules' sources (module id and text; see
    /// [`MODULES`]), through the checker gate, and check that its host contract is
    /// the one these bindings were generated from.
    ///
    /// # Errors
    ///
    /// [`rt::Error::Load`] when it does not load or is not verified;
    /// [`rt::Error::Incompatible`] when its contract changed since `telos bind` ran.
    pub fn load(sources: &[(&str, &str)]) -> Result<Self, rt::Error> {{
        rt::load(MODULE, sources, ENTRIES, CONTRACT).map(|program| Self {{ program }})
    }}

    /// Wrap a program loaded elsewhere, without the contract check.
    #[must_use]
    pub const fn from_program(program: rt::Program) -> Self {{
        Self {{ program }}
    }}

    /// The loaded program.
    #[must_use]
    pub const fn program(&self) -> &rt::Program {{
        &self.program
    }}
"#,
            module = names::comment(&c.module)
        );
        let mut methods = Scope::with(SCRIPT_METHODS);
        for e in &c.entries {
            self.entry(out, e, &mut methods).map_err(|reason| GenerateError::Unsupported {
                entry: Some(e.name.clone()),
                reason,
            })?;
        }
        out.push_str("}\n");
        Ok(())
    }

    fn entry(&self, out: &mut String, e: &Entry, methods: &mut Scope) -> Result<(), String> {
        let name = methods.claim(&names::identifier(&e.name, Case::Snake, RUST_RESERVED));
        let mut generics = self.generic_scope();
        let mut vars = Vars::new();
        let mut params_g = Vec::new();
        for p in &e.type_params {
            let g = generics.claim(&names::identifier(p, Case::Pascal, RUST_RESERVED));
            vars.insert(p.clone(), g.clone());
            params_g.push(format!("{g}: rt::Codec"));
        }
        let result = e.result.as_ref().ok_or("its result type was not established")?;
        let result = self
            .written_ty(result, e.written_result.as_deref(), &vars)
            .map_err(|r| format!("result: {r}"))?;
        let mut locals = Scope::with(["self", "host"]);
        let mut params = Vec::new();
        let mut args = Vec::new();
        for (i, p) in e.params.iter().enumerate() {
            let pn = locals.claim(&names::field(p.name.as_deref(), i, Case::Snake, RUST_RESERVED));
            let ty = self.field_ty(p, &vars).map_err(|r| {
                format!("parameter {}: {r}", p.name.clone().unwrap_or_else(|| i.to_string()))
            })?;
            params.push(format!("{pn}: {ty}"));
            args.push(format!("{pn}.encode()"));
        }
        let _ = write!(out, "\n    /// `{}`: `{}`.", e.name, e.signature);
        let args = format!("&[{}]", args.join(", "));
        if e.start == Start::Call {
            out.push_str(
                "\n    ///\n    /// # Errors\n    ///\n    /// [`rt::Error`] when the run fails or \
                 its result does not decode.\n",
            );
            let _ = write!(
                out,
                "    pub fn {name}{}(&self{}) -> Result<{result}, rt::Error> {{\n        \
                 rt::result(rt::call(&self.program, {:?}, {args})?)\n    }}\n",
                angle(&params_g),
                params.iter().map(|p| format!(", {p}")).collect::<String>(),
                e.name,
            );
            return Ok(());
        }
        let host = generics.claim("H");
        let mut bounds = Vec::new();
        let mut routes = Vec::new();
        for key in &e.requires {
            let effect = self.contract.effects.get(key).ok_or(format!("no effect {key}"))?;
            if effect.declared == Some(false) {
                return Err(format!("the effect {key} has no declaration to bind"));
            }
            let mut targs = Vec::new();
            if !effect.type_params.is_empty() {
                let inst = e
                    .instances
                    .iter()
                    .find(|i| i.effect == *key)
                    .ok_or(format!("the type arguments of {key} are not known"))?;
                for a in &inst.args {
                    targs.push(self.ty(a, &vars).map_err(|r| format!("{key}: {r}"))?);
                }
            }
            let tr = format!("{}{}", self.decl[key], angle(&targs));
            bounds.push(tr);
            let mut turbofish = targs.clone();
            turbofish.push(host.clone());
            routes.push(format!(
                "            {key:?} => {}::<{}>(host, request),\n",
                dispatcher(&self.decl[key]),
                turbofish.join(", ")
            ));
        }
        params_g.push(format!("{host}: {} + ?Sized", bounds.join(" + ")));
        let caps: Vec<String> = e.requires.iter().map(|k| format!("{k:?}")).collect();
        let _ = write!(
            out,
            "\n    ///\n    /// Requests go to `host`, one at a time. When it fails a request, the \
             execution is\n    /// cancelled there and its cleanup runs (its requests go to \
             `host` too).\n    ///\n    /// # Errors\n    ///\n    /// [`rt::Error`] when the \
             run fails, a request fails, or the result does not decode.\n    \
             pub fn {name}{}(&self, host: &mut {host}{}) -> Result<{result}, rt::Error> {{\n        \
             let value = rt::run(&self.program, {:?}, {args}, &[{}], host, |host, request| {{\n            \
             match request.effect.as_str() {{\n{}                _ => Err(rt::RequestFailure::Unhandled),\n            \
             }}\n        }})?;\n        rt::result(value)\n    }}\n",
            angle(&params_g),
            params.iter().map(|p| format!(", {p}")).collect::<String>(),
            e.name,
            caps.join(", "),
            routes.iter().map(|r| format!("    {r}")).collect::<String>(),
        );
        Ok(())
    }

    /// A scope for generic parameters: the module's type names are taken.
    fn generic_scope(&self) -> Scope {
        Scope::with(
            TYPE_NAMESPACE
                .iter()
                .map(|s| (*s).to_owned())
                .chain(self.decl.values().cloned())
                .chain(self.shapes.iter().map(|s| s.name.clone()))
                .chain(self.error_sets.values().cloned()),
        )
    }

    /// The generic names of `params` and the variables they bind.
    fn type_params(&self, params: &[String], extra: &[&str]) -> (Vec<String>, Vars, Scope) {
        let mut scope = self.generic_scope();
        for x in extra {
            scope.claim(x);
        }
        let mut vars = Vars::new();
        let mut names_ = Vec::new();
        for p in params {
            let g = scope.claim(&names::identifier(p, Case::Pascal, RUST_RESERVED));
            vars.insert(p.clone(), g.clone());
            names_.push(g);
        }
        (names_, vars, scope)
    }

    fn effect(
        &self,
        out: &mut String,
        key: &str,
        e: &telos_bindgen::model::Effect,
    ) -> Result<(), GenerateError> {
        let unsupported = |reason: String| GenerateError::Unsupported { entry: None, reason };
        let name = &self.decl[key];
        let (generics, vars, _) = self.type_params(&e.type_params, &[]);
        let _ = write!(
            out,
            "\n/// The effect `{}` of module `{}`: implement it to answer its requests.\n\
             /// A method's `Err` cancels the execution at that request.\npub trait {name}{} {{\n",
            e.name,
            names::comment(&e.module),
            angle(&generics)
        );
        let mut methods = Scope::new();
        for (i, op) in e.operations.iter().enumerate() {
            let m = methods.claim(&names::identifier(&op.name, Case::Snake, RUST_RESERVED));
            let mut locals = Scope::with(["self"]);
            let mut params = Vec::new();
            for (j, p) in op.params.iter().enumerate() {
                let pn =
                    locals.claim(&names::field(p.name.as_deref(), j, Case::Snake, RUST_RESERVED));
                let ty = self
                    .field_ty(p, &vars)
                    .map_err(|r| unsupported(format!("operation {key}.{}: {r}", op.name)))?;
                params.push(format!(", {pn}: {ty}"));
            }
            let answer = self
                .written_ty(&op.answer, op.written_answer.as_deref(), &vars)
                .map_err(|r| unsupported(format!("operation {key}.{} answer: {r}", op.name)))?;
            if i > 0 {
                out.push('\n');
            }
            let written = op.written_answer.clone().unwrap_or_else(|| op.answer.to_string());
            let sig: Vec<String> = op
                .params
                .iter()
                .enumerate()
                .map(|(j, p)| {
                    let t = p.written.clone().unwrap_or_else(|| p.ty.to_string());
                    p.name.as_ref().map_or_else(|| format!("_{j}: {t}"), |n| format!("{n}: {t}"))
                })
                .collect();
            let _ = write!(
                out,
                "    /// `{}({}) -> {written}`.\n    ///\n    /// # Errors\n    ///\n    /// \
                 When the host cannot answer.\n    fn {m}(&mut self{}) -> rt::HostResult<{answer}>;\n",
                op.name,
                sig.join(", "),
                params.concat()
            );
        }
        out.push_str("}\n");
        Ok(())
    }

    fn dispatchers(&self, out: &mut String) -> Result<(), GenerateError> {
        let required: BTreeSet<&String> =
            self.contract.entries.iter().flat_map(|e| &e.requires).collect();
        for key in required {
            let e = &self.contract.effects[key];
            let name = &self.decl[key];
            let (generics, _, mut scope) = self.type_params(&e.type_params, &[]);
            let host = scope.claim("H");
            let mut bounds: Vec<String> =
                generics.iter().map(|g| format!("{g}: rt::Codec")).collect();
            bounds.push(format!("{host}: {name}{} + ?Sized", angle(&generics)));
            let _ = write!(
                out,
                "\n/// Route a request of `{key}` to `host`.\nfn {}{}(\n    host: &mut {host},\n    \
                 request: rt::Request,\n) -> Result<rt::HostValue, rt::RequestFailure> {{\n",
                dispatcher(name),
                angle(&bounds)
            );
            if e.operations.is_empty() {
                out.push_str(
                    "    let _ = (host, request);\n    Err(rt::RequestFailure::Unhandled)\n}\n",
                );
                continue;
            }
            out.push_str("    match request.op.as_str() {\n");
            let mut methods = Scope::new();
            for op in &e.operations {
                let m = methods.claim(&names::identifier(&op.name, Case::Snake, RUST_RESERVED));
                let n = op.params.len();
                let locals: Vec<String> = (0..n).map(|i| format!("a{i}")).collect();
                let decoded: Vec<String> = op
                    .params
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let at = p.name.clone().unwrap_or_else(|| i.to_string());
                        format!("rt::codec::field(a{i}, {:?})?", format!("{key}.{}.{at}", op.name))
                    })
                    .collect();
                let _ = writeln!(out, "        {:?} => {{", op.name);
                if n == 0 {
                    out.push_str("            let [] = rt::args::<0>(request)?;\n");
                } else {
                    let _ = writeln!(
                        out,
                        "            let [{}] = rt::args::<{n}>(request)?;",
                        locals.join(", ")
                    );
                }
                let call = format!("host.{m}({})?", decoded.join(", "));
                if matches!(op.answer, Type::Never) {
                    let _ = writeln!(out, "            match {call} {{}}");
                } else if matches!(op.answer, Type::Unit) {
                    let _ =
                        writeln!(out, "            {call};\n            Ok(rt::HostValue::Unit)");
                } else {
                    let _ = writeln!(
                        out,
                        "            let answer = {call};\n            Ok(rt::answer(&answer))"
                    );
                }
                out.push_str("        }\n");
            }
            out.push_str("        _ => Err(rt::RequestFailure::Unhandled),\n    }\n}\n");
        }
        Ok(())
    }

    fn type_decl(&self, out: &mut String, key: &str) -> Result<(), GenerateError> {
        let unsupported = |reason: String| GenerateError::Unsupported {
            entry: None,
            reason: format!("type {key}: {reason}"),
        };
        let decl = &self.contract.types[key];
        let name = &self.decl[key];
        match &decl.body {
            TypeBody::Alias { type_params, target } => {
                if self.shape_aliases.contains(key) {
                    return Ok(());
                }
                let (generics, vars, _) = self.type_params(type_params, &[]);
                // Aliases are transparent (signatures use what they stand for), so one
                // with no Rust form, or a generic one with an unused parameter (which
                // Rust refuses), is left out rather than refused.
                let Ok(target_ty) = self.ty(target, &vars) else { return Ok(()) };
                let mut used = BTreeSet::new();
                walk(target, &mut |t| {
                    if let Type::Var { name } = t {
                        used.insert(name.clone());
                    }
                });
                if type_params.iter().any(|p| !used.contains(p)) {
                    return Ok(());
                }
                let _ = write!(
                    out,
                    "\n/// The alias `{}` of module `{}`: `{target}`.\npub type {name}{} = {target_ty};\n",
                    decl.name,
                    names::comment(&decl.module),
                    angle(&generics)
                );
            }
            TypeBody::Union { type_params, alternatives: None } => {
                let (generics, _, _) = self.type_params(type_params, &[]);
                let phantom = if generics.is_empty() {
                    String::new()
                } else {
                    format!(", ::std::marker::PhantomData<fn() -> ({},)>", generics.join(", "))
                };
                let ctor = if generics.is_empty() {
                    "Self"
                } else {
                    "|v| Self(v, ::std::marker::PhantomData)"
                };
                let _ = write!(
                    out,
                    "\n/// The opaque type `{}` of module `{}`: a host holds its values but cannot \
                     build or open them.\n#[derive(Clone, Debug, PartialEq)]\npub struct {name}{g}(rt::HostValue{phantom});\n\
                     \nimpl{gb} rt::Codec for {name}{g} {{\n    fn encode(&self) -> rt::HostValue {{\n        self.0.clone()\n    }}\n\n    \
                     fn decode(value: rt::HostValue) -> Result<Self, rt::DecodeError> {{\n        \
                     rt::codec::opaque(value, {key:?}).map({ctor})\n    }}\n}}\n",
                    decl.name,
                    names::comment(&decl.module),
                    g = angle(&generics),
                    gb = angle(&generics),
                );
            }
            TypeBody::Union { type_params, alternatives: Some(alts) } => {
                let (generics, vars, _) = self.type_params(type_params, &[]);
                let mut used = BTreeSet::new();
                for f in alts.iter().flat_map(|a| &a.fields) {
                    walk(&f.ty, &mut |t| {
                        if let Type::Var { name } = t {
                            used.insert(name.clone());
                        }
                    });
                }
                let unused: Vec<&String> =
                    type_params.iter().filter(|p| !used.contains(*p)).map(|p| &vars[p]).collect();
                let mut variants = Scope::with(["__Phantom"]);
                let mut body = String::new();
                let mut enc = String::new();
                let mut dec = String::new();
                for alt in alts {
                    let v =
                        variants.claim(&names::identifier(&alt.name, Case::Pascal, RUST_RESERVED));
                    let named =
                        !alt.fields.is_empty() && alt.fields.iter().all(|f| f.name.is_some());
                    let mut fscope = Scope::new();
                    let mut fnames = Vec::new();
                    let mut ftys = Vec::new();
                    for (i, f) in alt.fields.iter().enumerate() {
                        fnames.push(if named {
                            fscope.claim(&names::field(
                                f.name.as_deref(),
                                i,
                                Case::Snake,
                                RUST_RESERVED,
                            ))
                        } else {
                            format!("f{i}")
                        });
                        let mut ty = self
                            .field_ty(f, &vars)
                            .map_err(|r| unsupported(format!("{}: {r}", alt.name)))?;
                        if self.boxed(key, &f.ty) {
                            ty = format!("Box<{ty}>");
                        }
                        ftys.push(ty);
                    }
                    let sig = alt
                        .fields
                        .iter()
                        .map(|f| {
                            let t = f.written.clone().unwrap_or_else(|| f.ty.to_string());
                            f.name.as_ref().map_or(t.clone(), |n| format!("{n}: {t}"))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let telos = if alt.fields.is_empty() {
                        alt.name.clone()
                    } else {
                        format!("{}({sig})", alt.name)
                    };
                    let _ = writeln!(body, "    /// `{telos}`.");
                    let pattern;
                    let build;
                    if alt.fields.is_empty() {
                        let _ = writeln!(body, "    {v},");
                        pattern = format!("Self::{v}");
                        build = format!("Self::{v}");
                    } else if named {
                        body.push_str(&format!("    {v} {{\n"));
                        for (f, (n, t)) in alt.fields.iter().zip(fnames.iter().zip(&ftys)) {
                            let _ = writeln!(
                                body,
                                "        /// `{}`.",
                                f.name.as_deref().unwrap_or_default()
                            );
                            let _ = writeln!(body, "        {n}: {t},");
                        }
                        body.push_str("    },\n");
                        pattern = format!("Self::{v} {{ {} }}", fnames.join(", "));
                        build = format!(
                            "Self::{v} {{ {} }}",
                            fnames
                                .iter()
                                .enumerate()
                                .map(|(i, n)| format!(
                                    "{n}: rt::codec::field(f{i}, {:?})?",
                                    format!(
                                        "{}.{}",
                                        alt.name,
                                        alt.fields[i].name.as_deref().unwrap_or_default()
                                    )
                                ))
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                    } else {
                        let _ = writeln!(body, "    {v}({}),", ftys.join(", "));
                        pattern = format!("Self::{v}({})", fnames.join(", "));
                        build = format!(
                            "Self::{v}({})",
                            (0..fnames.len())
                                .map(|i| format!(
                                    "rt::codec::field(f{i}, {:?})?",
                                    format!("{}.{i}", alt.name)
                                ))
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                    }
                    let values: Vec<String> =
                        fnames.iter().map(|n| format!("{n}.encode()")).collect();
                    let _ = writeln!(
                        enc,
                        "            {pattern} => rt::codec::union_value({:?}, {:?}, vec![{}]),",
                        alt.owner,
                        alt.name,
                        values.join(", ")
                    );
                    let n = alt.fields.len();
                    let locals: Vec<String> = (0..n).map(|i| format!("f{i}")).collect();
                    let _ = write!(
                        dec,
                        "            ({:?}, {:?}) => {{\n                let [{}] = rt::codec::fields::<{n}>(fields, {:?})?;\n                Ok({build})\n            }}\n",
                        alt.owner,
                        alt.name,
                        locals.join(", "),
                        alt.name,
                    );
                }
                if !unused.is_empty() {
                    let _ = write!(
                        body,
                        "    #[doc(hidden)]\n    __Phantom(::std::convert::Infallible, ::std::marker::PhantomData<fn() -> ({},)>),\n",
                        unused.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                    );
                    enc.push_str("            Self::__Phantom(never, _) => match *never {},\n");
                }
                let bounds: Vec<String> =
                    generics.iter().map(|g| format!("{g}: rt::Codec")).collect();
                let _ = write!(
                    out,
                    "\n/// The union `{}` of module `{}`.\n#[derive(Clone, Debug, PartialEq)]\npub enum {name}{g} {{\n{body}}}\n\
                     \nimpl{b} rt::Codec for {name}{g} {{\n    fn encode(&self) -> rt::HostValue {{\n",
                    decl.name,
                    names::comment(&decl.module),
                    g = angle(&generics),
                    b = angle(&bounds),
                );
                if alts.is_empty() && unused.is_empty() {
                    out.push_str("        match *self {}\n    }\n");
                } else {
                    let _ = write!(out, "        match self {{\n{enc}        }}\n    }}\n");
                }
                let _ = write!(
                    out,
                    "\n    fn decode(value: rt::HostValue) -> Result<Self, rt::DecodeError> {{\n        \
                     let (owner, tag, fields) = rt::codec::union(value, {key:?})?;\n        \
                     match (owner.as_str(), tag.as_str()) {{\n{dec}            \
                     _ => Err(rt::DecodeError::described({key:?}, format!(\"{{owner}}.{{tag}}\"))),\n        \
                     }}\n    }}\n}}\n"
                );
            }
        }
        Ok(())
    }

    fn record(&self, out: &mut String, shape: &Shape) -> Result<(), GenerateError> {
        let Type::Record { fields, .. } = &shape.key else { return Ok(()) };
        let mut vars_order = Vec::new();
        walk(&shape.key, &mut |t| {
            if let Type::Var { name } = t
                && !vars_order.contains(name)
            {
                vars_order.push(name.clone());
            }
        });
        let mut scope = self.generic_scope();
        let mut vars = Vars::new();
        let mut generics = Vec::new();
        for (i, v) in vars_order.iter().enumerate() {
            let g = scope.claim(&format!("T{i}"));
            vars.insert(v.clone(), g.clone());
            generics.push(g);
        }
        let mut fscope = Scope::new();
        let mut body = String::new();
        let mut enc = Vec::new();
        let mut build = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            let n = fscope.claim(&names::identifier(&f.name, Case::Snake, RUST_RESERVED));
            let ty = self.ty(&f.ty, &vars).map_err(|r| GenerateError::Unsupported {
                entry: None,
                reason: format!("record field {}: {r}", f.name),
            })?;
            let _ = writeln!(body, "    /// `{}`.\n    pub {n}: {ty},", f.name);
            enc.push(format!("({:?}, self.{n}.encode())", f.name));
            build.push(format!("{n}: rt::codec::field(f{i}, {:?})?", f.name));
        }
        let telos = denormalized(&shape.key);
        let bounds: Vec<String> = generics.iter().map(|g| format!("{g}: rt::Codec")).collect();
        let locals: Vec<String> = (0..fields.len()).map(|i| format!("f{i}")).collect();
        let labels: Vec<String> = fields.iter().map(|f| format!("{:?}", f.name)).collect();
        let _ = write!(
            out,
            "\n/// The record `{telos}`.\n#[derive(Clone, Debug, PartialEq)]\npub struct {name}{g} {{\n{body}}}\n\
             \nimpl{b} rt::Codec for {name}{g} {{\n    fn encode(&self) -> rt::HostValue {{\n        \
             rt::codec::record_value([{}])\n    }}\n\n    \
             fn decode(value: rt::HostValue) -> Result<Self, rt::DecodeError> {{\n        \
             let [{}] = rt::codec::record(value, {:?}, [{}])?;\n        Ok(Self {{ {} }})\n    }}\n}}\n",
            enc.join(", "),
            locals.join(", "),
            telos,
            labels.join(", "),
            build.join(", "),
            name = shape.name,
            g = angle(&generics),
            b = angle(&bounds),
        );
        Ok(())
    }

    fn error(&self, out: &mut String, key: &str) -> Result<(), GenerateError> {
        let e = &self.contract.errors[key];
        let name = &self.decl[key];
        let named = !e.fields.is_empty() && e.fields.iter().all(|f| f.name.is_some());
        let mut fscope = Scope::new();
        let mut fields = Vec::new();
        for (i, f) in e.fields.iter().enumerate() {
            let n = if named {
                fscope.claim(&names::field(f.name.as_deref(), i, Case::Snake, RUST_RESERVED))
            } else {
                i.to_string()
            };
            let mut ty = self.field_ty(f, &Vars::new()).map_err(|r| {
                GenerateError::Unsupported { entry: None, reason: format!("error {key}: {r}") }
            })?;
            if self.boxed(key, &f.ty) {
                ty = format!("Box<{ty}>");
            }
            fields.push((n, ty, f));
        }
        let sig = e
            .fields
            .iter()
            .map(|f| {
                let t = f.written.clone().unwrap_or_else(|| f.ty.to_string());
                f.name.as_ref().map_or(t.clone(), |n| format!("{n}: {t}"))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let telos = if e.fields.is_empty() { e.name.clone() } else { format!("{}({sig})", e.name) };
        let _ = write!(
            out,
            "\n/// The error `{telos}` of module `{}`.\n#[derive(Clone, Debug, PartialEq)]\n",
            names::comment(&e.module)
        );
        let n = fields.len();
        let build = if fields.is_empty() {
            let _ = writeln!(out, "pub struct {name};");
            "Self".to_owned()
        } else if named {
            let _ = writeln!(out, "pub struct {name} {{");
            for (n, ty, f) in &fields {
                let _ = writeln!(
                    out,
                    "    /// `{}`.\n    pub {n}: {ty},",
                    f.name.as_deref().unwrap_or_default()
                );
            }
            out.push_str("}\n");
            format!(
                "Self {{ {} }}",
                fields
                    .iter()
                    .enumerate()
                    .map(|(i, (n, _, _))| format!(
                        "{n}: rt::codec::field(f{i}, {:?})?",
                        format!("{key}.{n}")
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            let tys: Vec<String> = fields.iter().map(|(_, t, _)| format!("pub {t}")).collect();
            let _ = writeln!(out, "pub struct {name}({});", tys.join(", "));
            format!(
                "Self({})",
                (0..n)
                    .map(|i| format!("rt::codec::field(f{i}, {:?})?", format!("{key}.{i}")))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let values: Vec<String> =
            fields.iter().map(|(n, _, _)| format!("self.{n}.encode()")).collect();
        let locals: Vec<String> = (0..n).map(|i| format!("f{i}")).collect();
        let _ = write!(
            out,
            "\nimpl rt::Codec for {name} {{\n    fn encode(&self) -> rt::HostValue {{\n        \
             rt::codec::error_value({key:?}, vec![{}])\n    }}\n\n    \
             fn decode(value: rt::HostValue) -> Result<Self, rt::DecodeError> {{\n        \
             let (tag, fields) = rt::codec::error(value, {key:?})?;\n        \
             if tag != {key:?} {{\n            return Err(rt::DecodeError::described({key:?}, tag));\n        }}\n        \
             let [{}] = rt::codec::fields::<{n}>(fields, {key:?})?;\n        Ok({build})\n    }}\n}}\n",
            values.join(", "),
            locals.join(", "),
        );
        display(out, name);
        Ok(())
    }

    fn error_enum(&self, out: &mut String, set: &[String], name: &str) {
        let telos = set.join(" | ");
        let _ = write!(
            out,
            "\n/// One of the errors `{telos}`.\n#[derive(Clone, Debug, PartialEq)]\npub enum {name} {{\n"
        );
        for k in set {
            let v = &self.decl[k];
            let _ = writeln!(out, "    /// `{k}`.\n    {v}({v}),");
        }
        out.push_str("}\n");
        let enc: String = set
            .iter()
            .map(|k| format!("            Self::{v}(e) => e.encode(),\n", v = self.decl[k]))
            .collect();
        let dec: String = set
            .iter()
            .map(|k| {
                format!(
                    "            {k:?} => {v}::decode(value).map(Self::{v}),\n",
                    v = self.decl[k]
                )
            })
            .collect();
        let _ = write!(
            out,
            "\nimpl rt::Codec for {name} {{\n    fn encode(&self) -> rt::HostValue {{\n        match self {{\n{enc}        }}\n    }}\n\n    \
             fn decode(value: rt::HostValue) -> Result<Self, rt::DecodeError> {{\n        \
             let (tag, fields) = rt::codec::error(value, {telos:?})?;\n        \
             let value = rt::codec::error_value(&tag, fields);\n        match tag.as_str() {{\n{dec}            \
             _ => Err(rt::DecodeError::described({telos:?}, tag)),\n        }}\n    }}\n}}\n"
        );
        for k in set {
            let v = &self.decl[k];
            let _ = write!(
                out,
                "\nimpl From<{v}> for {name} {{\n    fn from(error: {v}) -> Self {{\n        Self::{v}(error)\n    }}\n}}\n"
            );
        }
        display(out, name);
    }
}

/// `Display` (the Telos rendering) and `Error` for an error type.
fn display(out: &mut String, name: &str) {
    let _ = write!(
        out,
        "\nimpl ::std::fmt::Display for {name} {{\n    \
         fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {{\n        \
         ::std::fmt::Display::fmt(&rt::Codec::encode(self), f)\n    }}\n}}\n\
         \nimpl ::std::error::Error for {name} {{}}\n"
    );
}

/// The module's doc comment.
fn module_doc(c: &Contract) -> String {
    format!(
        "\n//! Host bindings for the Telos script `{}` (`telos bind --target rust`).\n//!\n\
         //! Load it with [`Script::load`], passing the sources of [`MODULES`]; call an entry\n\
         //! with the `Script` method of its name. Entries with requirements take a `host`\n\
         //! that implements the traits of their effects. The generated code needs the\n\
         //! `telos-host` crate.\n\n",
        names::comment(&c.module)
    )
}

/// The name of the dispatch function of the effect named `name` in Rust.
fn dispatcher(name: &str) -> String {
    let mut words = vec!["dispatch".to_owned()];
    words.extend(names::words(name));
    names::from_words(&words, Case::Snake, RUST_RESERVED)
}

/// `<a, b>`, or nothing.
fn angle(items: &[String]) -> String {
    if items.is_empty() { String::new() } else { format!("<{}>", items.join(", ")) }
}

fn unbound(var: &str) -> String {
    format!("the type variable {var} is not bound here")
}

fn sorted(errors: &[String]) -> Vec<String> {
    let set: BTreeSet<&String> = errors.iter().collect();
    set.into_iter().cloned().collect()
}

/// Visit `t` and every type inside it.
fn walk(t: &Type, f: &mut impl FnMut(&Type)) {
    f(t);
    match t {
        Type::Tuple { items } => items.iter().for_each(|t| walk(t, f)),
        Type::List { item } | Type::Option { item } => walk(item, f),
        Type::Result { ok, .. } => walk(ok, f),
        Type::Record { fields, .. } => fields.iter().for_each(|x| walk(&x.ty, f)),
        Type::Named { args, .. } => args.iter().for_each(|t| walk(t, f)),
        Type::Function { params, result, .. } => {
            params.iter().for_each(|t| walk(t, f));
            walk(result, f);
        }
        _ => {}
    }
}

/// The unions and errors `t` holds without a list between (a `Vec` is an
/// indirection; everything else is stored inline).
fn contains(t: &Type, out: &mut BTreeSet<String>) {
    match t {
        Type::Tuple { items } => items.iter().for_each(|t| contains(t, out)),
        Type::Option { item } => contains(item, out),
        Type::Result { ok, errors } => {
            contains(ok, out);
            out.extend(errors.iter().cloned());
        }
        Type::Error { errors } => out.extend(errors.iter().cloned()),
        Type::Record { fields, .. } => fields.iter().for_each(|x| contains(&x.ty, out)),
        Type::Named { reference, args } => {
            out.insert(reference.clone());
            args.iter().for_each(|t| contains(t, out));
        }
        _ => {}
    }
}

/// A record with its variables renamed `0`, `1`, ... by first appearance, and the
/// original names in that order.
fn normalize(t: &Type) -> (Type, Vec<String>) {
    fn go(t: &Type, vars: &mut Vec<String>) -> Type {
        match t {
            Type::Var { name } => {
                let i = vars.iter().position(|v| v == name).unwrap_or_else(|| {
                    vars.push(name.clone());
                    vars.len() - 1
                });
                Type::Var { name: i.to_string() }
            }
            Type::Tuple { items } => {
                Type::Tuple { items: items.iter().map(|t| go(t, vars)).collect() }
            }
            Type::List { item } => Type::List { item: Box::new(go(item, vars)) },
            Type::Option { item } => Type::Option { item: Box::new(go(item, vars)) },
            Type::Result { ok, errors } => {
                Type::Result { ok: Box::new(go(ok, vars)), errors: errors.clone() }
            }
            Type::Record { fields, rest } => Type::Record {
                fields: fields
                    .iter()
                    .map(|f| {
                        let mut f = f.clone();
                        f.ty = go(&f.ty, vars);
                        f
                    })
                    .collect(),
                rest: rest.clone(),
            },
            Type::Named { reference, args } => Type::Named {
                reference: reference.clone(),
                args: args.iter().map(|t| go(t, vars)).collect(),
            },
            other => other.clone(),
        }
    }
    let mut vars = Vec::new();
    let key = go(t, &mut vars);
    (key, vars)
}

/// A normalized record in Telos syntax, its variables written `T0`, `T1`, ...
fn denormalized(t: &Type) -> String {
    let text = t.to_string();
    // Variables print as their names (`0`), which only occur as variables here.
    let mut out = String::new();
    let mut prev_ident = false;
    for ch in text.chars() {
        if ch.is_ascii_digit() && !prev_ident {
            out.push('T');
        }
        prev_ident = ch.is_alphanumeric() || ch == '_';
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_option_must_be_a_snake_identifier() {
        assert_eq!(dispatcher("Store"), "dispatch_store");
        assert_eq!(angle(&[]), "");
        assert_eq!(angle(&["A".to_owned(), "B".to_owned()]), "<A, B>");
    }
}
