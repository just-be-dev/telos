//! Writing bindings safely: the output directory's manifest, the plan of what a run
//! would change, and applying it.
//!
//! `telos bind` owns the files its manifest ([`MANIFEST`], in the output directory)
//! lists, with the digest each had when it wrote them. A run
//!
//! - creates missing files, updates files it wrote that nobody edited since, and
//!   removes files it wrote before that the new bindings no longer have;
//! - leaves every other file of the directory alone;
//! - refuses ([`Conflict`]) to replace a file it did not write ([`Conflict::Foreign`]),
//!   a file it wrote that was edited since ([`Conflict::Edited`]), or to remove an
//!   edited file it no longer generates ([`Conflict::EditedStale`]), unless forced:
//!   then it replaces the first two and keeps the third;
//! - never writes through a symbolic link or over a directory, forced or not
//!   ([`Conflict::Blocked`]);
//! - writes each file to a temporary name and renames it into place, and the
//!   manifest last, so an interrupted run leaves files the next run recognizes.
//!
//! [`Plan::is_current`] is the staleness check (`telos bind --check`): the directory
//! holds exactly the bindings and manifest this run would write.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::canonical::digest;
use crate::generator::{Bindings, Options, RelPath};
use crate::model::Contract;

/// The manifest's file name in the output directory.
pub const MANIFEST: &str = "telos-bind.json";
/// The manifest's `manifest` field.
pub const MANIFEST_FORMAT: &str = "telos.bind-manifest";
/// The manifest format's version.
pub const MANIFEST_VERSION: u64 = 1;

/// What `telos bind` records next to the bindings it wrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Always [`MANIFEST_FORMAT`].
    pub manifest: String,
    /// Always [`MANIFEST_VERSION`].
    pub version: u64,
    /// The target.
    pub target: String,
    /// The entry module's id.
    pub module: String,
    /// The bound entries, in the contract's order.
    pub entries: Vec<String>,
    /// The target's `--option` settings.
    pub options: BTreeMap<String, String>,
    /// The bound contract.
    pub contract: ManifestContract,
    /// The contract's `compatibility`: what produced it.
    pub compatibility: ManifestCompatibility,
    /// The files written, by path, with their digests.
    pub files: Vec<ManifestFile>,
}

/// The contract a manifest's bindings were generated from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestContract {
    /// The contract format version.
    pub version: u64,
    /// [`Contract::fingerprint`].
    pub fingerprint: String,
}

/// The implementation and standard library that produced the contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestCompatibility {
    /// `compatibility.implementation`.
    pub implementation: String,
    /// `compatibility.std`.
    pub std: String,
}

/// A file a manifest lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFile {
    /// Its path under the output directory.
    pub path: String,
    /// [`digest`] of its bytes.
    pub digest: String,
}

impl Manifest {
    /// The manifest of `bindings`, generated for `target` from `contract`.
    #[must_use]
    pub fn new(target: &str, contract: &Contract, options: &Options, bindings: &Bindings) -> Self {
        let mut files: Vec<ManifestFile> = bindings
            .files()
            .iter()
            .map(|f| ManifestFile {
                path: f.path.as_str().to_owned(),
                digest: digest(f.contents.as_bytes()),
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Self {
            manifest: MANIFEST_FORMAT.to_owned(),
            version: MANIFEST_VERSION,
            target: target.to_owned(),
            module: contract.module.clone(),
            entries: contract.entries.iter().map(|e| e.name.clone()).collect(),
            options: options.iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
            contract: ManifestContract {
                version: contract.version,
                fingerprint: contract.fingerprint().to_owned(),
            },
            compatibility: ManifestCompatibility {
                implementation: contract.compatibility.implementation.clone(),
                std: contract.compatibility.std.clone(),
            },
            files,
        }
    }

    /// The manifest's text: pretty JSON with a final newline.
    #[must_use]
    pub fn encode(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Read a manifest `telos bind` wrote: `None` for anything else, including a
    /// manifest listing a path that is not a plain relative path.
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let m: Self = serde_json::from_str(text).ok()?;
        let ours = m.manifest == MANIFEST_FORMAT && m.version == MANIFEST_VERSION;
        (ours && m.files.iter().all(|f| RelPath::new(&f.path).is_ok() && f.path != MANIFEST))
            .then_some(m)
    }
}

/// What a run does to one path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Write a file that does not exist.
    Create,
    /// Replace a file this tool wrote and nobody edited.
    Update,
    /// Nothing: the file already holds these bytes.
    Unchanged,
    /// Delete a file this tool wrote before and no longer generates.
    Remove,
    /// Refuse, unless forced and the conflict allows it.
    Conflict(Conflict),
}

/// Why a path is not simply written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// A file this tool did not write (no manifest lists it). Forced: replaced.
    Foreign,
    /// A file this tool wrote, edited since. Forced: replaced.
    Edited,
    /// A file this tool wrote and no longer generates, edited since. Forced: kept.
    EditedStale,
    /// A symbolic link, a directory, or a file where a directory belongs, at the
    /// path or above it. Never forced.
    Blocked,
}

