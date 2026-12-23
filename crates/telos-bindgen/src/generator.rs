//! The generator interface: what a target implements ([`Generator`]), what it is
//! given ([`Input`]) and what it returns ([`Bindings`]), and the [`Registry`] that
//! `telos bind` looks targets up in.
//!
//! Targets are Rust code compiled into the `telos` binary and registered by name;
//! there are no external or executable plugins. A generator is a pure function of its
//! input: it reads no files, runs nothing and writes nothing (the framework writes
//! its files, see [`crate::output`]), so the same input gives the same bytes.

use std::collections::BTreeMap;
use std::fmt;

use crate::model::Contract;
use crate::output::MANIFEST;

/// A code generator for one target language or flavour.
pub trait Generator {
    /// The target's name on the command line (`outline`, `typescript`, `effect-ts`):
    /// lowercase ASCII letters, digits and `-`.
    fn target(&self) -> &'static str;

    /// One line for `telos bind --list-targets`.
    fn description(&self) -> &'static str;

    /// The `--option KEY=VALUE` settings the target accepts. The framework refuses
    /// any other key before [`Generator::generate`] runs.
    fn options(&self) -> &'static [OptionSpec] {
        &[]
    }

    /// The bindings for `input`.
    ///
    /// # Errors
    ///
    /// [`GenerateError`] when the target cannot bind what the contract describes
    /// ([`GenerateError::Unsupported`]) or an option's value is invalid. A generator
    /// never succeeds with placeholder output.
    fn generate(&self, input: &Input<'_>) -> Result<Bindings, GenerateError>;
}

/// A `--option` a target accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionSpec {
    /// The key.
    pub name: &'static str,
    /// What the value is, for help (`NAME`, `true|false`).
    pub value: &'static str,
    /// One line on what it does.
    pub description: &'static str,
}

/// What a generator binds.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    /// The validated contract of the selected entries; every entry in it is
    /// supported (`unsupported` is empty).
    pub contract: &'a Contract,
    /// The program's sources, for targets that embed or locate them.
    pub program: &'a Program,
    /// The target's `--option` settings, already checked against
    /// [`Generator::options`].
    pub options: &'a Options,
}

/// The sources of the bound program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    /// The entry file as given to `telos bind` (`-` for standard input).
    pub entry: String,
    /// Every source of the module graph, the entry module's first, by the name the
    /// loader gave it.
    pub sources: Vec<SourceFile>,
}

/// One source of the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    /// The loader's name for it (a path).
    pub name: String,
    /// Its text.
    pub text: String,
}

/// A target's `--option` settings, by key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    values: BTreeMap<String, String>,
}

impl Options {
    /// Settings from `KEY=VALUE` pairs; a later key replaces an earlier one.
    #[must_use]
    pub fn new<K: Into<String>, V: Into<String>>(pairs: impl IntoIterator<Item = (K, V)>) -> Self {
        Self { values: pairs.into_iter().map(|(k, v)| (k.into(), v.into())).collect() }
    }

    /// The value of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// The value of the boolean `key` (`true` or `false`), `default` when unset.
    ///
    /// # Errors
    ///
    /// [`GenerateError::InvalidOption`] for any other value.
    pub fn flag(&self, key: &str, default: bool) -> Result<bool, GenerateError> {
        match self.get(key) {
            None => Ok(default),
            Some("true") => Ok(true),
            Some("false") => Ok(false),
            Some(other) => Err(GenerateError::InvalidOption {
                name: key.to_owned(),
                reason: format!("expected true or false, got `{other}`"),
            }),
        }
    }

    /// Every setting, by key.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Whether nothing is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// The files a generator produced, by path under the output directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    files: Vec<GeneratedFile>,
}

/// One generated file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedFile {
    /// Its path under the output directory.
    pub path: RelPath,
    /// Its text.
    pub contents: String,
}

impl Bindings {
    /// No files yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the file `path` (relative, `/`-separated).
    ///
    /// # Errors
    ///
    /// [`GenerateError::InvalidPath`] for a path that is not a plain relative path,
    /// that names the manifest, or that is already added (or is a directory of one).
    pub fn add(&mut self, path: &str, contents: impl Into<String>) -> Result<(), GenerateError> {
        let path = RelPath::new(path)?;
        let invalid = |reason: &str| GenerateError::InvalidPath {
            path: path.as_str().to_owned(),
            reason: reason.to_owned(),
        };
        if path.as_str() == MANIFEST {
            return Err(invalid("the manifest's name is reserved"));
        }
        for f in &self.files {
            let (a, b) = (f.path.as_str(), path.as_str());
            if a == b {
                return Err(invalid("generated twice"));
            }
            let nested = |outer: &str, inner: &str| {
                inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'))
            };
            if nested(a, b) || nested(b, a) {
                return Err(invalid("a file and a directory at once"));
            }
        }
        self.files.push(GeneratedFile { path, contents: contents.into() });
        Ok(())
    }

    /// The files, in the order they were added.
    #[must_use]
    pub fn files(&self) -> &[GeneratedFile] {
        &self.files
    }
}

/// A plain relative path: `/`-separated components that are not empty, `.` or `..`,
/// with no `\`, `:` or control characters, so it stays inside the output directory
/// on every platform.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelPath(String);

