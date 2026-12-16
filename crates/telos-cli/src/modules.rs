//! The CLI's module host (spec §11.5): imports resolve against the directory of the
//! entry script.
//!
//! The entry `app/main.telos` is the module `main` and `import counters/local` names
//! `app/counters/local.telos`, whatever module writes it: a logical path is
//! root-relative, so it is also the module's canonical id. A script on standard input
//! resolves its imports against the working directory. The core (`telos-modules`)
//! asks; this host is the only part that reads files.
//!
//! Imports stay under the root: a logical path has no `.` or `..` segment, and a
//! file reached through a symbolic link that leaves the root does not resolve.

use std::path::{Path, PathBuf};

use telos_core::Source;
use telos_modules::{Linked, Loaded, ModuleHost, ModuleId, Rejected, load_graph};

use crate::input;

/// The module graph of the script at `file` (or standard input).
pub(crate) enum Graph {
    /// Every module loaded, linked into one program.
    Linked(Linked),
    /// Syntax, loading or name errors.
    Rejected(Rejected),
}

impl Graph {
    /// The entry's source name, for the `name: status` line.
    pub(crate) fn name(&self) -> &str {
        let sources = match self {
            Self::Linked(l) => &l.sources,
            Self::Rejected(r) => &r.sources,
        };
        sources.iter().next().map_or("<program>", |(_, s)| s.name())
    }
}

/// Read the entry (a read error is the reason, as [`input::read`] reports it) and
/// load its graph.
pub(crate) fn load(file: &str, stdin: &mut dyn std::io::Read) -> Result<Graph, String> {
    let entry = input::read(file, stdin)?;
    let root = if file == input::STDIN {
        PathBuf::from(".")
    } else {
        // `main.telos` has the parent `` (the working directory), which does not
        // canonicalize; spell it `.` so containment holds as for `./main.telos`.
        Path::new(file)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    };
    let id = Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|_| file != input::STDIN)
        .unwrap_or("main")
        .to_owned();
    let mut host = FileHost { root, entry_id: ModuleId::new(id), entry: Some(entry) };
    Ok(match load_graph(&mut host, file) {
        Ok(linked) => Graph::Linked(linked),
        Err(rejected) => Graph::Rejected(rejected),
    })
}

struct FileHost {
    root: PathBuf,
    entry_id: ModuleId,
    /// The entry, already read, until the graph asks for it.
    entry: Option<Source>,
}

impl FileHost {
    fn path(&self, module: &ModuleId) -> PathBuf {
        self.root.join(format!("{module}.telos"))
    }
}

impl ModuleHost for FileHost {
    fn resolve(
        &mut self,
        importer: Option<&ModuleId>,
        specifier: &str,
    ) -> Result<ModuleId, String> {
        if importer.is_none() {
            return Ok(self.entry_id.clone());
        }
        // The parser admits only identifiers between slashes; refuse anything else.
        if specifier.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
            return Err(format!("{specifier} is not a logical module path"));
        }
        let id = ModuleId::new(specifier);
        if id == self.entry_id {
            return Ok(id);
        }
        let path = self.path(&id);
        if !path.is_file() {
            return Err(format!("no file {}", path.display()));
        }
        // Containment: the file itself, symbolic links followed, is under the root.
        let inside = match (self.root.canonicalize(), path.canonicalize()) {
            (Ok(root), Ok(file)) => file.starts_with(root),
            _ => false,
        };
        if inside {
            Ok(id)
        } else {
            Err(format!("{} is outside {}", path.display(), self.root.display()))
        }
    }

    fn load(&mut self, module: &ModuleId) -> Result<Loaded, String> {
        if *module == self.entry_id
            && let Some(source) = self.entry.take()
        {
            return Ok(Loaded { origin: source.name().to_owned(), text: source.text().to_owned() });
        }
        let path = self.path(module);
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        Ok(Loaded { origin: path.display().to_string(), text })
    }
}