impl Conflict {
    /// Whether `--force` lets the run proceed.
    #[must_use]
    pub const fn forceable(self) -> bool {
        !matches!(self, Self::Blocked)
    }
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Foreign => "exists and was not written by telos bind",
            Self::Edited => "was edited since telos bind wrote it",
            Self::EditedStale => "is no longer generated but was edited since telos bind wrote it",
            Self::Blocked => "is a symbolic link, a directory or below a file; not touched",
        })
    }
}

/// One path of a [`Plan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The path under the output directory.
    pub path: String,
    /// What happens to it.
    pub action: Action,
}

/// What writing some bindings into a directory would change.
#[derive(Clone, Debug)]
pub struct Plan {
    out: PathBuf,
    changes: Vec<Change>,
    contents: BTreeMap<String, String>,
}

/// Why [`Plan::apply`] wrote nothing, or stopped.
#[derive(Debug)]
pub enum ApplyError {
    /// Paths the run refuses to touch (all of them, forceable or not).
    Conflicts(Vec<Change>),
    /// A file system error; files renamed into place before it stay.
    Io(io::Error),
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflicts(c) => write!(f, "{} path(s) in the way", c.len()),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ApplyError {}

impl From<io::Error> for ApplyError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// What an existing path is.
enum Found {
    Missing,
    File(Vec<u8>),
    Blocked,
}

/// Look at `out/path` without following symbolic links, at the path or above it.
fn look(out: &Path, path: &str) -> io::Result<Found> {
    let mut dir = out.to_path_buf();
    let parts: Vec<&str> = path.split('/').collect();
    let (last, parents) = parts.split_last().unwrap_or((&"", &[]));
    for part in parents {
        dir.push(part);
        match fs::symlink_metadata(&dir) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Ok(Found::Blocked),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Found::Missing),
            Err(e) => return Err(e),
        }
    }
    dir.push(last);
    match fs::symlink_metadata(&dir) {
        Ok(m) if m.is_file() => Ok(Found::File(fs::read(&dir)?)),
        Ok(_) => Ok(Found::Blocked),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Found::Missing),
        Err(e) => Err(e),
    }
}

