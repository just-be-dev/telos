//! The host contract as generators read it: a typed, validated view of the
//! `telos.host-contract` JSON document (`docs/host-contract.md`), version 1.
//!
//! The model is decoded from the document, not from the checker, so generators see
//! exactly what `telos inspect` prints and what `Program#contract` returns. Fields a
//! version-1 reader does not know are ignored, as the format asks; a different
//! `contract` or `version`, a type `kind` this reader does not know, or a reference
//! to a declaration the document does not hold is an error, never a guess.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

use crate::canonical;

/// The `contract` field this reader accepts.
pub const CONTRACT: &str = "telos.host-contract";
/// The contract version this reader accepts.
pub const VERSION: u64 = 1;

/// A host contract (format `telos.host-contract`, version 1).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Contract {
    /// Always [`CONTRACT`].
    pub contract: String,
    /// Always [`VERSION`].
    pub version: u64,
    /// What produced the document.
    pub compatibility: Compatibility,
    /// The entry module's id.
    pub module: String,
    /// The program's modules, the entry first.
    pub modules: Vec<Module>,
    /// The selected entries, in the document's order.
    pub entries: Vec<Entry>,
    /// The effects the entries reach, by key (`Name` or `Name@module`).
    pub effects: BTreeMap<String, Effect>,
    /// The unions and aliases the entries reach, by key.
    pub types: BTreeMap<String, TypeDecl>,
    /// The errors the entries reach, by key.
    pub errors: BTreeMap<String, ErrorDecl>,
    #[serde(skip)]
    canonical: String,
    #[serde(skip)]
    fingerprint: String,
}

/// The implementation and standard library that produced a contract.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Compatibility {
    /// `telos-rust 0.0.0`.
    pub implementation: String,
    /// The bundled standard library's version.
    pub std: String,
}

/// One module of the program.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Module {
    /// The module id (`main`, `ledger`, `geometry/shapes`, `std/list`).
    pub id: String,
    /// What the module is to the program.
    pub role: Role,
}

/// What a module is to the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The module the host loads; its functions are the entries.
    Entry,
    /// A module the entry imports.
    Import,
    /// A built-in module (`std/...`).
    Builtin,
}

/// Whether other modules can name a declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// `pub`.
    Public,
    /// Its own module only.
    Private,
    /// `pub opaque type`: the host holds values but cannot build or open them.
    Opaque,
}

/// A function of the entry module a host can call.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Entry {
    /// The function's name.
    pub name: String,
    /// The entry module's id.
    pub module: String,
    /// Its visibility (a host may call private functions too).
    pub visibility: Visibility,
    /// The checked type, as the checker prints it (`fn(String, Int) -> Result<Int, Missing>`).
    #[serde(rename = "type")]
    pub signature: String,
    /// Its type variables (`K`, or `'a` for inferred ones).
    pub type_params: Vec<String>,
    /// The parameters.
    pub params: Vec<Field>,
    /// The result type; `None` when the checker did not establish one.
    pub result: Option<Type>,
    /// The result annotation as written, with linked names.
    pub written_result: Option<String>,
    /// The effects the host grants to start the entry (keys of `effects`).
    pub requires: Vec<String>,
    /// Whether `requires` is the written row or the inferred one.
    pub row: Row,
    /// The type arguments of each generic effect in the row.
    pub instances: Vec<Instance>,
    /// Parameters whose callbacks' requirements become the call's.
    pub callback_params: Vec<usize>,
    /// How a host starts it.
    pub start: Start,
    /// Why a host cannot call it with host values; empty for an ordinary entry.
    pub unsupported: Vec<String>,
}

impl Entry {
    /// Whether a host can call this entry with host values.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        self.unsupported.is_empty()
    }
}

/// Where an entry's requirement row comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Row {
    /// The `requires` clause, in its order.
    Declared,
    /// Inferred, sorted.
    Inferred,
}

/// How a host starts an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    /// No requirements: a plain call (`Program#call`).
    Call,
    /// An execution that may raise requests (`Program#start`).
    Start,
}

