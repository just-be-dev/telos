//! Host values against the types a program declares: the façade's one check for entry
//! arguments and host answers, so the native CLI, the durable host and any embedder
//! refuse the same values with the same messages.
//!
//! The check follows the declarations, not a guess from the value: `Int`, the
//! fixed-width integers with their ranges (§2.3.9), `Float`,
//! `Bool`, `String` and `Unit`; tuples, `List<T>` and records (closed unless written
//! with `..R`, spec §2.3.2); `Option<T>` (also `T?`) and `Result<T, E>` with `E` an
//! error, an error set (§8.5), `A | B` or `Never`; `error` values with their declared
//! field types; aliases and tagged unions (with their type arguments, spreads and
//! recursion, §2.3.3–2.3.5), where a constructor must belong to the expected union
//! with its nominal identity. A name the façade cannot resolve to a declaration (a
//! type parameter, an effect) accepts any data value. A parameter without an
//! annotation is not checked here (the runtime's own checks still apply).
//!
//! Like the conversions in [`crate::value`], the check uses an explicit work stack.

use std::borrow::Cow;
use std::collections::HashMap;

use telos_ir::FixedInt;
use telos_ir::ast::{self, Alternative, Decl, TypeBody, TypeKind};

use crate::value::{Family, HostValue, Refused};

/// How many aliases and spreads one name may go through before the check gives up;
/// the checker already rejects cycles made only of aliases and spreads (§2.3.5).
const MAX_EXPANSION: usize = 64;

/// The declarations [`conforms`] needs, taken from the checked program.
#[derive(Clone, Debug, Default)]
pub(crate) struct Types {
    /// `type` declarations by name: aliases and tagged unions.
    decls: HashMap<String, ast::TypeDecl>,
    /// `error` declarations: the type of each field (`None` if not annotated).
    errors: HashMap<String, Vec<Option<ast::Type>>>,
    /// Named error sets, expanded to their member errors.
    sets: HashMap<String, Vec<String>>,
    /// Each effect's operations and their declared answer types (`None`: `Unit`).
    answers: HashMap<String, HashMap<String, Option<ast::Type>>>,
}

impl Types {
    pub(crate) fn of(program: &ast::Program) -> Self {
        let mut types = Self::default();
        let mut sets = HashMap::new();
        for decl in &program.decls {
            match decl {
                Decl::Type(t) => {
                    types.decls.insert(t.name.name.clone(), t.clone());
                }
                Decl::Error(e) => {
                    let fields = e.fields.iter().map(|f| f.ty.clone()).collect();
                    types.errors.insert(e.name.name.clone(), fields);
                }
                Decl::ErrorSet(s) => {
                    sets.insert(s.name.name.as_str(), s);
                }
                Decl::Effect(e) => {
                    let ops = e.cases.iter().map(|c| (c.name.name.clone(), c.answer.clone()));
                    types.answers.insert(e.name.name.clone(), ops.collect());
                }
                _ => {}
            }
        }
        for name in sets.keys() {
            let mut members = Vec::new();
            expand_set(&sets, name, &mut vec![(*name).to_owned()], &mut members);
            types.sets.insert((*name).to_owned(), members);
        }
        types
    }

    /// The declared answer type of `effect.op`: `None` if the façade does not know
    /// the operation (a machine's inline effect), `Some(None)` for `Unit`.
    pub(crate) fn answer(&self, effect: &str, op: &str) -> Option<Option<&ast::Type>> {
        self.answers.get(effect)?.get(op).map(Option::as_ref)
    }

