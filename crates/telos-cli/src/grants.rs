//! `--grant EFFECT`: from the spelling on the command line to the linked name the
//! program declares (see `telos_modules::link`).
//!
//! An effect of the entry script, or of a built-in module (`std/module`), keeps its
//! plain name and is granted as `Ask`. An effect declared in an imported module is
//! linked as `Ask@counters/local`; it is granted by its module and name:
//!
//! - `counters/local.Ask`, the module path the CLI resolves (always unambiguous),
//! - `local.Ask`, the path's last segment, as diagnostics print it, when exactly one
//!   imported module with that last segment declares `Ask`, or
//! - `Ask@counters/local`, the linked name itself.
//!
//! Nothing is granted implicitly: a plain `Ask` never selects an imported effect, and
//! a last segment that names several modules is refused. Each grant names one effect.

use telos::embed::Program;

/// The linked effect names for `spellings`, in order, or why one does not name
/// exactly one declared effect.
pub(crate) fn resolve(program: &Program, spellings: &[String]) -> Result<Vec<String>, String> {
    let declared: Vec<&str> = program.effects().collect();
    spellings.iter().map(|s| resolve_one(&declared, s)).collect()
}

fn resolve_one(declared: &[&str], spelling: &str) -> Result<String, String> {
    let undeclared = || format!("Capability {spelling} is not an effect declared by the script");
    // A plain name of the entry or a built-in module, or a linked name.
    if declared.contains(&spelling) {
        return Ok(spelling.to_owned());
    }
    if spelling.contains('@') {
        return Err(undeclared());
    }
    let Some((module, name)) = spelling.rsplit_once('.') else {
        // A plain name never selects an imported effect; say how to name one.
        let imported: Vec<String> = declared
            .iter()
            .filter_map(|d| d.split_once('@'))
            .filter(|(n, _)| *n == spelling)
            .map(|(n, m)| format!("{m}.{n}"))
            .collect();
        return Err(if imported.is_empty() {
            undeclared()
        } else {
            format!("{}; an imported effect is granted as {}", undeclared(), imported.join(" or "))
        });
    };
    if let Some(exact) = declared.iter().find(|d| d.split_once('@') == Some((name, module))) {
        return Ok((*exact).to_owned());
    }
    let matches: Vec<&str> = declared
        .iter()
        .copied()
        .filter(|d| {
            d.split_once('@')
                .is_some_and(|(n, m)| n == name && m.rsplit('/').next() == Some(module))
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok((*one).to_owned()),
        [] => Err(undeclared()),
        many => {
            let full: Vec<String> = many
                .iter()
                .filter_map(|d| d.split_once('@'))
                .map(|(n, m)| format!("{m}.{n}"))
                .collect();
            Err(format!(
                "Capability {spelling} is ambiguous: it could be {}; write the module path",
                full.join(" or ")
            ))
        }
    }
}

/// `effect` (a linked name) as a grant spells it: `Ask`, or `counters/local.Ask`.
pub(crate) fn spell(effect: &str) -> String {
    match effect.split_once('@') {
        Some((name, module)) => format!("{module}.{name}"),
        None => effect.to_owned(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{resolve_one, spell};

    const DECLARED: &[&str] =
        &["Ask", "Module", "Ask@io", "Log@a/util", "Log@b/util", "Tick@counters/local"];

    #[test]
    fn spellings_select_one_declared_effect() {
        let ok = |s: &str| resolve_one(DECLARED, s).unwrap();
        assert_eq!(ok("Ask"), "Ask");
        assert_eq!(ok("Module"), "Module");
        assert_eq!(ok("io.Ask"), "Ask@io");
        assert_eq!(ok("a/util.Log"), "Log@a/util");
        assert_eq!(ok("counters/local.Tick"), "Tick@counters/local");
        assert_eq!(ok("local.Tick"), "Tick@counters/local");
        assert_eq!(ok("Tick@counters/local"), "Tick@counters/local");
        assert_eq!(ok("Ask@io"), "Ask@io");
    }

    #[test]
    fn nothing_is_granted_implicitly_or_ambiguously() {
        let err = |s: &str| resolve_one(DECLARED, s).unwrap_err();
        assert_eq!(
            err("Tick"),
            "Capability Tick is not an effect declared by the script; an imported effect \
             is granted as counters/local.Tick"
        );
        assert_eq!(
            err("util.Log"),
            "Capability util.Log is ambiguous: it could be a/util.Log or b/util.Log; write \
             the module path"
        );
        for s in ["Tick@local", "Ask@main", "io.Nope", "main.Ask", "counters.Tick", "Nope"] {
            assert_eq!(err(s), format!("Capability {s} is not an effect declared by the script"));
        }
    }

    #[test]
    fn requests_spell_effects_as_grants_do() {
        assert_eq!(spell("Ask"), "Ask");
        assert_eq!(spell("Tick@counters/local"), "counters/local.Tick");
    }
}
