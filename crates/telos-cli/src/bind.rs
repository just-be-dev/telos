//! `telos bind`: host bindings for a script's entries, written by a target of
//! `telos-bindgen` into an output directory it manages (see `docs/telos-bind.md`).
//!
//! The program is loaded as `telos inspect` loads it; its host contract goes through
//! the JSON document (`telos_bindgen::Contract::parse`), so a generator sees exactly
//! what `inspect` prints.

use std::io;
use std::path::Path;

use telos_bindgen::output::{Action, ApplyError, Conflict};
use telos_bindgen::{
    Contract, GenerateError, Generator, Input, Manifest, Options, Outline, Program, Registry,
    SourceFile,
};

use crate::cli::{BindOptions, Io};
use crate::exit::Exit;
use crate::inspect;

/// Targets later work adds; named so `--target rust` says "not yet" rather than
/// "unknown".
const PLANNED: &[&str] = &["rust"];

/// The targets compiled into this binary. A backend crate adds one line here.
pub(crate) fn registry() -> Registry {
    let mut registry = Registry::new();
    let builtins: Vec<Box<dyn Generator>> = vec![
        Box::new(Outline),
        Box::new(telos_bindgen_typescript::TypeScript),
        Box::new(telos_bindgen_typescript::EffectTs),
    ];
    for generator in builtins {
        // Built-in names are fixed and distinct; a clash is caught by the tests.
        let _ = registry.register(generator);
    }
    registry
}

/// `telos bind --list-targets`.
pub(crate) fn list_targets(registry: &Registry, io: &mut Io<'_>) -> io::Result<Exit> {
    for g in registry.iter() {
        writeln!(io.out, "{:<12} {}", g.target(), g.description())?;
        for o in g.options() {
            writeln!(io.out, "{:<12}   --option {}={}  {}", "", o.name, o.value, o.description)?;
        }
    }
    for p in PLANNED.iter().filter(|p| registry.get(p).is_none()) {
        writeln!(io.out, "{p:<12} (planned; not in this build)")?;
    }
    Ok(Exit::Ok)
}

fn available(registry: &Registry) -> String {
    registry.iter().map(Generator::target).collect::<Vec<_>>().join(", ")
}