impl RelPath {
    /// Check `path`.
    ///
    /// # Errors
    ///
    /// [`GenerateError::InvalidPath`] when it is not a plain relative path.
    pub fn new(path: &str) -> Result<Self, GenerateError> {
        let invalid = |reason: &str| GenerateError::InvalidPath {
            path: path.to_owned(),
            reason: reason.to_owned(),
        };
        if path.is_empty() {
            return Err(invalid("empty"));
        }
        if path.chars().any(|c| c == '\\' || c == ':' || c.is_control()) {
            return Err(invalid("contains `\\`, `:` or a control character"));
        }
        if path.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
            return Err(invalid("must be relative, without empty, `.` or `..` components"));
        }
        Ok(Self(path.to_owned()))
    }

    /// The path text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why a generator produced nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GenerateError {
    /// The target cannot bind something the contract describes.
    Unsupported {
        /// The entry concerned, if it is one entry.
        entry: Option<String>,
        /// What and why (`parameter xs: a type variable has no Rust type yet`).
        reason: String,
    },
    /// A `--option` is unknown or its value is invalid.
    InvalidOption {
        /// The key.
        name: String,
        /// Why.
        reason: String,
    },
    /// A generated path is not acceptable (a generator bug).
    InvalidPath {
        /// The path.
        path: String,
        /// Why.
        reason: String,
    },
    /// The generator produced no files (a generator bug).
    Empty,
}

impl fmt::Display for GenerateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported { entry: Some(e), reason } => write!(f, "entry {e}: {reason}"),
            Self::Unsupported { entry: None, reason } => f.write_str(reason),
            Self::InvalidOption { name, reason } => write!(f, "option {name}: {reason}"),
            Self::InvalidPath { path, reason } => {
                write!(f, "the generator produced the path `{path}`: {reason}")
            }
            Self::Empty => f.write_str("the generator produced no files"),
        }
    }
}

impl std::error::Error for GenerateError {}

/// Run `generator` on `input`: refuse options it does not declare, then check that
/// it produced at least one file.
///
/// # Errors
///
/// [`GenerateError`] from the option check, the generator, or an empty result.
pub fn generate(generator: &dyn Generator, input: &Input<'_>) -> Result<Bindings, GenerateError> {
    let specs = generator.options();
    if let Some((key, _)) = input.options.iter().find(|(k, _)| !specs.iter().any(|s| s.name == *k))
    {
        let known: Vec<&str> = specs.iter().map(|s| s.name).collect();
        return Err(GenerateError::InvalidOption {
            name: key.to_owned(),
            reason: if known.is_empty() {
                format!("the {} target takes no options", generator.target())
            } else {
                format!("unknown; the {} target takes {}", generator.target(), known.join(", "))
            },
        });
    }
    let bindings = generator.generate(input)?;
    if bindings.files.is_empty() {
        return Err(GenerateError::Empty);
    }
    Ok(bindings)
}

/// The header every generated file starts with, as lines for the target's line
/// comment (`//`, `#`): what generated it from what, and not to edit it.
#[must_use]
pub fn header(target: &str, contract: &Contract, comment: &str) -> String {
    let entries: Vec<&str> = contract.entries.iter().map(|e| e.name.as_str()).collect();
    [
        format!("Generated by `telos bind --target {target}`. Do not edit: run telos bind again."),
        format!("Module {}; entries: {}.", contract.module, entries.join(", ")),
        format!(
            "Contract {} v{} {}; {}, std {}.",
            contract.contract,
            contract.version,
            contract.fingerprint(),
            contract.compatibility.implementation,
            contract.compatibility.std
        ),
    ]
    .iter()
    .map(|line| format!("{comment} {}\n", crate::names::comment(line)))
    .collect()
}

/// The targets `telos bind` knows, by name.
#[derive(Default)]
pub struct Registry {
    generators: BTreeMap<&'static str, Box<dyn Generator>>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.generators.keys()).finish()
    }
}

/// Why a generator was not registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    /// The name is not lowercase ASCII letters, digits and `-`.
    InvalidName(String),
    /// Another generator has the name.
    Duplicate(String),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(n) => write!(f, "invalid target name `{n}`"),
            Self::Duplicate(n) => write!(f, "the target {n} is registered twice"),
        }
    }
}

impl std::error::Error for RegistryError {}

impl Registry {
    /// No targets.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add `generator` under its [`Generator::target`] name.
    ///
    /// # Errors
    ///
    /// [`RegistryError`] for an invalid or taken name.
    pub fn register(&mut self, generator: Box<dyn Generator>) -> Result<(), RegistryError> {
        let name = generator.target();
        let valid = !name.is_empty()
            && !name.starts_with('-')
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !valid {
            return Err(RegistryError::InvalidName(name.to_owned()));
        }
        if self.generators.contains_key(name) {
            return Err(RegistryError::Duplicate(name.to_owned()));
        }
        self.generators.insert(name, generator);
        Ok(())
    }

    /// The generator for `target`.
    #[must_use]
    pub fn get(&self, target: &str) -> Option<&dyn Generator> {
        self.generators.get(target).map(AsRef::as_ref)
    }

    /// Every generator, by name.
    pub fn iter(&self) -> impl Iterator<Item = &dyn Generator> {
        self.generators.values().map(AsRef::as_ref)
    }
}