/// The type arguments of a generic effect in an entry's row.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Instance {
    /// The effect (a key of `effects`).
    pub effect: String,
    /// Its type arguments, in the order of the effect's `type_params`.
    pub args: Vec<Type>,
}

/// A parameter, operation payload, constructor field or error field.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Field {
    /// The field's name; `None` for a positional constructor field.
    pub name: Option<String>,
    /// The checked type (aliases expanded).
    #[serde(rename = "type")]
    pub ty: Type,
    /// The annotation as written, with linked names; `None` when there was none.
    #[serde(default)]
    pub written: Option<String>,
}

impl Field {
    /// The alias the annotation names, when it is exactly one alias of `contract`
    /// (`sku: Sku`): a generator may use the alias's host name for the field. An
    /// annotation that only contains an alias (`List<Sku>`) gives `None`.
    #[must_use]
    pub fn written_alias<'c>(&self, contract: &'c Contract) -> Option<&'c str> {
        let written = self.written.as_deref()?;
        contract
            .types
            .get_key_value(written)
            .filter(|(_, d)| matches!(d.body, TypeBody::Alias { .. }))
            .map(|(k, _)| k.as_str())
    }
}

/// An effect a contract reaches.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Effect {
    /// The name its module gives it.
    pub name: String,
    /// Its module id (`telos` for the implementation's own).
    pub module: String,
    /// Its visibility.
    pub visibility: Visibility,
    /// `Some(false)` when the effect has no declaration the contract can describe
    /// (then it has no operations here); absent otherwise.
    #[serde(default)]
    pub declared: Option<bool>,
    /// Its type parameters.
    #[serde(default)]
    pub type_params: Vec<String>,
    /// How many leading type parameters are keys (§5.6.6).
    #[serde(default)]
    pub keys: usize,
    /// The interfaces it includes (keys of `effects`).
    #[serde(default)]
    pub includes: Vec<String>,
    /// Its own operations, then the included ones.
    #[serde(default)]
    pub operations: Vec<Operation>,
}

/// An operation of an effect.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Operation {
    /// The operation's name.
    pub name: String,
    /// Its payload.
    pub params: Vec<Field>,
    /// The type of the host's answer (`never` when the request does not resume).
    pub answer: Type,
    /// The answer annotation as written.
    pub written_answer: Option<String>,
}

/// A union or alias a contract reaches.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct TypeDecl {
    /// The name its module gives it.
    pub name: String,
    /// Its module id.
    pub module: String,
    /// Its visibility.
    pub visibility: Visibility,
    /// A union or an alias.
    #[serde(flatten)]
    pub body: TypeBody,
}

/// What a type declaration is.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypeBody {
    /// A tagged union.
    Union {
        /// Its type parameters.
        type_params: Vec<String>,
        /// Its constructors; `None` for an opaque type of another module.
        alternatives: Option<Vec<Alternative>>,
    },
    /// An alias (transparent: types are expanded; written annotations name it).
    Alias {
        /// Its type parameters.
        type_params: Vec<String>,
        /// What it stands for.
        target: Type,
    },
}

/// A constructor of a union.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Alternative {
    /// The constructor's name.
    pub name: String,
    /// The union that declares it (differs from the union after a spread).
    pub owner: String,
    /// Its fields.
    pub fields: Vec<Field>,
}

/// An error a contract reaches.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ErrorDecl {
    /// The name its module gives it.
    pub name: String,
    /// Its module id.
    pub module: String,
    /// Its visibility.
    pub visibility: Visibility,
    /// Its payload.
    pub fields: Vec<Field>,
}

