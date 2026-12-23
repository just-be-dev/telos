//! The standard modules: every logical path under `std/` belongs to the language and
//! is answered by the core, never by a host (spec §11.5 leaves paths to the host; this
//! implementation reserves the `std/` prefix).
//!
//! - `std/module` declares what the language itself needs (spec §11.6 puts
//!   `Module<T>` and `LoadError` there). Its declarations keep their plain names in
//!   the linked program, so a host sees the effect `Module` whichever module imported it.
//! - The library modules (`std/option`, `std/list`, ...) are the Telos sources in the
//!   repository's `std/` directory, compiled into this crate. The native CLI and the
//!   Wasm module therefore serve the same text, of one [`VERSION`], with no file system,
//!   network or checkout path involved. They are ordinary modules: their declarations
//!   get linked names (`map@std/list`), so they never collide with a program's own.
//!
//! Any other `std/` path does not resolve, and the host is not asked.

/// The version of the bundled standard library. Change it with the sources in `std/`.
pub const VERSION: &str = "0.4.0";

/// `std/module`: dynamic loading as an ordinary generic effect (spec §11.6).
const MODULE: &str =
    "// Dynamic loading (spec \u{a7}11.6): an ordinary generic effect, answered by a
// handler or the host. Loading a module is a request, never an import.
pub error LoadError(path: String, reason: String)

pub effect Module<T> =
    | Load(path: String) -> Result<T, LoadError>
";

/// One standard module: its logical path and its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StdModule {
    /// The logical path, e.g. `std/list`; also its module id.
    pub path: &'static str,
    /// The Telos source text.
    pub source: &'static str,
    /// Whether the module is the language's own (`std/module`), whose declarations keep
    /// their plain names, rather than a library module.
    pub language: bool,
}

impl StdModule {
    /// The origin diagnostics name: `std/list.telos`, versioned by [`VERSION`].
    #[must_use]
    pub fn origin(&self) -> String {
        format!("{}.telos", self.path)
    }
}

const fn library(path: &'static str, source: &'static str) -> StdModule {
    StdModule { path, source, language: false }
}

/// Every standard module, in path order.
pub const MODULES: &[StdModule] = &[
    library("std/cli", include_str!("../../../std/cli.telos")),
    library("std/codec", include_str!("../../../std/codec.telos")),
    library("std/display", include_str!("../../../std/display.telos")),
    library("std/equal", include_str!("../../../std/equal.telos")),
    library("std/int", include_str!("../../../std/int.telos")),
    library("std/iterate", include_str!("../../../std/iterate.telos")),
    library("std/json", include_str!("../../../std/json.telos")),
    library("std/list", include_str!("../../../std/list.telos")),
    StdModule { path: "std/module", source: MODULE, language: true },
    library("std/option", include_str!("../../../std/option.telos")),
    library("std/pair", include_str!("../../../std/pair.telos")),
    library("std/property", include_str!("../../../std/property.telos")),
    library("std/protocol", include_str!("../../../std/protocol.telos")),
    library("std/remote", include_str!("../../../std/remote.telos")),
    library("std/result", include_str!("../../../std/result.telos")),
    library("std/string", include_str!("../../../std/string.telos")),
    library("std/test", include_str!("../../../std/test.telos")),
];

/// Whether `path` is in the reserved `std/` namespace.
pub(crate) fn reserved(path: &str) -> bool {
    path.starts_with("std/")
}

/// The standard module at `path`, if there is one.
#[must_use]
pub fn module(path: &str) -> Option<&'static StdModule> {
    MODULES.iter().find(|m| m.path == path)
}

/// Why the reserved `path` does not resolve.
pub(crate) fn missing(path: &str) -> String {
    let known: Vec<&str> = MODULES.iter().map(|m| m.path).collect();
    format!(
        "{path} is not a standard module (std/ is reserved for the standard library {VERSION}: {})",
        known.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_parses_and_is_sorted() {
        let paths: Vec<&str> = MODULES.iter().map(|m| m.path).collect();
        let mut sorted = paths.clone();
        sorted.sort_unstable();
        assert_eq!(paths, sorted);
        for m in MODULES {
            let source = telos_core::Source::new(m.origin(), m.source).expect("small");
            let parsed = telos_syntax::parse_module_with(&source, Default::default());
            assert!(parsed.is_ok(), "{}: {:?}", m.path, parsed.err());
        }
    }
}
