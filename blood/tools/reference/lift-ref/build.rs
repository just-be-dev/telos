//! The passes under test are private to telos-check, so this crate compiles a copy of its
//! sources as its own modules. The copy lives in OUT_DIR; the only edits widen visibility.
use std::{env, fs, path::{Path, PathBuf}};

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("directory");
    for entry in fs::read_dir(from).expect("sources") {
        let path = entry.expect("entry").path();
        let mut target = to.join(path.file_name().expect("name"));
        if path.is_dir() {
            copy(&path, &target);
            continue;
        }
        // A module loaded with #[path] looks for its children beside itself.
        let module = path.with_extension("");
        if module.is_dir() {
            let inside = to.join(module.file_name().expect("name"));
            fs::create_dir_all(&inside).expect("directory");
            target = inside.join("mod.rs");
        }
        let mut text = fs::read_to_string(&path).expect("reads");
        if path.ends_with("checker/members.rs") || path.ends_with("checker/conditional.rs") {
            // Fields of the expansion state, which the dump prints.
            for field in ["dots", "arms", "origins", "count", "name", "family", "key", "sites", "calls", "templates"] {
                text = text.replace(&format!("\n    {field}: "), &format!("\n    pub(crate) {field}: "));
            }
            text = text.replace("pub(super)", "pub(crate)").replace("\nstruct Demand", "\npub(crate) struct Demand");
        }
        if path.ends_with("checker/mod.rs") {
            text = text.replace("\nmod conditional;", "\npub(crate) mod conditional;");
        }
        if path.ends_with("src/lib.rs") {
            text = text
                .lines()
                .filter(|l| !l.starts_with("//!") && !l.starts_with("#!["))
                .map(|l| match l.strip_prefix("pub ").unwrap_or(l).strip_prefix("mod ").and_then(|m| m.strip_suffix(';')) {
                    Some(m) => {
                        let file = if from.join(m).is_dir() { format!("{m}/mod.rs") } else { format!("{m}.rs") };
                        format!("#[path = {:?}]\n{l}\n", to.join(file))
                    }
                    None => format!("{l}\n"),
                })
                .collect();
        }
        fs::write(&target, text).expect("writes");
    }
}

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let sources = root.join("../../../../crates/telos-check/src");
    println!("cargo::rerun-if-changed={}", sources.display());
    copy(&sources, &PathBuf::from(env::var("OUT_DIR").expect("set by cargo")).join("src"));
}
