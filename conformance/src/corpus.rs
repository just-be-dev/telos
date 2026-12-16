//! Finding and reading the cases under `conformance/cases`.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use telos_core::Source;

use crate::format::{Case, CaseError};

/// The corpus shipped in this repository (`conformance/cases`).
#[must_use]
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("cases")
}

/// A case file found in the corpus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseFile {
    /// Path below the corpus directory without `.json`, `/`-separated, e.g. `calls/pipes`.
    pub id: String,
    /// The JSON file.
    pub path: PathBuf,
}

/// A case with its source, ready to run.
#[derive(Debug)]
pub struct LoadedCase {
    /// Its id.
    pub id: String,
    /// The decoded, validated expectations.
    pub case: Case,
    /// The Telos source, named by its path relative to the corpus directory.
    pub source: Source,
    /// The case's other modules (`Case::modules`) by logical path, named like `source`.
    pub modules: Vec<(String, Source)>,
}

/// Why the corpus cannot be read. Always the corpus's or the file system's fault, never
/// the implementation's.
#[derive(Debug)]
pub enum CorpusError {
    /// Reading a directory or file failed.
    Io {
        /// What was read.
        path: PathBuf,
        /// The error.
        error: io::Error,
    },
    /// A case file is malformed.
    Case {
        /// The case id.
        id: String,
        /// The problem.
        error: CaseError,
    },
    /// A source file is too large for [`Source`].
    TooLarge {
        /// The case id.
        id: String,
    },
    /// The extension index is malformed or disagrees with the files.
    Extensions {
        /// Every problem found.
        problems: Vec<String>,
    },
    /// The spec overrides are malformed or break a rule of [`crate::spec::validate`].
    Spec {
        /// Every problem found.
        problems: Vec<String>,
    },
}

impl fmt::Display for CorpusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
            Self::Case { id, error } => write!(f, "{id}: {error}"),
            Self::TooLarge { id } => write!(f, "{id}: source too large"),
            Self::Extensions { problems } | Self::Spec { problems } => {
                f.write_str(&problems.join("\n"))
            }
        }
    }
}

impl std::error::Error for CorpusError {}

/// Every `*.json` below `dir`, sorted by id (the reference runner's order).
///
/// # Errors
///
/// When a directory cannot be read.
pub fn list(dir: &Path) -> Result<Vec<CaseFile>, CorpusError> {
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<CaseFile>) -> Result<(), CorpusError> {
    let io_err = |error| CorpusError::Io { path: dir.to_owned(), error };
    for entry in fs::read_dir(dir).map_err(io_err)? {
        let path = entry.map_err(io_err)?.path();
        if path.is_dir() {
            walk(root, &path, out)?;
        } else if path.extension().is_some_and(|e| e == "json") {
            let rel = path.strip_prefix(root).unwrap_or(&path).with_extension("");
            let id = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>();
            out.push(CaseFile { id: id.join("/"), path });
        }
    }
    Ok(())
}

/// Read, decode and validate a case and its source.
///
/// # Errors
///
/// When either file cannot be read or the case is malformed.
pub fn read(root: &Path, file: &CaseFile) -> Result<LoadedCase, CorpusError> {
    let text = fs::read_to_string(&file.path)
        .map_err(|error| CorpusError::Io { path: file.path.clone(), error })?;
    let case =
        Case::from_json(&text).map_err(|error| CorpusError::Case { id: file.id.clone(), error })?;
    let dir = file.path.parent().unwrap_or(root);
    let source = read_source(root, &dir.join(&case.source), &file.id)?;
    let modules = case
        .modules
        .iter()
        .flatten()
        .map(|(path, name)| Ok((path.clone(), read_source(root, &dir.join(name), &file.id)?)))
        .collect::<Result<_, CorpusError>>()?;
    Ok(LoadedCase { id: file.id.clone(), case, source, modules })
}

/// The Telos file at `path`, named by its path relative to `root`.
fn read_source(root: &Path, path: &Path, id: &str) -> Result<Source, CorpusError> {
    let text = fs::read_to_string(path)
        .map_err(|error| CorpusError::Io { path: path.to_owned(), error })?;
    let name = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
    Source::new(name.replace('\\', "/"), text)
        .map_err(|_| CorpusError::TooLarge { id: id.to_owned() })
}

/// List and read every case below `dir` whose id starts with one of `filters` (all when
/// `filters` is empty).
///
/// # Errors
///
/// On the first unreadable or malformed case.
pub fn load(dir: &Path, filters: &[String]) -> Result<Vec<LoadedCase>, CorpusError> {
    list(dir)?
        .iter()
        .filter(|f| filters.is_empty() || filters.iter().any(|p| f.id.starts_with(p.as_str())))
        .map(|f| read(dir, f))
        .collect()
}
