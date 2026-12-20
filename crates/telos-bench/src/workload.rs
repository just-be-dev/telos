//! Workloads: `.telos` files whose leading comment block describes the run.
//!
//! ```text
//! // One line saying what the workload exercises.
//! // kind: stress            (or realistic)
//! // entry: main             (optional; main by default)
//! // grant: Host             (optional, repeatable: effects the host grants)
//! // expect: 2000000         (the result, as `HostValue`'s Display prints it)
//! ```
//!
//! The benchmark host answers every operation that reaches it with its first Int
//! argument plus one.

use std::path::{Path, PathBuf};

/// One benchmark program.
pub(crate) struct Workload {
    pub(crate) name: String,
    pub(crate) source: PathBuf,
    pub(crate) kind: String,
    pub(crate) entry: String,
    pub(crate) grants: Vec<String>,
    pub(crate) expect: String,
}

/// The workloads in `sources` (files, or directories searched one level deep for
/// `.telos` files), by name, restricted to `only` when it is not empty.
pub(crate) fn discover(sources: &[PathBuf], only: &[String]) -> Result<Vec<Workload>, String> {
    let mut files = Vec::new();
    for source in sources {
        if source.is_dir() {
            let entries = std::fs::read_dir(source)
                .map_err(|e| format!("cannot list {}: {e}", source.display()))?;
            for entry in entries {
                let path = entry.map_err(|e| e.to_string())?.path();
                if path.extension().is_some_and(|x| x == "telos") {
                    files.push(path);
                }
            }
        } else {
            files.push(source.clone());
        }
    }
    files.sort();
    let mut workloads = Vec::new();
    for file in files {
        let w = read(&file)?;
        if only.is_empty() || only.contains(&w.name) {
            workloads.push(w);
        }
    }
    if let Some(missing) = only.iter().find(|n| !workloads.iter().any(|w| &w.name == *n)) {
        return Err(format!("no workload named {missing}"));
    }
    Ok(workloads)
}

fn read(path: &Path) -> Result<Workload, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut w = Workload {
        name,
        source: path.to_owned(),
        kind: "stress".to_owned(),
        entry: "main".to_owned(),
        grants: Vec::new(),
        expect: String::new(),
    };
    let mut expect = None;
    for line in text.lines() {
        let Some(comment) = line.strip_prefix("//") else { break };
        let comment = comment.trim();
        if let Some((key, value)) = comment.split_once(':') {
            let value = value.trim().to_owned();
            match key.trim() {
                "kind" => w.kind = value,
                "entry" => w.entry = value,
                "grant" => w.grants.push(value),
                "expect" => expect = Some(value),
                _ => {}
            }
        }
    }
    w.expect = expect.ok_or(format!("{}: no `// expect:` line in its header", path.display()))?;
    Ok(w)
}