/// A checked type.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Type {
    /// `Int`: an integer of any size.
    Int,
    /// `Float`.
    Float,
    /// `String`.
    String,
    /// `Bool`.
    Bool,
    /// `()`.
    Unit,
    /// `Never`.
    Never,
    /// `Range`.
    Range,
    /// `(A, B)`.
    Tuple {
        /// The items.
        items: Vec<Type>,
    },
    /// `List<T>`.
    List {
        /// The item type.
        item: Box<Type>,
    },
    /// `T?`.
    Option {
        /// The item type.
        item: Box<Type>,
    },
    /// `Result<T, E1 | E2>`.
    Result {
        /// The success type.
        ok: Box<Type>,
        /// The errors (keys of `errors`).
        errors: Vec<String>,
    },
    /// A reified error value.
    Error {
        /// The errors it may be (keys of `errors`).
        errors: Vec<String>,
    },
    /// `{ a: Int, ..r }`.
    Record {
        /// The fields, by name.
        fields: Vec<RecordField>,
        /// The row variable of an open record; `None` when closed.
        rest: Option<Box<Type>>,
    },
    /// A union applied to arguments.
    Named {
        /// The union (a key of `types`).
        #[serde(rename = "ref")]
        reference: String,
        /// Its type arguments.
        args: Vec<Type>,
    },
    /// A type variable.
    Var {
        /// Its name (`K`, `'a`).
        name: String,
    },
    /// A function value (no host value).
    Function {
        /// Its parameter types.
        params: Vec<Type>,
        /// Its result type.
        result: Box<Type>,
        /// Its requirements (keys of `effects`).
        requires: Vec<String>,
    },
    /// An effect used as a value (no host value).
    Capability {
        /// The effect (a key of `effects`).
        effect: String,
    },
    /// A traversal view (`Stepped`, `Scalars`).
    View {
        /// The view.
        name: String,
    },
    /// A handler, configuration, machine state, request description or row.
    Internal {
        /// What it is.
        of: String,
        /// How the checker prints it.
        text: String,
    },
    /// Not established.
    Unknown,
}

/// A field of a record type.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RecordField {
    /// Its name.
    pub name: String,
    /// Its type.
    #[serde(rename = "type")]
    pub ty: Type,
}

/// Why a document is not a host contract this reader can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractError {
    /// Not JSON, or not shaped as a version-1 contract.
    Malformed(String),
    /// Not a `telos.host-contract` document.
    NotAContract(String),
    /// A contract of a version this reader does not know.
    Version(u64),
    /// A reference to a declaration the document does not hold.
    Dangling {
        /// Where the reference is (`entries[restock].params[0]`).
        at: String,
        /// What it names (`type Sku`).
        what: String,
    },
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(why) => write!(f, "malformed host contract: {why}"),
            Self::NotAContract(found) => {
                write!(f, "not a host contract: `contract` is {found}, expected \"{CONTRACT}\"")
            }
            Self::Version(v) => write!(
                f,
                "host contract version {v} is not supported (this generator reads version {VERSION})"
            ),
            Self::Dangling { at, what } => {
                write!(f, "malformed host contract: {at} names {what}, which it does not hold")
            }
        }
    }
}

impl std::error::Error for ContractError {}