    /// The unions that declare constructor `tag` themselves, sorted.
    pub(crate) fn unions_declaring(&self, tag: &str) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .decls
            .values()
            .filter(|t| match &t.body {
                TypeBody::Union(alts) => alts
                    .iter()
                    .any(|a| matches!(a, Alternative::Ctor { name, .. } if name.name == tag)),
                TypeBody::Alias(_) => false,
            })
            .map(|t| t.name.name.as_str())
            .collect();
        out.sort_unstable();
        out
    }

    /// Whether `union` (a union, or an alias of one) has a constructor `tag`, and the
    /// union that declares it.
    pub(crate) fn member_of(&self, union: &str, tag: &str) -> Option<String> {
        let mut work = vec![(union.to_owned(), 0)];
        while let Some((name, depth)) = work.pop() {
            if depth > MAX_EXPANSION {
                continue;
            }
            let Some(decl) = self.decls.get(&name) else { continue };
            match &decl.body {
                TypeBody::Alias(t) => {
                    if let TypeKind::Name { name, .. } = &t.kind {
                        work.push((name.name.clone(), depth + 1));
                    }
                }
                TypeBody::Union(alts) => {
                    for alt in alts {
                        match alt {
                            Alternative::Ctor { name: ctor, .. } if ctor.name == tag => {
                                return Some(name);
                            }
                            Alternative::Ctor { .. } => {}
                            Alternative::Spread(t) => {
                                if let TypeKind::Name { name, .. } = &t.kind {
                                    work.push((name.name.clone(), depth + 1));
                                }
                            }
                        }
                    }
                }
            }
        }
        None
    }

    /// Whether `name` is a declared `error`.
    pub(crate) fn is_error(&self, name: &str) -> bool {
        self.errors.contains_key(name)
    }

    /// Whether `name` is a declared `type`.
    pub(crate) fn is_type(&self, name: &str) -> bool {
        self.decls.contains_key(name)
    }
}

fn expand_set(
    sets: &HashMap<&str, &ast::ErrorSetDecl>,
    name: &str,
    visiting: &mut Vec<String>,
    out: &mut Vec<String>,
) {
    let Some(set) = sets.get(name) else { return };
    for member in &set.members {
        let member = member.name.name.as_str();
        if sets.contains_key(member) {
            if !visiting.iter().any(|v| v == member) {
                visiting.push(member.to_owned());
                expand_set(sets, member, visiting, out);
                visiting.pop();
            }
        } else if !out.iter().any(|m| m == member) {
            out.push(member.to_owned());
        }
    }
}

