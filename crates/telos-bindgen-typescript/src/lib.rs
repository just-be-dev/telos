//! The `typescript` and `effect-ts` targets of `telos bind`: host bindings on the
//! telos-js runtime (`telos-js/bind`, `telos-js/bind/effect`).
//!
//! Both write one file, `index.ts`, holding:
//!
//! - the types that cross the boundary: aliases, unions (tagged objects with a
//!   constructor object of the same name), opaque types of other modules, errors;
//! - a codec per declaration (`Piece$`), checking each value both ways;
//! - an interface (`typescript`) or a `Context.Service` (`effect-ts`) per effect the
//!   host implements, and the dispatcher that answers its requests (`Store$d`);
//! - the bound program's interface, one method per entry, and `bind(program)`,
//!   which first compares the program's own host contract with the one embedded
//!   here, section by section (`checkContract`), so a stale binding is refused
//!   before anything runs.
//!
//! The `typescript` flavour returns plain values (`Promise` for entries that need
//! effects, with an `AbortSignal` that cancels the run and waits for its cleanup);
//! options and results are tagged objects. The `effect-ts` flavour returns Effects:
//! options and results are Effect's, an entry's `Result` and an operation's
//! `Result` answer use the error channel, errors are `Schema.TaggedError` classes,
//! and effects are services the entries require. See `docs/telos-bind.md`.
//!
//! Host names follow `telos_bindgen::names`. Names the generated code adds never
//! collide with them: imports start with `$` (`$t`, `$Effect`), codecs and
//! dispatchers end with `$`, `$c` or `$d`, locals start with `$`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use telos_bindgen::model::{Contract, Field, Operation, Start, Type, TypeBody};
use telos_bindgen::names::{self, Case, DeclarationNames, Scope, TYPESCRIPT_RESERVED};
use telos_bindgen::{Bindings, GenerateError, Generator, Input, OptionSpec, header};

/// The `typescript` target: Promise-based bindings.
#[derive(Clone, Copy, Debug, Default)]
pub struct TypeScript;

/// The `effect-ts` target: Effect bindings with services and typed errors.
#[derive(Clone, Copy, Debug, Default)]
pub struct EffectTs;

const OPTIONS: &[OptionSpec] = &[OptionSpec {
    name: "package",
    value: "SPECIFIER",
    description: "the telos-js package the bindings import (default telos-js)",
}];

impl Generator for TypeScript {
    fn target(&self) -> &'static str {
        "typescript"
    }

    fn description(&self) -> &'static str {
        "TypeScript host bindings on telos-js (Promises, AbortSignal, contract check)"
    }

    fn options(&self) -> &'static [OptionSpec] {
        OPTIONS
    }

    fn generate(&self, input: &Input<'_>) -> Result<Bindings, GenerateError> {
        generate(input, Flavor::Plain, self.target())
    }
}