impl Contract {
    /// Read a host contract from its JSON text and check that every reference
    /// resolves.
    ///
    /// # Errors
    ///
    /// [`ContractError`] when the text is not a version-1 host contract.
    pub fn parse(text: &str) -> Result<Self, ContractError> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| ContractError::Malformed(e.to_string()))?;
        match value.get("contract") {
            Some(serde_json::Value::String(s)) if s == CONTRACT => {}
            Some(other) => return Err(ContractError::NotAContract(other.to_string())),
            None => return Err(ContractError::NotAContract("missing".to_owned())),
        }
        match value.get("version").and_then(serde_json::Value::as_u64) {
            Some(VERSION) => {}
            Some(v) => return Err(ContractError::Version(v)),
            None => return Err(ContractError::Malformed("`version` is not a number".to_owned())),
        }
        let canonical = canonical::encode(&value);
        let fingerprint = canonical::fingerprint(&value);
        let mut contract: Self =
            serde_json::from_value(value).map_err(|e| ContractError::Malformed(e.to_string()))?;
        contract.canonical = canonical;
        contract.fingerprint = fingerprint;
        contract.validate()?;
        Ok(contract)
    }

    /// The document in canonical form (`canonical::encode`): what a generator embeds
    /// to describe the contract it bound.
    #[must_use]
    pub fn canonical(&self) -> &str {
        &self.canonical
    }

    /// The contract's fingerprint (`fnv1a64:` and 16 hex digits): a digest of its
    /// canonical form without `compatibility`. Two programs whose selected entries
    /// present the same interface have the same fingerprint; see
    /// `docs/telos-bind.md#compatibility`.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The entry called `name`.
    #[must_use]
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    /// The effect that declares the operation `op` of `effect`: `effect` itself for
    /// its own operations, else the included interface (followed transitively) that
    /// declares it. `None` when `effect` has no such operation.
    #[must_use]
    pub fn operation_owner<'c>(&'c self, effect: &'c str, op: &str) -> Option<&'c str> {
        let e = self.effects.get(effect)?;
        if !e.operations.iter().any(|o| o.name == op) {
            return None;
        }
        for inc in &e.includes {
            if let Some(owner) = self.operation_owner(inc, op) {
                return Some(owner);
            }
        }
        Some(effect)
    }

    fn validate(&self) -> Result<(), ContractError> {
        let v = Validator { contract: self };
        if !self.modules.iter().any(|m| m.id == self.module && m.role == Role::Entry) {
            return Err(ContractError::Malformed(format!(
                "the entry module {} is not among `modules`",
                self.module
            )));
        }
        for e in &self.entries {
            let at = format!("entries[{}]", e.name);
            for (i, p) in e.params.iter().enumerate() {
                v.ty(&p.ty, &format!("{at}.params[{i}]"))?;
            }
            if let Some(r) = &e.result {
                v.ty(r, &format!("{at}.result"))?;
            }
            for r in &e.requires {
                v.effect(r, &format!("{at}.requires"))?;
            }
            for inst in &e.instances {
                v.effect(&inst.effect, &format!("{at}.instances"))?;
                for a in &inst.args {
                    v.ty(a, &format!("{at}.instances[{}]", inst.effect))?;
                }
            }
            if let Some(i) = e.callback_params.iter().find(|&&i| i >= e.params.len()) {
                return Err(ContractError::Malformed(format!(
                    "{at}.callback_params names parameter {i} of {}",
                    e.params.len()
                )));
            }
        }
        for (key, e) in &self.effects {
            let at = format!("effects[{key}]");
            for inc in &e.includes {
                v.effect(inc, &format!("{at}.includes"))?;
            }
            for op in &e.operations {
                for (i, p) in op.params.iter().enumerate() {
                    v.ty(&p.ty, &format!("{at}.{}.params[{i}]", op.name))?;
                }
                v.ty(&op.answer, &format!("{at}.{}.answer", op.name))?;
            }
        }
        for (key, t) in &self.types {
            let at = format!("types[{key}]");
            match &t.body {
                TypeBody::Union { alternatives, .. } => {
                    for alt in alternatives.iter().flatten() {
                        v.named(&alt.owner, &format!("{at}.{}.owner", alt.name))?;
                        for (i, f) in alt.fields.iter().enumerate() {
                            v.ty(&f.ty, &format!("{at}.{}.fields[{i}]", alt.name))?;
                        }
                    }
                }
                TypeBody::Alias { target, .. } => v.ty(target, &format!("{at}.target"))?,
            }
        }
        for (key, e) in &self.errors {
            for (i, f) in e.fields.iter().enumerate() {
                v.ty(&f.ty, &format!("errors[{key}].fields[{i}]"))?;
            }
        }
        Ok(())
    }
}

struct Validator<'a> {
    contract: &'a Contract,
}