/// `telos bind` with the targets of `registry`.
pub(crate) fn bind(
    registry: &Registry,
    options: &BindOptions,
    io: &mut Io<'_>,
) -> io::Result<Exit> {
    let Some(generator) = registry.get(&options.target) else {
        let target = &options.target;
        if PLANNED.contains(&target.as_str()) {
            writeln!(
                io.err,
                "telos: the {target} target is not available in this build yet (available: {})",
                available(registry)
            )?;
            return Ok(Exit::Unsupported);
        }
        writeln!(io.err, "telos: unknown target `{target}` (available: {})", available(registry))?;
        return Ok(Exit::Usage);
    };
    let verified = match inspect::load(&options.file, io)? {
        Ok(v) => v,
        Err(exit) => return Ok(exit),
    };
    let name = verified.name.clone();
    let explicit = !options.entries.is_empty();
    let mut contract = match load_contract(&verified, explicit.then_some(&options.entries[..]), io)?
    {
        Ok(c) => c,
        Err(exit) => return Ok(exit),
    };
    let unsupported: Vec<(String, String)> = contract
        .entries
        .iter()
        .filter(|e| !e.is_supported())
        .map(|e| (e.name.clone(), e.unsupported.join("; ")))
        .collect();
    if explicit && !unsupported.is_empty() {
        for (entry, why) in &unsupported {
            writeln!(io.err, "{name}: error[bind]: entry {entry} has no host binding: {why}")?;
        }
        return Ok(Exit::Unsupported);
    }
    if !unsupported.is_empty() {
        for (entry, why) in &unsupported {
            writeln!(io.err, "{name}: note: skipping entry {entry}: {why}")?;
        }
        let keep: Vec<String> =
            contract.entries.iter().filter(|e| e.is_supported()).map(|e| e.name.clone()).collect();
        if keep.is_empty() {
            writeln!(io.err, "{name}: error[bind]: no entry can be bound")?;
            return Ok(Exit::Unsupported);
        }
        // Again with the bound entries only, so the contract reaches what they reach.
        contract = match load_contract(&verified, Some(&keep), io)? {
            Ok(c) => c,
            Err(exit) => return Ok(exit),
        };
    }
    if contract.entries.is_empty() {
        writeln!(io.err, "{name}: error[bind]: the entry module has no functions to bind")?;
        return Ok(Exit::Usage);
    }
    let program = Program {
        entry: options.file.clone(),
        sources: verified
            .sources
            .iter()
            .map(|(n, t)| SourceFile { name: n.clone(), text: t.clone() })
            .collect(),
    };
    let settings = Options::new(options.options.iter().cloned());
    let input = Input { contract: &contract, program: &program, options: &settings };
    let bindings = match telos_bindgen::generate(generator, &input) {
        Ok(b) => b,
        Err(e) => {
            writeln!(io.err, "{name}: error[bind]: {}: {e}", generator.target())?;
            return Ok(match e {
                GenerateError::InvalidOption { .. } => Exit::Usage,
                GenerateError::Unsupported { .. } => Exit::Unsupported,
                GenerateError::InvalidPath { .. } | GenerateError::Empty => Exit::Internal,
            });
        }
    };
    let manifest = Manifest::new(generator.target(), &contract, &settings, &bindings);
    let out = Path::new(&options.out);
    let plan = match telos_bindgen::plan(out, &manifest, &bindings) {
        Ok(p) => p,
        Err(e) => {
            writeln!(io.err, "telos: {}: {e}", options.out)?;
            return Ok(Exit::Conflict);
        }
    };
    let shown = |path: &str| out.join(path).display().to_string();
    if options.check {
        if plan.is_current() {
            return Ok(Exit::Ok);
        }
        for c in plan.changes() {
            let what = match &c.action {
                Action::Unchanged => continue,
                Action::Create => "missing".to_owned(),
                Action::Update => "out of date".to_owned(),
                Action::Remove => "no longer generated".to_owned(),
                Action::Conflict(k) => k.to_string(),
            };
            writeln!(io.err, "{}: {what}", shown(&c.path))?;
        }
        writeln!(
            io.err,
            "{}: stale bindings; run telos bind --target {} again",
            options.out,
            generator.target()
        )?;
        return Ok(Exit::Stale);
    }
    match plan.apply(options.force) {
        Ok(()) => {}
        Err(ApplyError::Conflicts(conflicts)) => {
            for c in &conflicts {
                if let Action::Conflict(k) = c.action {
                    writeln!(io.err, "{}: {k}", shown(&c.path))?;
                }
            }
            let forceable =
                conflicts.iter().all(|c| matches!(c.action, Action::Conflict(k) if k.forceable()));
            if forceable {
                writeln!(io.err, "telos: nothing written; --force replaces these files")?;
            } else {
                writeln!(io.err, "telos: nothing written")?;
            }
            return Ok(Exit::Conflict);
        }
        Err(ApplyError::Io(e)) => {
            writeln!(io.err, "telos: {}: {e}", options.out)?;
            return Ok(Exit::Io);
        }
    }
    let mut unchanged = 0;
    for c in plan.changes() {
        let verb = match c.action {
            Action::Create => "created",
            Action::Update => "updated",
            Action::Remove => "removed",
            Action::Conflict(Conflict::EditedStale) => "kept (edited)",
            Action::Conflict(_) => "replaced",
            Action::Unchanged => {
                unchanged += 1;
                continue;
            }
        };
        writeln!(io.out, "{verb} {}", shown(&c.path))?;
    }
    if unchanged > 0 {
        writeln!(io.out, "{unchanged} file(s) unchanged")?;
    }
    Ok(Exit::Ok)
}

/// The contract of `entries`, decoded as generators read it.
fn load_contract(
    verified: &inspect::Verified,
    entries: Option<&[String]>,
    io: &mut Io<'_>,
) -> io::Result<Result<Contract, Exit>> {
    let json = match verified.contract(entries) {
        Ok(j) => j,
        Err(e) => return inspect::contract_error(&verified.name, &e, io).map(Err),
    };
    match Contract::parse(&json.encode()) {
        Ok(c) => Ok(Ok(c)),
        Err(e) => {
            // The builder and the reader disagree: a bug, not the user's program.
            writeln!(io.err, "{}: internal error: {e}", verified.name)?;
            Ok(Err(Exit::Internal))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_targets_register_and_planned_ones_are_not_yet_built() {
        let registry = registry();
        let names: Vec<&str> = registry.iter().map(Generator::target).collect();
        assert_eq!(names, ["effect-ts", "outline", "typescript"]);
        // Every built-in registered (a duplicate or bad name would be dropped).
        let mut fresh = Registry::new();
        assert!(fresh.register(Box::new(Outline)).is_ok());
        assert!(fresh.register(Box::new(Outline)).is_err());
        assert!(PLANNED.iter().all(|p| registry.get(p).is_none()));
    }
}