impl Generator for EffectTs {
    fn target(&self) -> &'static str {
        "effect-ts"
    }

    fn description(&self) -> &'static str {
        "Effect host bindings on telos-js (services, typed errors, contract check)"
    }

    fn options(&self) -> &'static [OptionSpec] {
        OPTIONS
    }

    fn generate(&self, input: &Input<'_>) -> Result<Bindings, GenerateError> {
        generate(input, Flavor::Effect, self.target())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flavor {
    Plain,
    Effect,
}

fn generate(input: &Input<'_>, flavor: Flavor, target: &str) -> Result<Bindings, GenerateError> {
    let package = input.options.get("package").unwrap_or("telos-js");
    if package.is_empty() || package.contains(['"', '\\', '\n']) {
        return Err(GenerateError::InvalidOption {
            name: "package".to_owned(),
            reason: format!("`{package}` is not a module specifier"),
        });
    }
    let g = Gen::new(input.contract, flavor)?;
    let mut body = String::new();
    g.types(&mut body)?;
    g.errors(&mut body)?;
    g.effects(&mut body)?;
    g.entries(&mut body)?;
    let _ = writeln!(
        body,
        "/** The host contract these bindings were generated from (canonical JSON). */\n\
         const $contract: unknown = JSON.parse({});",
        js(input.contract.canonical())
    );

    let mut text = header(target, input.contract, "//");
    text.push('\n');
    match flavor {
        Flavor::Plain => {
            let _ = writeln!(text, "import * as $t from {};", js(&format!("{package}/bind")));
        }
        Flavor::Effect => {
            for (module, alias) in [
                ("Context", "$Context"),
                ("Effect", "$Effect"),
                ("Layer", "$Layer"),
                ("Option", "$Option"),
                ("Result", "$Result"),
                ("Schema", "$Schema"),
            ] {
                if body.contains(&format!("{alias}.")) {
                    let _ = writeln!(text, "import * as {alias} from \"effect/{module}\";");
                }
            }
            let _ =
                writeln!(text, "import * as $t from {};", js(&format!("{package}/bind/effect")));
        }
    }
    text.push('\n');
    text.push_str(&body);
    let mut out = Bindings::new();
    out.add("index.ts", text)?;
    Ok(out)
}

/// A JS string literal (JSON's escapes are JS's). U+2028 and U+2029, valid in a
/// string literal since ES2019, are escaped too, so no line terminator is raw.
fn js(s: &str) -> String {
    serde_json::to_string(s)
        .unwrap_or_else(|_| "\"\"".to_owned())
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Text for a `/** */` comment.
fn doc(s: &str) -> String {
    names::comment(s).replace("*/", "*\\/")
}

type Why = String;

fn unsupported(entry: Option<&str>, at: &str, why: &str) -> GenerateError {
    GenerateError::Unsupported {
        entry: entry.map(str::to_owned),
        reason: format!("{at}: {why} (the TypeScript targets cannot bind it)"),
    }
}

/// Type variables in scope: Telos name, TS type parameter, codec expression.
#[derive(Clone, Debug, Default)]
struct Env {
    vars: Vec<(String, String, String)>,
}

impl Env {
    fn get(&self, name: &str) -> Option<&(String, String, String)> {
        self.vars.iter().find(|(n, _, _)| n == name)
    }
}

struct Gen<'c> {
    c: &'c Contract,
    flavor: Flavor,
    /// Host names of effects, types and errors, by key.
    decl: BTreeMap<String, String>,
    /// The bound program's interface.
    api: String,
    /// `effect-ts`: the service holding the bound program.
    service: String,
    /// `effect-ts`: each required generic effect's instance (its arguments).
    instances: BTreeMap<String, Vec<Type>>,
}

/// Names a generated module must not take: what its signatures use unqualified.
const GLOBALS: &[&str] =
    &["Promise", "ReadonlyArray", "Readonly", "Record", "Object", "JSON", "Error", "AbortSignal"];

impl<'c> Gen<'c> {
    fn new(c: &'c Contract, flavor: Flavor) -> Result<Self, GenerateError> {
        let names = DeclarationNames::new(c);
        let mut scope = Scope::with(GLOBALS);
        let mut decl = BTreeMap::new();
        let keys = c.types.keys().chain(c.errors.keys()).chain(c.effects.keys());
        for key in keys {
            let id = names.identifier(key, Case::Pascal, TYPESCRIPT_RESERVED);
            decl.insert(key.clone(), scope.claim(&id));
        }
        let module = names::identifier(&c.module, Case::Pascal, TYPESCRIPT_RESERVED);
        let api = scope.claim(&module);
        let service = scope.claim(&format!("{module}Service"));
        let mut g = Self { c, flavor, decl, api, service, instances: BTreeMap::new() };
        if flavor == Flavor::Effect {
            g.instances = g.service_instances()?;
        }
        Ok(g)
    }

    fn name<'a>(&'a self, key: &'a str) -> &'a str {
        self.decl.get(key).map_or(key, String::as_str)
    }

    /// A declaration's type parameters as TS names, and the environment binding
    /// them (codecs `T$c`).
    fn params(&self, type_params: &[String]) -> (Vec<String>, Env) {
        let mut scope =
            Scope::with(self.decl.values().map(String::as_str).chain(GLOBALS.iter().copied()));
        let mut env = Env::default();
        let mut out = Vec::new();
        for p in type_params {
            let ts = scope.claim(&names::identifier(p, Case::Pascal, TYPESCRIPT_RESERVED));
            env.vars.push((p.clone(), ts.clone(), format!("{ts}$c")));
            out.push(ts);
        }
        (out, env)
    }

    // --- types and codecs -------------------------------------------------------

    fn ty(&self, t: &Type, env: &Env) -> Result<String, Why> {
        Ok(match t {
            Type::Int => "bigint".to_owned(),
            Type::Float => "number".to_owned(),
            Type::String => "string".to_owned(),
            Type::Bool => "boolean".to_owned(),
            Type::Unit => "undefined".to_owned(),
            Type::Never => "never".to_owned(),
            Type::Range => "$t.RangeValue".to_owned(),
            Type::Tuple { items } => format!("readonly [{}]", self.tys(items, env)?.join(", ")),
            Type::List { item } => format!("ReadonlyArray<{}>", self.ty(item, env)?),
            Type::Option { item } => match self.flavor {
                Flavor::Plain => format!("$t.Option<{}>", self.ty(item, env)?),
                Flavor::Effect => format!("$Option.Option<{}>", self.ty(item, env)?),
            },
            Type::Result { ok, errors } => match self.flavor {
                Flavor::Plain => {
                    format!("$t.Result<{}, {}>", self.ty(ok, env)?, self.error_union(errors))
                }
                Flavor::Effect => {
                    format!("$Result.Result<{}, {}>", self.ty(ok, env)?, self.error_union(errors))
                }
            },
            Type::Error { errors } => self.error_union(errors),
            Type::Record { fields, rest } => {
                if rest.is_some() {
                    return Err("an open record has no host type".to_owned());
                }
                if fields.is_empty() {
                    return Ok("Record<never, never>".to_owned());
                }
                let hosts = record_names(fields.iter().map(|f| f.name.as_str()));
                let parts: Result<Vec<String>, Why> = fields
                    .iter()
                    .zip(&hosts)
                    .map(|(f, h)| Ok(format!("readonly {h}: {}", self.ty(&f.ty, env)?)))
                    .collect();
                format!("{{ {} }}", parts?.join("; "))
            }
            Type::Named { reference, args } => {
                let name = self.name(reference);
                if args.is_empty() || self.is_opaque(reference) {
                    name.to_owned()
                } else {
                    format!("{name}<{}>", self.tys(args, env)?.join(", "))
                }
            }
            Type::Var { name } => env.get(name).map_or("$t.Value".to_owned(), |v| v.1.clone()),
            Type::Function { .. } => return Err("a function has no host value".to_owned()),
            Type::Capability { effect } => {
                return Err(format!("the effect {effect} used as a value has no host value"));
            }
            Type::View { name } => return Err(format!("the view {name} has no host value")),
            Type::Internal { text, .. } => return Err(format!("`{text}` has no host value")),
            Type::Unknown => return Err("a type the checker did not establish".to_owned()),
        })
    }

    fn tys(&self, items: &[Type], env: &Env) -> Result<Vec<String>, Why> {
        items.iter().map(|t| self.ty(t, env)).collect()
    }

    fn error_union(&self, errors: &[String]) -> String {
        if errors.is_empty() {
            return "never".to_owned();
        }
        errors.iter().map(|k| self.name(k)).collect::<Vec<_>>().join(" | ")
    }

    fn is_opaque(&self, key: &str) -> bool {
        matches!(
            self.c.types.get(key).map(|d| &d.body),
            Some(TypeBody::Union { alternatives: None, .. })
        )
    }

    fn codec(&self, t: &Type, env: &Env) -> Result<String, Why> {
        Ok(match t {
            Type::Int => "$t.int".to_owned(),
            Type::Float => "$t.float".to_owned(),
            Type::String => "$t.string".to_owned(),
            Type::Bool => "$t.bool".to_owned(),
            Type::Unit => "$t.unit".to_owned(),
            Type::Never => "$t.never".to_owned(),
            Type::Range => "$t.range".to_owned(),
            Type::List { item } => format!("$t.list({})", self.codec(item, env)?),
            Type::Option { item } => format!("$t.option({})", self.codec(item, env)?),
            Type::Result { ok, errors } => {
                format!("$t.result({}, {})", self.codec(ok, env)?, self.errors_codec(errors))
            }
            Type::Error { errors } => self.errors_codec(errors),
            Type::Tuple { items } => {
                let ts = self.ty(t, env)?;
                let codecs: Vec<String> =
                    items.iter().map(|i| self.codec(i, env)).collect::<Result<_, _>>()?;
                let n = items.len();
                let enc: Vec<String> = codecs
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("{c}.encode(i[{i}], p + \"[{i}]\")"))
                    .collect();
                let dec: Vec<String> = codecs
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("{c}.decode(i[{i}], p + \"[{i}]\")"))
                    .collect();
                format!(
                    "$t.codec<{ts}>({desc}, (u, p) => {{ const i = $t.items(u, {n}, p); return $t.tuple([{enc}]); }}, (v, p) => {{ const i = $t.tupleItems(v, {n}, p); return [{dec}]; }})",
                    desc = js(&t.to_string()),
                    enc = enc.join(", "),
                    dec = dec.join(", "),
                )
            }
            Type::Record { fields, .. } => {
                let ts = self.ty(t, env)?;
                let hosts = record_names(fields.iter().map(|f| f.name.as_str()));
                let mut enc = Vec::new();
                let mut dec = Vec::new();
                for (f, h) in fields.iter().zip(&hosts) {
                    let c = self.codec(&f.ty, env)?;
                    enc.push(format!("[{}, {}, {c}]", js(&f.name), js(h)));
                    dec.push(format!(
                        "{h}: {c}.decode(f[{}], p + {})",
                        js(&f.name),
                        js(&format!(".{h}"))
                    ));
                }
                let names: Vec<String> = fields.iter().map(|f| js(&f.name)).collect();
                format!(
                    "$t.codec<{ts}>({desc}, (u, p) => $t.encodeRecord(u, p, [{enc}]), (v, p) => {{ const f = $t.recordFields(v, [{names}], p); return {{ {dec} }}; }})",
                    desc = js(&t.to_string()),
                    enc = enc.join(", "),
                    names = names.join(", "),
                    dec = dec.join(", "),
                )
            }
            Type::Named { reference, args } => {
                let name = self.name(reference);
                if args.is_empty() || self.is_opaque(reference) {
                    format!("{name}$")
                } else {
                    let codecs: Vec<String> =
                        args.iter().map(|a| self.codec(a, env)).collect::<Result<_, _>>()?;
                    format!("{name}$({})", codecs.join(", "))
                }
            }
            Type::Var { name } => env.get(name).map_or("$t.raw".to_owned(), |v| v.2.clone()),
            other => return Err(self.ty(other, env).err().unwrap_or_default()),
        })
    }

    fn errors_codec(&self, errors: &[String]) -> String {
        let cases: Vec<String> = errors.iter().map(|k| format!("{}$", self.name(k))).collect();
        format!("$t.errors<{}>({})", self.error_union(errors), cases.join(", "))
    }

    /// A field's TS type and codec: the alias it was written with, when that is one
    /// alias without parameters (`sku: Sku`), else its type's.
    fn field(&self, f: &Field, env: &Env) -> Result<(String, String), Why> {
        if let Some(key) = f.written_alias(self.c)
            && let Some(TypeBody::Alias { type_params, .. }) =
                self.c.types.get(key).map(|d| &d.body)
            && type_params.is_empty()
        {
            let n = self.name(key);
            return Ok((n.to_owned(), format!("{n}$")));
        }
        Ok((self.ty(&f.ty, env)?, self.codec(&f.ty, env)?))
    }

    /// An operation answer's TS type and codec (the written alias when there is one).
    fn answer(&self, op: &Operation, env: &Env) -> Result<(String, String), Why> {
        let f = Field { name: None, ty: op.answer.clone(), written: op.written_answer.clone() };
        self.field(&f, env)
    }

    // --- declarations -------------------------------------------------------------

    fn types(&self, out: &mut String) -> Result<(), GenerateError> {
        for (key, d) in &self.c.types {
            let name = self.name(key);
            let at = format!("type {key}");
            let fail = |why: Why| unsupported(None, &at, &why);
            match &d.body {
                TypeBody::Alias { type_params, target } => {
                    let (params, env) = self.params(type_params);
                    let ty = self.ty(target, &env).map_err(fail)?;
                    let codec = self.codec(target, &env).map_err(fail)?;
                    let _ = writeln!(
                        out,
                        "/** The alias `{}` (module `{}`). */",
                        doc(key),
                        doc(&d.module)
                    );
                    let _ = writeln!(out, "export type {name}{} = {ty};", generics(&params));
                    self.decl_codec(out, name, key, &params, &codec);
                }
                TypeBody::Union { type_params, alternatives: None } => {
                    let (params, _) = self.params(type_params);
                    let _ = writeln!(
                        out,
                        "/** `{}`: opaque, held by the host but not built or opened. */",
                        doc(key)
                    );
                    let _ = writeln!(
                        out,
                        "export type {name}{} = $t.Opaque<{}>;",
                        generics(&params),
                        js(key)
                    );
                    let _ = writeln!(out, "export const {name}$ = $t.opaque({});\n", js(key));
                }
                TypeBody::Union { type_params, alternatives: Some(alts) } => {
                    let (params, env) = self.params(type_params);
                    let full = format!("{name}{}", generics(&params));
                    let mut ctor_scope = Scope::new();
                    let mut members = Vec::new();
                    let mut ctors = Vec::new();
                    let mut enc = Vec::new();
                    let mut dec = Vec::new();
                    let desc = js(key);
                    for alt in alts {
                        let ctor = ctor_scope.claim(&names::identifier(
                            &alt.name,
                            Case::Pascal,
                            TYPESCRIPT_RESERVED,
                        ));
                        let fields = field_names(&alt.fields);
                        let mut typed = Vec::new();
                        let mut codecs = Vec::new();
                        for f in &alt.fields {
                            let (t, c) = self
                                .field(f, &env)
                                .map_err(|w| fail(format!("constructor {}: {w}", alt.name)))?;
                            typed.push(t);
                            codecs.push(c);
                        }
                        let tag = js(&alt.name);
                        let mut member = format!("{{ readonly _tag: {tag}");
                        for (f, t) in fields.iter().zip(&typed) {
                            let _ = write!(member, "; readonly {f}: {t}");
                        }
                        member.push_str(" }");
                        members.push(member);
                        if alt.fields.is_empty() {
                            let of = if params.is_empty() {
                                name.to_owned()
                            } else {
                                format!("{name}<{}>", vec!["never"; params.len()].join(", "))
                            };
                            ctors.push(format!("  {ctor}: $t.freeze<{of}>({{ _tag: {tag} }}),"));
                        } else {
                            let args: Vec<String> = fields
                                .iter()
                                .zip(&typed)
                                .map(|(f, t)| format!("{f}: {t}"))
                                .collect();
                            ctors.push(format!(
                                "  {ctor}: {}({}): {full} => $t.freeze({{ _tag: {tag}, {} }}),",
                                generics(&params),
                                args.join(", "),
                                fields.join(", ")
                            ));
                        }
                        let encoded: Vec<String> = fields
                            .iter()
                            .zip(&codecs)
                            .map(|(f, c)| {
                                format!(
                                    "{c}.encode($t.prop(u, {}), p + {})",
                                    js(f),
                                    js(&format!(".{f}"))
                                )
                            })
                            .collect();
                        enc.push(format!(
                            "      case {tag}:\n        return $t.variant({}, {tag}, [{}]);",
                            js(&alt.owner),
                            encoded.join(", ")
                        ));
                        let decoded: Vec<String> = fields
                            .iter()
                            .zip(&codecs)
                            .enumerate()
                            .map(|(i, (f, c))| {
                                format!("{c}.decode(x[{i}], p + {})", js(&format!(".{f}")))
                            })
                            .collect();
                        let n = alt.fields.len();
                        let made = if alt.fields.is_empty() {
                            format!("{name}.{ctor}")
                        } else {
                            format!("{name}.{ctor}({})", decoded.join(", "))
                        };
                        let bound = if alt.fields.is_empty() { "" } else { "const x = " };
                        dec.push(format!(
                            "      case {}: {{\n        {bound}$t.fieldsOf(w, {n}, p, {desc});\n        return {made};\n      }}",
                            js(&format!("{} {}", alt.owner, alt.name)),
                        ));
                    }
                    let mut owners: Vec<&str> = alts.iter().map(|a| a.owner.as_str()).collect();
                    owners.sort_unstable();
                    owners.dedup();
                    let owners: Vec<String> = owners.iter().map(|o| js(o)).collect();
                    let _ = writeln!(
                        out,
                        "/** The union `{}` (module `{}`). */",
                        doc(key),
                        doc(&d.module)
                    );
                    if members.is_empty() {
                        let _ = writeln!(out, "export type {full} = never;");
                    } else {
                        let _ = writeln!(out, "export type {full} =");
                        for (i, m) in members.iter().enumerate() {
                            let end = if i + 1 == members.len() { ";" } else { "" };
                            let _ = writeln!(out, "  | {m}{end}");
                        }
                    }
                    let _ = writeln!(out, "/** The constructors of `{}`. */", doc(key));
                    let _ = writeln!(out, "export const {name} = {{");
                    for c in &ctors {
                        let _ = writeln!(out, "{c}");
                    }
                    let _ = writeln!(out, "}};");
                    let codec = format!(
                        "$t.codec<{full}>(\n  {desc},\n  (u, p) => {{\n    switch ($t.tagOf(u, p, {desc})) {{\n{}\n      default:\n        throw $t.mismatch(p, {desc}, u);\n    }}\n  }},\n  (v, p) => {{\n    const w = $t.variantOf(v, [{}], p, {desc});\n    switch (w.family + \" \" + w.tag) {{\n{}\n      default:\n        throw $t.mismatch(p, {desc}, v);\n    }}\n  }},\n)",
                        enc.join("\n"),
                        owners.join(", "),
                        dec.join("\n"),
                    );
                    self.decl_codec(out, name, key, &params, &codec);
                }
            }
        }
        Ok(())
    }

    /// `Name$`: a lazy codec, or a function of the parameters' codecs.
    fn decl_codec(&self, out: &mut String, name: &str, key: &str, params: &[String], codec: &str) {
        if params.is_empty() {
            let _ = writeln!(
                out,
                "export const {name}$: $t.Codec<{name}> = $t.lazy({}, () =>\n{codec});\n",
                js(key)
            );
        } else {
            let args: Vec<String> =
                params.iter().map(|p| format!("{p}$c: $t.Codec<{p}>")).collect();
            let _ = writeln!(
                out,
                "export function {name}${g}({}): $t.Codec<{name}{g}> {{\n  return {codec};\n}}\n",
                args.join(", "),
                g = generics(params),
            );
        }
    }

    fn errors(&self, out: &mut String) -> Result<(), GenerateError> {
        let env = Env::default();
        // Codecs first: an Effect error class's schema may use another's codec.
        let mut classes = String::new();
        for (key, e) in &self.c.errors {
            let name = self.name(key);
            let at = format!("error {key}");
            let fields = field_names(&e.fields);
            let mut typed = Vec::new();
            let mut codecs = Vec::new();
            for f in &e.fields {
                let (t, c) = self.field(f, &env).map_err(|w| unsupported(None, &at, &w))?;
                typed.push(t);
                codecs.push(c);
            }
            let tag = js(name);
            let list: Vec<String> =
                fields.iter().zip(&codecs).map(|(f, c)| format!("[{}, {c}]", js(f))).collect();
            let decoded: Vec<String> = fields
                .iter()
                .zip(&codecs)
                .enumerate()
                .map(|(i, (f, c))| format!("{c}.decode(f[{i}], p + {})", js(&format!(".{f}"))))
                .collect();
            let made = match self.flavor {
                Flavor::Plain if e.fields.is_empty() => name.to_owned(),
                Flavor::Plain => format!("{name}({})", decoded.join(", ")),
                Flavor::Effect => {
                    let parts: Vec<String> =
                        fields.iter().zip(&decoded).map(|(f, d)| format!("{f}: {d}")).collect();
                    if parts.is_empty() {
                        format!("new {name}({{}})")
                    } else {
                        format!("new {name}({{ {} }})", parts.join(", "))
                    }
                }
            };
            let fparam = if e.fields.is_empty() { "_f, _p" } else { "f, p" };
            let codec = format!(
                "export const {name}$: $t.ErrorCodec<{name}> = $t.errorCodec({}, {tag}, () => [{}], ({fparam}) => {made});\n",
                js(key),
                list.join(", "),
            );
            let comment =
                format!("/** The error `{}` (module `{}`). */\n", doc(key), doc(&e.module));
            match self.flavor {
                Flavor::Plain => {
                    out.push_str(&comment);
                    let mut iface =
                        format!("export interface {name} {{\n  readonly _tag: {tag};\n");
                    for (f, t) in fields.iter().zip(&typed) {
                        let _ = writeln!(iface, "  readonly {f}: {t};");
                    }
                    iface.push_str("}\n");
                    out.push_str(&iface);
                    if e.fields.is_empty() {
                        let _ = writeln!(
                            out,
                            "export const {name}: {name} = $t.freeze({{ _tag: {tag} }});"
                        );
                    } else {
                        let args: Vec<String> =
                            fields.iter().zip(&typed).map(|(f, t)| format!("{f}: {t}")).collect();
                        let _ = writeln!(
                            out,
                            "export const {name} = ({}): {name} => $t.freeze({{ _tag: {tag}, {} }});",
                            args.join(", "),
                            fields.join(", ")
                        );
                    }
                    out.push_str(&codec);
                    out.push('\n');
                }
                Flavor::Effect => {
                    out.push_str(&codec);
                    classes.push_str(&comment);
                    let schemas: Vec<String> = fields
                        .iter()
                        .zip(&e.fields)
                        .zip(&codecs)
                        .map(|((f, field), c)| format!("{f}: {}", schema(&field.ty, c)))
                        .collect();
                    let _ = writeln!(
                        classes,
                        "export class {name} extends $Schema.TaggedError<\n  {name},\n  {{ readonly brand: unique symbol }}\n>()({tag}, {}) {{}}\n",
                        if schemas.is_empty() {
                            "{}".to_owned()
                        } else {
                            format!("{{ {} }}", schemas.join(", "))
                        }
                    );
                }
            }
        }
        if !classes.is_empty() {
            out.push('\n');
            out.push_str(&classes);
        }
        Ok(())
    }

    // --- effects ----------------------------------------------------------------------

    /// `effect-ts`: the one instance of each required generic effect the entries
    /// use (a service has one shape).
    fn service_instances(&self) -> Result<BTreeMap<String, Vec<Type>>, GenerateError> {
        let mut found: BTreeMap<String, (String, Vec<Type>, String)> = BTreeMap::new();
        for entry in &self.c.entries {
            for inst in &entry.instances {
                let shown: Vec<String> = inst
                    .args
                    .iter()
                    .map(|a| self.ty(a, &Env::default()).unwrap_or_else(|w| w))
                    .collect();
                let shown = shown.join(", ");
                if let Some((first, _, prior)) = found.get(&inst.effect) {
                    if *prior != shown {
                        return Err(GenerateError::Unsupported {
                            entry: Some(entry.name.clone()),
                            reason: format!(
                                "effect {} is used as {}<{shown}> here and as {}<{prior}> by {first}; an effect-ts service has one shape, so bind these entries in separate directories (--entry)",
                                inst.effect, inst.effect, inst.effect
                            ),
                        });
                    }
                } else {
                    found.insert(
                        inst.effect.clone(),
                        (entry.name.clone(), inst.args.clone(), shown),
                    );
                }
            }
        }
        Ok(found.into_iter().map(|(k, (_, args, _))| (k, args)).collect())
    }

    fn effects(&self, out: &mut String) -> Result<(), GenerateError> {
        for (key, e) in &self.c.effects {
            let name = self.name(key);
            let at = format!("effect {key}");
            let fail = |why: Why| unsupported(None, &at, &why);
            let required = self.c.entries.iter().any(|en| en.requires.contains(key));
            let (params, env) = match self.flavor {
                Flavor::Plain => self.params(&e.type_params),
                Flavor::Effect => {
                    if !required {
                        continue;
                    }
                    let mut env = Env::default();
                    if !e.type_params.is_empty() {
                        let Some(args) = self.instances.get(key) else {
                            return Err(fail(
                                "a generic effect required without its arguments".into(),
                            ));
                        };
                        for (p, a) in e.type_params.iter().zip(args) {
                            let ts = self.ty(a, &Env::default()).map_err(fail)?;
                            let c = self.codec(a, &Env::default()).map_err(fail)?;
                            env.vars.push((p.clone(), ts, c));
                        }
                    }
                    (Vec::new(), env)
                }
            };
            let mut method_scope = Scope::new();
            let mut methods = Vec::new();
            let mut cases = Vec::new();
            for op in &e.operations {
                let method = method_scope.claim(&names::identifier(
                    &op.name,
                    Case::Camel,
                    TYPESCRIPT_RESERVED,
                ));
                let at_op = |w: Why| fail(format!("operation {}: {w}", op.name));
                let params_names = field_names(&op.params);
                let mut typed = Vec::new();
                let mut codecs = Vec::new();
                for f in &op.params {
                    let (t, c) = self.field(f, &env).map_err(at_op)?;
                    typed.push(t);
                    codecs.push(c);
                }
                let (answer_ts, answer_codec) = self.answer(op, &env).map_err(at_op)?;
                let unit = matches!(op.answer, Type::Unit);
                let answer_codec = if unit { "$t.ignored".to_owned() } else { answer_codec };
                let owner = self.c.operation_owner(key, &op.name).unwrap_or(key);
                let from = if owner == key { String::new() } else { format!(" (from `{owner}`)") };
                let sig_params: Vec<String> = op
                    .params
                    .iter()
                    .map(|f| match &f.name {
                        Some(n) => format!("{n}: {}", f.ty),
                        None => f.ty.to_string(),
                    })
                    .collect();
                let comment = format!(
                    "  /** `{}({}) -> {}`{} */",
                    doc(&op.name),
                    doc(&sig_params.join(", ")),
                    doc(&op.answer.to_string()),
                    doc(&from)
                );
                let mut arg_scope = Scope::new();
                let args: Vec<String> = params_names.iter().map(|p| arg_scope.claim(p)).collect();
                let path = |p: &str| js(&format!("{}.{} {p}", e.name, op.name));
                let decoded: Vec<String> = args
                    .iter()
                    .zip(&codecs)
                    .enumerate()
                    .map(|(i, (a, c))| format!("{c}.decode($args[{i}], {})", path(a)))
                    .collect();
                match self.flavor {
                    Flavor::Plain => {
                        let context = arg_scope.claim("context");
                        let mut sig: Vec<String> =
                            args.iter().zip(&typed).map(|(a, t)| format!("{a}: {t}")).collect();
                        sig.push(format!("{context}: $t.OperationContext"));
                        let ret = if unit { "void".to_owned() } else { answer_ts };
                        methods.push(format!(
                            "{comment}\n  {method}({}): {ret} | Promise<{ret}>;",
                            sig.join(", ")
                        ));
                        let mut call_args = decoded.clone();
                        call_args.push("$context".to_owned());
                        cases.push(format!(
                            "      case {}:\n        return {answer_codec}.encode(await $handler.{method}({}), {});",
                            js(&op.name),
                            call_args.join(", "),
                            path("answer")
                        ));
                    }
                    Flavor::Effect => {
                        let sig: Vec<String> =
                            args.iter().zip(&typed).map(|(a, t)| format!("{a}: {t}")).collect();
                        let (ret, result_ok) = match &op.answer {
                            Type::Result { ok, errors } => {
                                let ok_f = Field { name: None, ty: (**ok).clone(), written: None };
                                let (ok_ts, _) = self.field(&ok_f, &env).map_err(at_op)?;
                                let ok_ts = if matches!(**ok, Type::Unit) {
                                    "void".to_owned()
                                } else {
                                    ok_ts
                                };
                                (
                                    format!(
                                        "$Effect.Effect<{ok_ts}, {}>",
                                        self.error_union(errors)
                                    ),
                                    true,
                                )
                            }
                            Type::Unit => ("$Effect.Effect<void>".to_owned(), false),
                            _ => (format!("$Effect.Effect<{answer_ts}>"), false),
                        };
                        // An operation without parameters is an Effect, not a thunk of one.
                        if sig.is_empty() {
                            methods.push(format!("{comment}\n  readonly {method}: {ret};"));
                        } else {
                            methods.push(format!(
                                "{comment}\n  readonly {method}: ({}) => {ret};",
                                sig.join(", ")
                            ));
                        }
                        let mut body = String::new();
                        let locals: Vec<String> =
                            (0..args.len()).map(|i| format!("$a{i}")).collect();
                        for (l, d) in locals.iter().zip(&decoded) {
                            let _ = writeln!(
                                body,
                                "        const {l} = yield* $t.attemptHost(() => {d});"
                            );
                        }
                        let call = if args.is_empty() {
                            format!("$service.{method}")
                        } else {
                            format!("$service.{method}({})", locals.join(", "))
                        };
                        let call =
                            if result_ok { format!("$t.answerResult({call})") } else { call };
                        let _ = writeln!(body, "        const $answer = yield* {call};");
                        let _ = write!(
                            body,
                            "        return yield* $t.attemptHost(() => {answer_codec}.encode($answer, {}));",
                            path("answer")
                        );
                        cases.push(format!("      case {}: {{\n{body}\n      }}", js(&op.name)));
                    }
                }
            }
            let args_line = if e.operations.iter().any(|op| !op.params.is_empty()) {
                "\n    const $args = $request.args;"
            } else {
                ""
            };
            match self.flavor {
                Flavor::Plain => {
                    let _ = writeln!(
                        out,
                        "/** What the host implements for the effect `{}` (module `{}`). */",
                        doc(key),
                        doc(&e.module)
                    );
                    let _ = writeln!(out, "export interface {name}{} {{", generics(&params));
                    for m in &methods {
                        let _ = writeln!(out, "{m}");
                    }
                    let _ = writeln!(out, "}}\n");
                    let mut args: Vec<String> =
                        params.iter().map(|p| format!("{p}$c: $t.Codec<{p}>")).collect();
                    args.push(format!("$handler: {name}{}", generics(&params)));
                    let _ = writeln!(
                        out,
                        "function {name}$d{}({}): $t.Dispatch {{\n  return async ($request, $context) => {{{args_line}\n    switch ($request.op) {{\n{}\n      default:\n        throw $t.unknownOperation($request);\n    }}\n  }};\n}}\n",
                        generics(&params),
                        args.join(", "),
                        cases.join("\n")
                    );
                }
                Flavor::Effect => {
                    let shape = if methods.is_empty() {
                        "{}".to_owned()
                    } else {
                        format!("{{\n{}\n}}", methods.join("\n"))
                    };
                    let _ = writeln!(
                        out,
                        "/**\n * The service implementing the effect `{}` (module `{}`). The entries that\n * use it require it.\n *\n * @effect-leakable-service\n */",
                        doc(key),
                        doc(&e.module)
                    );
                    let _ = writeln!(
                        out,
                        "export class {name} extends $Context.Service<{name}, {shape}>()({}) {{}}\n",
                        js(&format!("telos-bind/{}/{key}", self.c.module))
                    );
                    let _ = writeln!(
                        out,
                        "const {name}$d: $t.Dispatch<{name}> = ($request) =>\n  $Effect.gen(function* () {{\n    const $service = yield* {name};{args_line}\n    switch ($request.op) {{\n{}\n      default:\n        return yield* $t.unknownOperation($request);\n    }}\n  }});\n",
                        cases.join("\n")
                    );
                }
            }
        }
        Ok(())
    }

    // --- entries ----------------------------------------------------------------------

    fn entries(&self, out: &mut String) -> Result<(), GenerateError> {
        let env = Env::default();
        let mut scope = Scope::new();
        let mut members = Vec::new();
        let mut impls = Vec::new();
        for entry in &self.c.entries {
            let fail_at = |at: &str, w: Why| GenerateError::Unsupported {
                entry: Some(entry.name.clone()),
                reason: format!("{at}: {w} (the TypeScript targets cannot bind it)"),
            };
            let method =
                scope.claim(&names::identifier(&entry.name, Case::Camel, TYPESCRIPT_RESERVED));
            let mut params = Scope::new();
            let mut sig = Vec::new();
            let mut arrow = Vec::new();
            let mut encoded = Vec::new();
            for (i, f) in entry.params.iter().enumerate() {
                let host = params.claim(&names::field(
                    f.name.as_deref(),
                    i,
                    Case::Camel,
                    TYPESCRIPT_RESERVED,
                ));
                let (t, c) = self.field(f, &env).map_err(|w| {
                    fail_at(&format!("parameter {}", f.name.as_deref().unwrap_or("_")), w)
                })?;
                sig.push(format!("{host}: {t}"));
                arrow.push(host.clone());
                encoded.push(format!("{c}.encode({host}, {})", js(&host)));
            }
            let result = entry.result.clone().unwrap_or(Type::Unit);
            let result_f =
                Field { name: None, ty: result.clone(), written: entry.written_result.clone() };
            let (result_ts, result_codec) =
                self.field(&result_f, &env).map_err(|w| fail_at("result", w))?;
            let result_ts =
                if matches!(result, Type::Unit) { "void".to_owned() } else { result_ts };
            let comment = format!("  /** `{}` */", doc(&entry.signature));
            let runs = entry.start == Start::Start || !entry.requires.is_empty();
            match self.flavor {
                Flavor::Plain => {
                    let mut handlers_ty = Vec::new();
                    let mut dispatch = Vec::new();
                    let handlers = params.claim("handlers");
                    let options = params.claim("options");
                    if runs {
                        for key in &entry.requires {
                            let name = self.name(key);
                            let Some(e) = self.c.effects.get(key) else {
                                return Err(fail_at(
                                    &format!("effect {key}"),
                                    "not in the contract".into(),
                                ));
                            };
                            let mut args_ts = Vec::new();
                            let mut args_c = Vec::new();
                            if !e.type_params.is_empty() {
                                let Some(inst) = entry.instances.iter().find(|i| &i.effect == key)
                                else {
                                    return Err(fail_at(
                                        &format!("effect {key}"),
                                        "a generic effect required without its arguments".into(),
                                    ));
                                };
                                for a in &inst.args {
                                    args_ts.push(
                                        self.ty(a, &env)
                                            .map_err(|w| fail_at(&format!("effect {key}"), w))?,
                                    );
                                    args_c.push(
                                        self.codec(a, &env)
                                            .map_err(|w| fail_at(&format!("effect {key}"), w))?,
                                    );
                                }
                            }
                            handlers_ty
                                .push(format!("readonly {name}: {name}{}", generics(&args_ts)));
                            args_c.push(format!("{handlers}.{name}"));
                            dispatch.push(format!("{}: {name}$d({})", js(key), args_c.join(", ")));
                        }
                        let mut s = sig.clone();
                        let mut a = arrow.clone();
                        if !handlers_ty.is_empty() {
                            s.push(format!("{handlers}: {{ {} }}", handlers_ty.join("; ")));
                            a.push(handlers.clone());
                        }
                        s.push(format!("{options}?: $t.RunOptions"));
                        a.push(options.clone());
                        members.push(format!(
                            "{comment}\n  {method}({}): Promise<{result_ts}>;",
                            s.join(", ")
                        ));
                        impls.push(format!(
                            "    {method}: async ({}) =>\n      {result_codec}.decode(\n        await $t.runEntry($program, {}, [{}], {{ {} }}, {options}),\n        \"result\",\n      ),",
                            a.join(", "),
                            js(&entry.name),
                            encoded.join(", "),
                            dispatch.join(", ")
                        ));
                    } else {
                        members.push(format!(
                            "{comment}\n  {method}({}): {result_ts};",
                            sig.join(", ")
                        ));
                        let mut call = vec![js(&entry.name)];
                        call.extend(encoded.iter().cloned());
                        impls.push(format!(
                            "    {method}: ({}) => {result_codec}.decode($program.call({}), \"result\"),",
                            arrow.join(", "),
                            call.join(", ")
                        ));
                    }
                }
                Flavor::Effect => {
                    let (ok_ts, errs) = match &result {
                        Type::Result { ok, errors } => {
                            let ok_f = Field { name: None, ty: (**ok).clone(), written: None };
                            let (t, _) =
                                self.field(&ok_f, &env).map_err(|w| fail_at("result", w))?;
                            let t = if matches!(**ok, Type::Unit) { "void".to_owned() } else { t };
                            (t, format!("{} | ", self.error_union(errors)))
                        }
                        _ => (result_ts.clone(), String::new()),
                    };
                    let is_result = matches!(result, Type::Result { .. });
                    let services: Vec<&str> = entry.requires.iter().map(|k| self.name(k)).collect();
                    let r = if services.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", services.join(" | "))
                    };
                    let effect = format!(
                        "$Effect.Effect<{ok_ts}, {errs}$t.TelosRuntimeError | $t.TelosHostError{r}>"
                    );
                    // An entry without parameters is an Effect, not a thunk of one.
                    if sig.is_empty() {
                        members.push(format!("{comment}\n  readonly {method}: {effect};"));
                    } else {
                        members.push(format!(
                            "{comment}\n  readonly {method}: ({}) => {effect};",
                            sig.join(", ")
                        ));
                    }
                    let thunk = format!("() => [{}]", encoded.join(", "));
                    let inner = if runs {
                        let dispatch: Vec<String> = entry
                            .requires
                            .iter()
                            .map(|k| format!("{}: {}$d", js(k), self.name(k)))
                            .collect();
                        let decoded_ts = if is_result {
                            self.ty(&result, &env).map_err(|w| fail_at("result", w))?
                        } else {
                            result_ts.clone()
                        };
                        let r_ty = if services.is_empty() {
                            "never".to_owned()
                        } else {
                            services.join(" | ")
                        };
                        format!(
                            "$t.run<{decoded_ts}, {r_ty}>($program, {}, {thunk}, {{ {} }}, {result_codec})",
                            js(&entry.name),
                            dispatch.join(", ")
                        )
                    } else {
                        format!("$t.call($program, {}, {thunk}, {result_codec})", js(&entry.name))
                    };
                    let inner = if is_result { format!("$t.fromResult({inner})") } else { inner };
                    if arrow.is_empty() {
                        impls.push(format!("  {method}: {inner},"));
                    } else {
                        impls.push(format!("  {method}: ({}) =>\n    {inner},", arrow.join(", ")));
                    }
                }
            }
        }
        let api = &self.api;
        let module = doc(&self.c.module);
        match self.flavor {
            Flavor::Plain => {
                let _ =
                    writeln!(out, "/** The entries of `{module}`, bound to a checked program. */");
                let _ = writeln!(out, "export interface {api} {{\n{}\n}}\n", members.join("\n"));
                let _ = writeln!(
                    out,
                    "/**\n * Bind `program` (a telos-js Program of `{module}`): throws `ContractMismatch` when\n * its host contract differs from the one these bindings were generated from.\n */\nexport function bind($program: $t.Program): {api} {{\n  $t.checkContract($program, $contract);\n  const $api: {api} = {{\n{}\n  }};\n  return Object.freeze($api);\n}}\n",
                    impls.join("\n")
                );
            }
            Flavor::Effect => {
                let service = &self.service;
                let _ =
                    writeln!(out, "/** The entries of `{module}`, bound to a checked program. */");
                let _ = writeln!(out, "export interface {api} {{\n{}\n}}\n", members.join("\n"));
                let _ = writeln!(
                    out,
                    "const $api = ($program: $t.Program): {api} => ({{\n{}\n}});\n",
                    impls.join("\n")
                );
                let _ = writeln!(
                    out,
                    "/**\n * Bind `program` (a telos-js Program of `{module}`): fails with `ContractMismatch`\n * when its host contract differs from the one these bindings were generated from.\n */\nexport const bind = (\n  $program: $t.Program,\n): $Effect.Effect<{api}, $t.ContractMismatch | $t.TelosHostError> =>\n  $Effect.as($t.check($program, $contract), $api($program));\n"
                );
                let _ = writeln!(
                    out,
                    "/** The bound entries of `{module}` as a service. */\nexport class {service} extends $Context.Service<{service}, {api}>()({}) {{}}\n",
                    js(&format!("telos-bind/{}", self.c.module))
                );
                let _ = writeln!(
                    out,
                    "/** A layer binding `program` (see `bind`). */\nexport const layer = (\n  $program: $t.Program,\n): $Layer.Layer<{service}, $t.ContractMismatch | $t.TelosHostError> =>\n  $Layer.effect({service}, bind($program));\n"
                );
            }
        }
        Ok(())
    }
}

