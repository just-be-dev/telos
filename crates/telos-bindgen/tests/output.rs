//! Writing bindings: the manifest, overwrite and staleness rules, against a real
//! directory, with the `outline` target and a small fixture generator.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use telos_bindgen::output::{Action, ApplyError, Conflict, MANIFEST};
use telos_bindgen::{
    Bindings, Contract, GenerateError, Generator, Input, Manifest, OptionSpec, Options, Outline,
    Program, generate, plan,
};

fn contract() -> Contract {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../telos-cli/tests/fixtures/inventory/contract.json");
    Contract::parse(&fs::read_to_string(path).unwrap()).unwrap()
}

/// A fresh directory under the target directory's temp space.
fn scratch() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "telos-bindgen-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

/// A fixture target: one file per entry under `entries/`, and an index.
struct PerEntry;

impl Generator for PerEntry {
    fn target(&self) -> &'static str {
        "per-entry"
    }
    fn description(&self) -> &'static str {
        "test fixture"
    }
    fn options(&self) -> &'static [OptionSpec] {
        &[OptionSpec { name: "suffix", value: "TEXT", description: "appended to each file" }]
    }
    fn generate(&self, input: &Input<'_>) -> Result<Bindings, GenerateError> {
        let suffix = input.options.get("suffix").unwrap_or("");
        let mut b = Bindings::new();
        for e in &input.contract.entries {
            b.add(&format!("entries/{}.txt", e.name), format!("{}{suffix}\n", e.signature))?;
        }
        b.add("index.txt", format!("{}\n", input.contract.fingerprint()))?;
        Ok(b)
    }
}

fn bind(
    dir: &Path,
    contract: &Contract,
    options: &Options,
    force: bool,
) -> Result<Vec<(String, Action)>, ApplyError> {
    let program = Program::default();
    let input = Input { contract, program: &program, options };
    let bindings = generate(&PerEntry, &input).unwrap();
    let manifest = Manifest::new("per-entry", contract, options, &bindings);
    let plan = plan(dir, &manifest, &bindings).unwrap();
    plan.apply(force)?;
    Ok(plan.changes().iter().map(|c| (c.path.clone(), c.action.clone())).collect())
}

fn is_current(dir: &Path, contract: &Contract, options: &Options) -> bool {
    let program = Program::default();
    let input = Input { contract, program: &program, options };
    let bindings = generate(&PerEntry, &input).unwrap();
    let manifest = Manifest::new("per-entry", contract, options, &bindings);
    plan(dir, &manifest, &bindings).unwrap().is_current()
}

fn action(changes: &[(String, Action)], path: &str) -> Action {
    changes.iter().find(|(p, _)| p == path).map(|(_, a)| a.clone()).unwrap()
}

#[test]
fn a_run_creates_then_leaves_alone_then_updates() {
    let dir = scratch();
    let c = contract();
    let none = Options::default();
    assert!(!is_current(&dir, &c, &none));
    let first = bind(&dir, &c, &none, false).unwrap();
    assert!(first.iter().all(|(_, a)| *a == Action::Create), "{first:?}");
    assert!(dir.join("entries/restock.txt").is_file() && dir.join(MANIFEST).is_file());
    assert!(is_current(&dir, &c, &none));
    let again = bind(&dir, &c, &none, false).unwrap();
    assert!(again.iter().all(|(_, a)| *a == Action::Unchanged), "{again:?}");
    // New settings change the files; the tool updates what it wrote.
    let suffixed = Options::new([("suffix", "!")]);
    assert!(!is_current(&dir, &c, &suffixed));
    let updated = bind(&dir, &c, &suffixed, false).unwrap();
    assert_eq!(action(&updated, "entries/restock.txt"), Action::Update);
    assert_eq!(action(&updated, MANIFEST), Action::Update);
    assert!(fs::read_to_string(dir.join("entries/restock.txt")).unwrap().ends_with("!\n"));
    // Nothing but the bindings and the manifest was written: no temporaries left.
    let mut top: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    top.sort();
    assert_eq!(top, ["entries", "index.txt", MANIFEST]);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn files_it_did_not_write_or_that_were_edited_are_refused_unless_forced() {
    let dir = scratch();
    let c = contract();
    let none = Options::default();
    // A foreign file where a binding goes.
    fs::create_dir_all(dir.join("entries")).unwrap();
    fs::write(dir.join("entries/restock.txt"), "mine\n").unwrap();
    fs::write(dir.join("notes.md"), "kept\n").unwrap();
    let Err(ApplyError::Conflicts(conflicts)) = bind(&dir, &c, &none, false) else { panic!() };
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].action, Action::Conflict(Conflict::Foreign));
    assert!(!dir.join(MANIFEST).exists(), "nothing is written on a conflict");
    let forced = bind(&dir, &c, &none, true).unwrap();
    assert_eq!(action(&forced, "entries/restock.txt"), Action::Conflict(Conflict::Foreign));
    assert_ne!(fs::read_to_string(dir.join("entries/restock.txt")).unwrap(), "mine\n");
    assert_eq!(fs::read_to_string(dir.join("notes.md")).unwrap(), "kept\n");
    // A generated file edited since: refused, then replaced when forced.
    fs::write(dir.join("index.txt"), "edited\n").unwrap();
    assert!(!is_current(&dir, &c, &none));
    let Err(ApplyError::Conflicts(edited)) = bind(&dir, &c, &none, false) else { panic!() };
    assert_eq!(edited[0].action, Action::Conflict(Conflict::Edited));
    bind(&dir, &c, &none, true).unwrap();
    assert!(is_current(&dir, &c, &none));
    // A manifest that is not ours is foreign too; files that already hold exactly
    // what would be written are not in the way.
    fs::write(dir.join(MANIFEST), "{}").unwrap();
    let Err(ApplyError::Conflicts(manifest)) = bind(&dir, &c, &none, false) else { panic!() };
    assert_eq!(manifest.len(), 1, "{manifest:?}");
    assert_eq!(
        (manifest[0].path.as_str(), &manifest[0].action),
        (MANIFEST, &Action::Conflict(Conflict::Foreign))
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn files_no_longer_generated_are_removed_unless_edited() {
    let dir = scratch();
    let all = contract();
    let none = Options::default();
    bind(&dir, &all, &none, false).unwrap();
    // Bind fewer entries: their files go, and so do directories left empty.
    let mut fewer = all.clone();
    fewer.entries.retain(|e| e.name != "account" && e.name != "charge");
    fs::write(dir.join("entries/charge.txt"), "edited\n").unwrap();
    let Err(ApplyError::Conflicts(c)) = bind(&dir, &fewer, &none, false) else { panic!() };
    assert_eq!(
        (c[0].path.as_str(), &c[0].action),
        ("entries/charge.txt", &Action::Conflict(Conflict::EditedStale))
    );
    let forced = bind(&dir, &fewer, &none, true).unwrap();
    assert_eq!(action(&forced, "entries/account.txt"), Action::Remove);
    assert!(!dir.join("entries/account.txt").exists());
    assert_eq!(fs::read_to_string(dir.join("entries/charge.txt")).unwrap(), "edited\n");
    assert!(is_current(&dir, &fewer, &none));
    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn symbolic_links_are_never_written_through() {
    let dir = scratch();
    let outside = scratch();
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("entries")).unwrap();
    let c = contract();
    let Err(ApplyError::Conflicts(blocked)) = bind(&dir, &c, &Options::default(), true) else {
        panic!()
    };
    assert!(blocked.iter().all(|b| b.action == Action::Conflict(Conflict::Blocked)), "{blocked:?}");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&outside).unwrap();
}