impl Validator<'_> {
    fn dangling(at: &str, what: String) -> ContractError {
        ContractError::Dangling { at: at.to_owned(), what }
    }

    fn effect(&self, key: &str, at: &str) -> Result<(), ContractError> {
        if self.contract.effects.contains_key(key) {
            Ok(())
        } else {
            Err(Self::dangling(at, format!("effect {key}")))
        }
    }

    fn named(&self, key: &str, at: &str) -> Result<(), ContractError> {
        if self.contract.types.contains_key(key) {
            Ok(())
        } else {
            Err(Self::dangling(at, format!("type {key}")))
        }
    }

    fn error(&self, key: &str, at: &str) -> Result<(), ContractError> {
        if self.contract.errors.contains_key(key) {
            Ok(())
        } else {
            Err(Self::dangling(at, format!("error {key}")))
        }
    }

    fn ty(&self, t: &Type, at: &str) -> Result<(), ContractError> {
        match t {
            Type::Tuple { items } => items.iter().try_for_each(|i| self.ty(i, at)),
            Type::List { item } | Type::Option { item } => self.ty(item, at),
            Type::Result { ok, errors } => {
                self.ty(ok, at)?;
                errors.iter().try_for_each(|e| self.error(e, at))
            }
            Type::Error { errors } => errors.iter().try_for_each(|e| self.error(e, at)),
            Type::Record { fields, rest } => {
                fields.iter().try_for_each(|f| self.ty(&f.ty, at))?;
                rest.as_deref().map_or(Ok(()), |r| self.ty(r, at))
            }
            Type::Named { reference, args } => {
                self.named(reference, at)?;
                args.iter().try_for_each(|a| self.ty(a, at))
            }
            Type::Function { params, result, requires } => {
                params.iter().try_for_each(|p| self.ty(p, at))?;
                self.ty(result, at)?;
                requires.iter().try_for_each(|r| self.effect(r, at))
            }
            Type::Capability { effect } => self.effect(effect, at),
            _ => Ok(()),
        }
    }
}

impl fmt::Display for Type {
    /// The type in Telos syntax, with contract keys for declarations
    /// (`List<Line<String>>`, `Result<Int, Missing>`, `{ col: Int, row: Int }`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn list(f: &mut fmt::Formatter<'_>, items: &[Type]) -> fmt::Result {
            for (i, t) in items.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{t}")?;
            }
            Ok(())
        }
        match self {
            Self::Int => f.write_str("Int"),
            Self::Float => f.write_str("Float"),
            Self::String => f.write_str("String"),
            Self::Bool => f.write_str("Bool"),
            Self::Unit => f.write_str("()"),
            Self::Never => f.write_str("Never"),
            Self::Range => f.write_str("Range"),
            Self::Tuple { items } => {
                f.write_str("(")?;
                list(f, items)?;
                f.write_str(if items.len() == 1 { ",)" } else { ")" })
            }
            Self::List { item } => write!(f, "List<{item}>"),
            Self::Option { item } => match **item {
                Self::Function { .. } => write!(f, "({item})?"),
                _ => write!(f, "{item}?"),
            },
            Self::Result { ok, errors } => {
                write!(f, "Result<{ok}")?;
                if !errors.is_empty() {
                    write!(f, ", {}", errors.join(" | "))?;
                }
                f.write_str(">")
            }
            Self::Error { errors } => write!(f, "Error<{}>", errors.join(" | ")),
            Self::Record { fields, rest } => {
                f.write_str("{ ")?;
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{}: {}", field.name, field.ty)?;
                }
                if let Some(r) = rest {
                    if !fields.is_empty() {
                        f.write_str(", ")?;
                    }
                    write!(f, "..{r}")?;
                }
                f.write_str(" }")
            }
            Self::Named { reference, args } => {
                f.write_str(reference)?;
                if !args.is_empty() {
                    f.write_str("<")?;
                    list(f, args)?;
                    f.write_str(">")?;
                }
                Ok(())
            }
            Self::Var { name } | Self::View { name } => f.write_str(name),
            Self::Function { params, result, requires } => {
                f.write_str("fn(")?;
                list(f, params)?;
                write!(f, ") -> {result}")?;
                if !requires.is_empty() {
                    if requires.len() == 1 {
                        write!(f, " requires {}", requires[0])?;
                    } else {
                        write!(f, " requires {{ {} }}", requires.join(", "))?;
                    }
                }
                Ok(())
            }
            Self::Capability { effect } => f.write_str(effect),
            Self::Internal { text, .. } => f.write_str(text),
            Self::Unknown => f.write_str("?"),
        }
    }
}
