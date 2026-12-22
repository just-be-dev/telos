//! The checked interfaces of a program as data: structured types for the signature of
//! each declaration, and the operations, unions and errors those types name. A host
//! contract (crate `telos-contract`) is built from these without re-checking anything.
//!
//! [`TypeTerm`] is the checker's type after inference, with variables named: a written
//! type parameter keeps its name (`T`), an inferred one is named `'a`, `'b`, ... in
//! order of appearance, as [`CheckReport::types`](crate::CheckReport::types) prints it.
//! Aliases are expanded (they are transparent, §2.3.5); the written annotation is kept
//! as text in [`Field::written`] so tools can still show the name an author chose.

use std::collections::BTreeMap;

use telos_syntax::ast::{Type, TypeKind};

/// A checked type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeTerm {
    /// `Int`, unbounded.
    Int,
    /// A fixed-width integer type (spec §2.3.9).
    Fixed(telos_ir::FixedInt),
    /// `Float`, finite binary64 (provisional, P9).
    Float,
    /// `String`.
    String,
    /// `Bool`.
    Bool,
    /// `()`.
    Unit,
    /// No value.
    Never,
    /// `Range`.
    Range,
    /// A traversal view: `Stepped` or `Scalars`.
    View(std::string::String),
    /// `(A, B, ...)`.
    Tuple(Vec<TypeTerm>),
    /// `List<T>` (provisional, P6).
    List(Box<TypeTerm>),
    /// `T?`.
    Option(Box<TypeTerm>),
    /// `Result<T, E1 | E2>`: the payload and the error names, sorted.
    Result(Box<TypeTerm>, Vec<std::string::String>),
    /// A reified error value of one of these errors.
    Error(Vec<std::string::String>),
    /// A record: its fields sorted by name, and the remainder `..r` of an open record.
    Record {
        /// The fields.
        fields: Vec<(std::string::String, TypeTerm)>,
        /// The open remainder (a variable), `None` when closed.
        rest: Option<Box<TypeTerm>>,
    },
    /// A declared tagged union applied to arguments.
    Union(std::string::String, Vec<TypeTerm>),
    /// A type variable.
    Var(std::string::String),
    /// A function value.
    Fn {
        /// The parameter types.
        params: Vec<TypeTerm>,
        /// The result type.
        result: Box<TypeTerm>,
        /// The effects a call requires, sorted.
        requires: Vec<std::string::String>,
    },
    /// An effect used as a value, or a live installation of it.
    Capability(std::string::String),
    /// A type that only exists inside Telos (handlers, configurations, machine states,
    /// request descriptions, completion rows): its kind and how it prints.
    Internal {
        /// `handler`, `configuration`, `state`, `request` or `row`.
        kind: &'static str,
        /// The type as the checker prints it.
        text: std::string::String,
    },
    /// Not established by the checker (only in programs with an error or incomplete
    /// diagnostic).
    Unknown,
}

impl TypeTerm {
    /// Add the variables it mentions to `out`, in order of first appearance.
    pub fn variables(&self, out: &mut Vec<String>) {
        match self {
            Self::Var(v) => {
                if !out.contains(v) {
                    out.push(v.clone());
                }
            }
            Self::Tuple(items) | Self::Union(_, items) => {
                items.iter().for_each(|i| i.variables(out));
            }
            Self::List(item) | Self::Option(item) | Self::Result(item, _) => item.variables(out),
            Self::Record { fields, rest } => {
                fields.iter().for_each(|(_, f)| f.variables(out));
                if let Some(rest) = rest {
                    rest.variables(out);
                }
            }
            Self::Fn { params, result, .. } => {
                params.iter().for_each(|p| p.variables(out));
                result.variables(out);
            }
            _ => {}
        }
    }
}

/// A parameter or payload field: its name (when written), its type and its written
/// annotation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// The name; `None` for a positional payload (`| Circle(Float)`, `Op(Int)`).
    pub name: Option<String>,
    /// The checked type.
    pub ty: TypeTerm,
    /// The annotation as written, if any (`Point`, `List<Cell>`).
    pub written: Option<String>,
}

/// An operation of an effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    /// Its name.
    pub name: String,
    /// Its payload.
    pub params: Vec<Field>,
    /// The answer a handler resumes with.
    pub answer: TypeTerm,
    /// The answer annotation as written, if any.
    pub written_answer: Option<String>,
}