/// What one part of a value is checked against.
enum Expect<'t> {
    /// A type; `None` is `Unit` (an operation without `->`).
    Type(Option<Cow<'t, ast::Type>>),
    /// An error of the error set of a `Result` (`None`: no set written).
    Error(Option<Cow<'t, ast::Type>>),
}

/// Check that `value` has type `ty` (`None`: `Unit`); `what` names the value in the
/// refusal, e.g. `argument n of main`.
pub(crate) fn conforms(
    types: &Types,
    ty: Option<&ast::Type>,
    value: &HostValue,
    what: &str,
) -> Result<(), Refused> {
    let mut work = vec![(Expect::Type(ty.map(Cow::Borrowed)), value, 0usize)];
    while let Some((expect, value, depth)) = work.pop() {
        let ty = match expect {
            Expect::Type(Some(ty)) => ty,
            Expect::Type(None) => {
                if *value != HostValue::Unit {
                    return Err(Refused(format!("Expected Unit for {what}, got {value}")));
                }
                continue;
            }
            Expect::Error(row) => {
                let (tag, fields) = match value {
                    HostValue::Variant { family: Family::Error, tag, fields } => (tag, fields),
                    _ => {
                        let set = row.as_deref().map_or_else(|| "Never".into(), show_type);
                        return Err(Refused(format!(
                            "Expected an error of {set} for {what}, got {value}"
                        )));
                    }
                };
                match error_row(types, row.as_deref()) {
                    Row::Any => {}
                    Row::Names(names) if names.iter().any(|n| n == tag) => {}
                    Row::Names(names) => {
                        let set = if names.is_empty() { "Never".into() } else { names.join(" | ") };
                        return Err(Refused(format!(
                            "Expected an error of {set} for {what}, got {value}"
                        )));
                    }
                }
                if let Some(declared) = types.errors.get(tag.as_str()) {
                    for (field_ty, field) in declared.iter().zip(fields) {
                        if let Some(t) = field_ty {
                            work.push((Expect::Type(Some(Cow::Owned(t.clone()))), field, 0));
                        }
                    }
                }
                continue;
            }
        };
        let mismatch = || {
            let of = match value {
                HostValue::Variant { family: Family::Named(union), .. } => format!(" of {union}"),
                HostValue::Variant { family: Family::Error, .. } => " (an error)".into(),
                _ => String::new(),
            };
            Refused(format!("Expected {} for {what}, got {value}{of}", show_type(&ty)))
        };
        match &ty.kind {
            // A callable, a row spread or a full-row result (whose wrapping the row
            // decides, §5.8.1) is not checked against host data: accept it as before.
            TypeKind::Hole
            | TypeKind::Union(_)
            | TypeKind::Fn { .. }
            | TypeKind::Spread(_)
            | TypeKind::Full { .. } => {}
            TypeKind::Tuple(items) if items.is_empty() => {
                if *value != HostValue::Unit {
                    return Err(Refused(format!("Expected Unit for {what}, got {value}")));
                }
            }
            TypeKind::Tuple(items) => match value {
                HostValue::Tuple(values) if values.len() == items.len() => {
                    for (t, v) in items.iter().zip(values) {
                        work.push((Expect::Type(Some(Cow::Owned(t.clone()))), v, 0));
                    }
                }
                _ => {
                    return Err(Refused(format!(
                        "Expected a {}-tuple for {what}, got {value}",
                        items.len()
                    )));
                }
            },
            // A record needs its written fields; without `..R`, no others (§2.3.2).
            TypeKind::Record { fields, rest } => {
                let HostValue::Record(values) = value else {
                    return Err(Refused(format!("Expected a record for {what}, got {value}")));
                };
                for field in fields {
                    let Some(v) = values.get(field.name.as_str()) else {
                        return Err(Refused(format!(
                            "Expected field {} in {what}, got {value}",
                            field.name.as_str()
                        )));
                    };
                    work.push((Expect::Type(Some(Cow::Owned(field.ty.clone()))), v, 0));
                }
                if rest.is_none()
                    && let Some(extra) =
                        values.keys().find(|k| !fields.iter().any(|f| f.name.as_str() == *k))
                {
                    return Err(Refused(format!(
                        "Unexpected field {extra} in {what}, got {value}"
                    )));
                }
            }
            TypeKind::Name { name, args } => {
                let arg = |i: usize| args.get(i).map(|t| Cow::Owned(t.clone()));
                match name.as_str() {
                    "Int" | "BigInt" | "Float" | "Bool" | "String" | "Unit" | "Range" => {
                        let fits = match name.as_str() {
                            "Int" | "BigInt" => matches!(value, HostValue::Int(_)),
                            "Range" => matches!(value, HostValue::Range { .. }),
                            "Float" => matches!(value, HostValue::Float(_)),
                            "Bool" => matches!(value, HostValue::Bool(_)),
                            "String" => matches!(value, HostValue::String(_)),
                            _ => *value == HostValue::Unit,
                        };
                        if !fits {
                            return Err(Refused(format!(
                                "Expected {} for {what}, got {value}",
                                name.as_str()
                            )));
                        }
                    }
                    // Only an integer in range (§2.3.9).
                    fixed if FixedInt::named(fixed).is_some() => {
                        let fits = |t: FixedInt| match value {
                            HostValue::Int(n) => n.to_i128().is_some_and(|n| t.holds(n)),
                            _ => false,
                        };
                        if let Some(t) = FixedInt::named(fixed).filter(|t| !fits(*t)) {
                            return Err(Refused(format!(
                                "Expected {t} ({} to {}) for {what}, got {value}",
                                t.min(),
                                t.max()
                            )));
                        }
                    }
                    "Never" => {
                        return Err(Refused(format!("No value has type Never ({what})")));
                    }
                    "List" if args.len() == 1 => {
                        let HostValue::List(items) = value else {
                            return Err(Refused(format!(
                                "Expected a List for {what}, got {value}"
                            )));
                        };
                        for item in items {
                            work.push((Expect::Type(arg(0)), item, 0));
                        }
                    }
                    "Option" | "Result" => {
                        let Some(next) = builtin_variant(name.as_str(), args, value) else {
                            return Err(mismatch());
                        };
                        work.extend(next.into_iter().map(|(e, v)| (e, v, 0)));
                    }
                    declared => match types.decls.get(declared) {
                        None => {
                            // A type parameter, an effect or a machine: any data.
                        }
                        Some(_) if depth > MAX_EXPANSION => {
                            return Err(Refused(format!(
                                "{} expands too deeply to check {what}",
                                show_type(&ty)
                            )));
                        }
                        Some(decl) => match &decl.body {
                            TypeBody::Alias(body) => {
                                let body = substitute(body, &decl.params, args);
                                work.push((Expect::Type(Some(Cow::Owned(body))), value, depth + 1));
                            }
                            TypeBody::Union(_) => {
                                let next = match union_variant(types, decl, args, value) {
                                    Ok(Some(next)) => next,
                                    Ok(None) => return Err(mismatch()),
                                    Err(message) => {
                                        return Err(Refused(format!("{message} ({what})")));
                                    }
                                };
                                work.extend(next.into_iter().map(|(e, v)| (e, v, 0)));
                            }
                        },
                    },
                }
            }
        }
    }
    Ok(())
}

type Next<'t, 'v> = Vec<(Expect<'t>, &'v HostValue)>;

/// The payload checks of `value` as an `Option<args>` or `Result<args>`, or `None` if
/// it is not one.
fn builtin_variant<'t, 'v>(
    name: &str,
    args: &[ast::Type],
    value: &'v HostValue,
) -> Option<Next<'t, 'v>> {
    let HostValue::Variant { family, tag, fields } = value else { return None };
    let arg = |i: usize| args.get(i).map(|t| Cow::Owned(t.clone()));
    match (name, family, tag.as_str(), fields.as_slice()) {
        ("Option", Family::Option, "Some", [v]) | ("Result", Family::Result, "Ok", [v]) => {
            Some(vec![(Expect::Type(arg(0)), v)])
        }
        ("Option", Family::Option, "None", []) => Some(Vec::new()),
        ("Result", Family::Result, "Err", [e]) => Some(vec![(Expect::Error(arg(1)), e)]),
        _ => None,
    }
}

/// The payload checks of `value` as a value of union `decl<args>`, through its
/// spreads, or `None` if `value` is not one of its constructors; an error if it is
/// one with the wrong number of fields.
fn union_variant<'t, 'v>(
    types: &Types,
    decl: &ast::TypeDecl,
    args: &[ast::Type],
    value: &'v HostValue,
) -> Result<Option<Next<'t, 'v>>, String> {
    let HostValue::Variant { family, tag, fields } = value else { return Ok(None) };
    let mut work = vec![(decl.clone(), args.to_vec(), 0usize)];
    while let Some((decl, args, depth)) = work.pop() {
        if depth > MAX_EXPANSION {
            return Ok(None);
        }
        let TypeBody::Union(alts) = &decl.body else {
            // An alias in a spread: expand it.
            if let TypeBody::Alias(body) = &decl.body
                && let TypeKind::Name { name, args: inner } =
                    &substitute(body, &decl.params, &args).kind
                && let Some(next) = types.decls.get(name.as_str())
            {
                work.push((next.clone(), inner.clone(), depth + 1));
            }
            continue;
        };
        for alt in alts {
            match alt {
                Alternative::Ctor { name, fields: declared, .. } => {
                    if *family == Family::Named(decl.name.name.clone()) && name.name == *tag {
                        if declared.len() != fields.len() {
                            return Err(format!(
                                "{tag} takes {} field(s), got {}",
                                declared.len(),
                                fields.len()
                            ));
                        }
                        let next = declared.iter().zip(fields).map(|(p, v)| {
                            let t = substitute(&p.ty, &decl.params, &args);
                            (Expect::Type(Some(Cow::Owned(t))), v)
                        });
                        return Ok(Some(next.collect()));
                    }
                }
                Alternative::Spread(t) => {
                    let t = substitute(t, &decl.params, &args);
                    let TypeKind::Name { name, args: inner } = &t.kind else { continue };
                    match name.as_str() {
                        "Option" | "Result" => {
                            if let Some(next) = builtin_variant(name.as_str(), inner, value) {
                                return Ok(Some(next));
                            }
                        }
                        other => {
                            if let Some(next) = types.decls.get(other) {
                                work.push((next.clone(), inner.clone(), depth + 1));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(None)
}

/// The error names a `Result`'s error set admits.
enum Row {
    /// A type parameter or something the façade cannot resolve: any declared error.
    Any,
    Names(Vec<String>),
}

fn error_row(types: &Types, row: Option<&ast::Type>) -> Row {
    let mut names = Vec::new();
    let mut work: Vec<&ast::Type> = row.into_iter().collect();
    while let Some(t) = work.pop() {
        match &t.kind {
            TypeKind::Union(items) => work.extend(items.iter().rev()),
            TypeKind::Name { name, args } if args.is_empty() => match name.as_str() {
                "Never" => {}
                n if types.errors.contains_key(n) => names.push(n.to_owned()),
                n => match types.sets.get(n) {
                    Some(members) => names.extend(members.iter().cloned()),
                    None => return Row::Any,
                },
            },
            _ => return Row::Any,
        }
    }
    Row::Names(names)
}

/// `ty` with each of `params` replaced by the matching type of `args` (a parameter
/// without one stays a name, which accepts any data).
fn substitute(ty: &ast::Type, params: &[ast::Ident], args: &[ast::Type]) -> ast::Type {
    if params.is_empty() {
        return ty.clone();
    }
    let kind = match &ty.kind {
        TypeKind::Name { name, args: inner } if inner.is_empty() => {
            match params.iter().position(|p| p.name == name.name).and_then(|i| args.get(i)) {
                Some(arg) => return arg.clone(),
                None => ty.kind.clone(),
            }
        }
        TypeKind::Name { name, args: inner } => TypeKind::Name {
            name: name.clone(),
            args: inner.iter().map(|t| substitute(t, params, args)).collect(),
        },
        TypeKind::Tuple(items) => {
            TypeKind::Tuple(items.iter().map(|t| substitute(t, params, args)).collect())
        }
        TypeKind::Union(items) => {
            TypeKind::Union(items.iter().map(|t| substitute(t, params, args)).collect())
        }
        TypeKind::Record { fields, rest } => TypeKind::Record {
            fields: fields
                .iter()
                .map(|f| ast::FieldType {
                    name: f.name.clone(),
                    ty: substitute(&f.ty, params, args),
                })
                .collect(),
            rest: rest.clone(),
        },
        TypeKind::Fn { params: ps, ret, requires } => TypeKind::Fn {
            params: ps.iter().map(|t| substitute(t, params, args)).collect(),
            ret: ret.as_ref().map(|t| Box::new(substitute(t, params, args))),
            requires: requires.clone(),
        },
        TypeKind::Full { payload, rows } => TypeKind::Full {
            payload: Box::new(substitute(payload, params, args)),
            rows: rows.clone(),
        },
        TypeKind::Hole | TypeKind::Spread(_) => ty.kind.clone(),
    };
    ast::Type { kind, span: ty.span }
}

/// A type as written: `List<Int>`, `(Int, String)`, `{ x: Int, ..R }`.
pub(crate) fn show_type(ty: &ast::Type) -> String {
    match &ty.kind {
        TypeKind::Hole => "_".into(),
        TypeKind::Name { name, args } if args.is_empty() => name.name.clone(),
        TypeKind::Name { name, args } => {
            let args: Vec<String> = args.iter().map(show_type).collect();
            format!("{}<{}>", name.name, args.join(", "))
        }
        TypeKind::Tuple(items) => {
            let items: Vec<String> = items.iter().map(show_type).collect();
            format!("({})", items.join(", "))
        }
        TypeKind::Union(items) => {
            let items: Vec<String> = items.iter().map(show_type).collect();
            items.join(" | ")
        }
        TypeKind::Record { fields, rest } => {
            let mut parts: Vec<String> =
                fields.iter().map(|f| format!("{}: {}", f.name.name, show_type(&f.ty))).collect();
            if let Some(rest) = rest {
                parts.push(format!("..{}", rest.name));
            }
            format!("{{ {} }}", parts.join(", "))
        }
        TypeKind::Spread(name) => format!("..{}", name.name),
        TypeKind::Fn { params, ret, .. } => {
            let params: Vec<String> = params.iter().map(show_type).collect();
            match ret {
                Some(ret) => format!("fn({}) -> {}", params.join(", "), show_type(ret)),
                None => format!("fn({})", params.join(", ")),
            }
        }
        TypeKind::Full { payload, rows } => {
            let mut parts = vec![show_type(payload)];
            parts.extend(rows.iter().map(|r| format!("..{}", r.name)));
            parts.join(" ")
        }
    }
}