/// `<A, B>`, or nothing.
fn generics(params: &[String]) -> String {
    if params.is_empty() { String::new() } else { format!("<{}>", params.join(", ")) }
}

/// Host names of a record's fields: camelCase, distinct.
fn record_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut scope = Scope::with(["_tag"]);
    names.map(|n| scope.claim(&names::identifier(n, Case::Camel, TYPESCRIPT_RESERVED))).collect()
}

/// Host names of constructor, error or operation fields: camelCase or `_0`, distinct.
fn field_names(fields: &[Field]) -> Vec<String> {
    let mut scope = Scope::with(["_tag"]);
    fields
        .iter()
        .enumerate()
        .map(|(i, f)| {
            scope.claim(&names::field(f.name.as_deref(), i, Case::Camel, TYPESCRIPT_RESERVED))
        })
        .collect()
}

/// An Effect schema for an error field: Effect's own for the primitives, else one
/// checking with the field's codec.
fn schema(t: &Type, codec: &str) -> String {
    match t {
        Type::Int => "$Schema.BigInt".to_owned(),
        Type::Float => "$Schema.Number".to_owned(),
        Type::String => "$Schema.String".to_owned(),
        Type::Bool => "$Schema.Boolean".to_owned(),
        Type::Unit => "$Schema.Undefined".to_owned(),
        _ => format!("$t.schema({codec})"),
    }
}