/// The plan for writing `bindings` and `manifest` into `out`.
///
/// # Errors
///
/// A file system error other than a missing path while looking at `out`.
pub fn plan(out: &Path, manifest: &Manifest, bindings: &Bindings) -> io::Result<Plan> {
    match fs::metadata(out) {
        Ok(m) if !m.is_dir() => {
            return Err(io::Error::other(format!("{} is not a directory", out.display())));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut contents: BTreeMap<String, String> =
        bindings.files().iter().map(|f| (f.path.as_str().to_owned(), f.contents.clone())).collect();
    let manifest_text = manifest.encode();
    let mut changes = Vec::new();
    // The previous manifest: what this tool owns here, and what it wrote.
    let previous = match look(out, MANIFEST)? {
        Found::Missing => {
            changes.push(Change { path: MANIFEST.to_owned(), action: Action::Create });
            None
        }
        Found::Blocked => {
            changes.push(Change {
                path: MANIFEST.to_owned(),
                action: Action::Conflict(Conflict::Blocked),
            });
            None
        }
        Found::File(bytes) => {
            let decoded = std::str::from_utf8(&bytes).ok().and_then(Manifest::decode);
            let action = match &decoded {
                None => Action::Conflict(Conflict::Foreign),
                Some(_) if bytes == manifest_text.as_bytes() => Action::Unchanged,
                Some(_) => Action::Update,
            };
            changes.push(Change { path: MANIFEST.to_owned(), action });
            decoded
        }
    };
    let owned: BTreeMap<&str, &str> = previous
        .iter()
        .flat_map(|m| m.files.iter().map(|f| (f.path.as_str(), f.digest.as_str())))
        .collect();
    for (path, text) in &contents {
        let action = match look(out, path)? {
            Found::Missing => Action::Create,
            Found::Blocked => Action::Conflict(Conflict::Blocked),
            Found::File(bytes) if bytes == text.as_bytes() => Action::Unchanged,
            Found::File(bytes) => match owned.get(path.as_str()) {
                Some(d) if *d == digest(&bytes) => Action::Update,
                Some(_) => Action::Conflict(Conflict::Edited),
                None => Action::Conflict(Conflict::Foreign),
            },
        };
        changes.push(Change { path: path.clone(), action });
    }
    for (path, recorded) in &owned {
        if contents.contains_key(*path) {
            continue;
        }
        match look(out, path)? {
            Found::File(bytes) if digest(&bytes) == *recorded => {
                changes.push(Change { path: (*path).to_owned(), action: Action::Remove });
            }
            Found::File(_) => changes.push(Change {
                path: (*path).to_owned(),
                action: Action::Conflict(Conflict::EditedStale),
            }),
            // Gone already, or no longer a file of ours: nothing to remove.
            Found::Missing | Found::Blocked => {}
        }
    }
    // The manifest is written last; list it last too.
    let at = changes.iter().position(|c| c.path == MANIFEST).unwrap_or(0);
    let manifest_change = changes.remove(at);
    changes.push(manifest_change);
    contents.insert(MANIFEST.to_owned(), manifest_text);
    Ok(Plan { out: out.to_path_buf(), changes, contents })
}

impl Plan {
    /// Every path the run looks at: the manifest first, then the generated files by
    /// path, then files to remove.
    #[must_use]
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// The conflicts.
    pub fn conflicts(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter().filter(|c| matches!(c.action, Action::Conflict(_)))
    }

    /// Whether the directory already holds exactly these bindings and manifest.
    #[must_use]
    pub fn is_current(&self) -> bool {
        self.changes.iter().all(|c| c.action == Action::Unchanged)
    }

    /// Carry out the plan. Without `force` any conflict stops it before anything is
    /// written; with `force` only a [`Conflict::Blocked`] does.
    ///
    /// # Errors
    ///
    /// [`ApplyError::Conflicts`] when the plan has conflicts it may not override,
    /// [`ApplyError::Io`] when writing fails.
    pub fn apply(&self, force: bool) -> Result<(), ApplyError> {
        let refused: Vec<Change> = self
            .conflicts()
            .filter(|c| match c.action {
                Action::Conflict(k) => !force || !k.forceable(),
                _ => false,
            })
            .cloned()
            .collect();
        if !refused.is_empty() {
            let all = if force { refused } else { self.conflicts().cloned().collect() };
            return Err(ApplyError::Conflicts(all));
        }
        fs::create_dir_all(&self.out)?;
        let mut manifest = None;
        for change in &self.changes {
            let write = match change.action {
                Action::Create | Action::Update => true,
                Action::Conflict(Conflict::Foreign | Conflict::Edited) => force,
                Action::Remove => {
                    self.remove(&change.path)?;
                    false
                }
                Action::Unchanged | Action::Conflict(_) => false,
            };
            if !write {
                continue;
            }
            if change.path == MANIFEST {
                manifest = Some(change);
            } else {
                self.write(&change.path)?;
            }
        }
        if let Some(change) = manifest {
            self.write(&change.path)?;
        }
        Ok(())
    }

    fn write(&self, path: &str) -> io::Result<()> {
        let target = self.out.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let temp = target.with_file_name(format!(".{name}.telos-bind-tmp"));
        // A temporary left by an interrupted run may be anything; never open it.
        match fs::remove_file(&temp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let text = self.contents.get(path).map_or("", String::as_str);
        let result = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|()| f.sync_all()))
            .and_then(|()| fs::rename(&temp, &target));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    fn remove(&self, path: &str) -> io::Result<()> {
        let target = self.out.join(path);
        fs::remove_file(&target)?;
        // Remove the directories the file leaves empty, up to the output directory.
        let mut dir = target.parent();
        while let Some(d) = dir {
            if d == self.out || fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
        Ok(())
    }
}