#[test]
fn a_manifest_naming_paths_outside_the_directory_is_not_trusted() {
    let dir = scratch();
    let c = contract();
    let none = Options::default();
    bind(&dir, &c, &none, false).unwrap();
    let victim = scratch();
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("keep.txt"), "x").unwrap();
    let text = fs::read_to_string(dir.join(MANIFEST)).unwrap();
    let rel = format!("../{}/keep.txt", victim.file_name().unwrap().to_str().unwrap());
    let evil = text.replace("\"index.txt\"", &format!("\"{rel}\""));
    assert!(Manifest::decode(&evil).is_none());
    fs::write(dir.join(MANIFEST), evil).unwrap();
    let _ = bind(&dir, &c, &none, true).unwrap();
    assert!(victim.join("keep.txt").exists());
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&victim).unwrap();
}

#[test]
fn generators_are_checked_for_options_paths_and_output() {
    let c = contract();
    let program = Program::default();
    let unknown = Options::new([("nope", "1")]);
    let input = Input { contract: &c, program: &program, options: &unknown };
    let err = generate(&PerEntry, &input).unwrap_err();
    assert_eq!(err.to_string(), "option nope: unknown; the per-entry target takes suffix");
    let err = generate(&Outline, &input).unwrap_err();
    assert_eq!(err.to_string(), "option nope: the outline target takes no options");

    let mut b = Bindings::new();
    for bad in ["", "/abs", "a/../b", "a//b", "./a", "a\\b", "c:x", MANIFEST] {
        assert!(b.add(bad, "").is_err(), "{bad}");
    }
    b.add("a/b.rs", "").unwrap();
    assert!(b.add("a/b.rs", "").is_err());
    assert!(b.add("a", "").is_err());
    assert!(b.add("a/b.rs/c", "").is_err());

    struct Nothing;
    impl Generator for Nothing {
        fn target(&self) -> &'static str {
            "nothing"
        }
        fn description(&self) -> &'static str {
            ""
        }
        fn generate(&self, _: &Input<'_>) -> Result<Bindings, GenerateError> {
            Ok(Bindings::new())
        }
    }
    let none = Options::default();
    let input = Input { contract: &c, program: &program, options: &none };
    assert_eq!(generate(&Nothing, &input).unwrap_err(), GenerateError::Empty);
}

/// The outline of the inventory contract against the recorded one
/// (`TELOS_BLESS=1` re-records it).
#[test]
fn the_inventory_outline_is_recorded() {
    let c = contract();
    let program = Program::default();
    let none = Options::default();
    let bindings =
        generate(&Outline, &Input { contract: &c, program: &program, options: &none }).unwrap();
    let text = &bindings.files()[0].contents;
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/inventory.outline.md");
    if std::env::var_os("TELOS_BLESS").is_some() {
        fs::write(&golden, text).unwrap();
        return;
    }
    let recorded = fs::read_to_string(&golden).unwrap_or_default();
    assert!(
        recorded == *text,
        "tests/fixtures/inventory.outline.md is stale; re-record with \
         TELOS_BLESS=1 cargo test -p telos-bindgen --test output outline\n{text}"
    );
}