/// An effect declaration (or a machine's inline effect), inclusions expanded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectInterface {
    /// The type parameters (`effect Store<K, V>`), as [`TypeTerm::Var`] names in the
    /// operations.
    pub type_params: Vec<String>,
    /// How many leading parameters are keys (§5.6.6).
    pub keys: usize,
    /// The operations: its own, then the included ones.
    pub operations: Vec<Operation>,
    /// The interfaces it includes, transitively (§5.6.5).
    pub includes: Vec<String>,
}

/// One alternative of a tagged union.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alternative {
    /// The union that declares the constructor (differs from the union listing it when
    /// it came through a spread).
    pub owner: String,
    /// The constructor name.
    pub name: String,
    /// Its payload, in terms of the listing union's parameters.
    pub fields: Vec<Field>,
}

/// A tagged union with its spreads expanded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnionInterface {
    /// The type parameters, as [`TypeTerm::Var`] names in the alternatives.
    pub type_params: Vec<String>,
    /// The alternatives in order.
    pub alternatives: Vec<Alternative>,
}

/// A transparent alias: `type Name<T> = ...`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AliasInterface {
    /// The type parameters.
    pub type_params: Vec<String>,
    /// What it stands for, written parameters as [`TypeTerm::Var`].
    pub target: TypeTerm,
}

/// A declared error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorInterface {
    /// Its payload fields.
    pub fields: Vec<Field>,
}

/// The instance of a generic effect a declaration requires (`requires Store<Int,
/// String>`), with variables named as in its signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    /// The effect.
    pub effect: String,
    /// Its type arguments.
    pub args: Vec<TypeTerm>,
}

/// The declarations types refer to, by (linked) name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interfaces {
    /// Effects, inline machine effects included.
    pub effects: BTreeMap<String, EffectInterface>,
    /// Tagged unions.
    pub unions: BTreeMap<String, UnionInterface>,
    /// Aliases.
    pub aliases: BTreeMap<String, AliasInterface>,
    /// Errors.
    pub errors: BTreeMap<String, ErrorInterface>,
}

/// An annotation as its author wrote it, normalized (`Int?` prints as `Option<Int>`,
/// spacing is canonical).
#[must_use]
pub fn written(t: &Type) -> String {
    let mut out = String::new();
    write_type(t, &mut out);
    out
}

fn write_list(items: &[Type], sep: &str, out: &mut String) {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        write_type(item, out);
    }
}

fn write_type(t: &Type, out: &mut String) {
    match &t.kind {
        TypeKind::Name { name, args } => {
            out.push_str(&name.name);
            if !args.is_empty() {
                out.push('<');
                write_list(args, ", ", out);
                out.push('>');
            }
        }
        TypeKind::Tuple(items) => {
            out.push('(');
            write_list(items, ", ", out);
            out.push(')');
        }
        TypeKind::Hole => out.push('_'),
        TypeKind::Union(items) => write_list(items, " | ", out),
        TypeKind::Record { fields, rest } => {
            out.push('{');
            for (i, f) in fields.iter().enumerate() {
                out.push_str(if i == 0 { " " } else { ", " });
                out.push_str(&f.name.name);
                out.push_str(": ");
                write_type(&f.ty, out);
            }
            if let Some(rest) = rest {
                out.push_str(if fields.is_empty() { " .." } else { ", .." });
                out.push_str(&rest.name);
            }
            out.push_str(if fields.is_empty() && rest.is_none() { "}" } else { " }" });
        }
        TypeKind::Fn { params, ret, requires } => {
            out.push_str("fn(");
            write_list(params, ", ", out);
            out.push(')');
            if let Some(ret) = ret {
                out.push_str(" -> ");
                write_type(ret, out);
            }
            if let Some(effects) = requires.as_ref().and_then(|r| r.effects.as_ref()) {
                out.push_str(" requires ");
                let names: Vec<&str> = effects.iter().map(|e| e.name.as_str()).collect();
                match names.as_slice() {
                    [] => out.push_str("{}"),
                    [name] => out.push_str(name),
                    _ => out.push_str(&format!("{{ {} }}", names.join(", "))),
                }
            }
        }
        TypeKind::Spread(name) => {
            out.push_str("..");
            out.push_str(&name.name);
        }
        TypeKind::Full { payload, rows } => {
            write_type(payload, out);
            for row in rows {
                out.push_str(" ..");
                out.push_str(&row.name);
            }
        }
    }
}
