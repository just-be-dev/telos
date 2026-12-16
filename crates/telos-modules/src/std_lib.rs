//! The built-in standard modules: the ones the language itself declares (spec §11.6
//! puts `Module<T>` and `LoadError` in `std/module`). The core answers them; every
//! other path, the library's `std/option` or `std/list` included, comes from the host.
//!
//! Their declarations keep their plain names in the linked program, so a host sees
//! the effect `Module` whichever module imported it.

/// `std/module`: dynamic loading as an ordinary generic effect (spec §11.6).
pub(crate) const MODULE: &str =
    "// Dynamic loading (spec \u{a7}11.6): an ordinary generic effect, answered by a
// handler or the host. Loading a module is a request, never an import.
pub error LoadError(path: String, reason: String)

pub effect Module<T> =
    | Load(path: String) -> Result<T, LoadError>
";

/// The text of the standard module `path`, if there is one.
pub(crate) fn source(path: &str) -> Option<&'static str> {
    match path {
        "std/module" => Some(MODULE),
        _ => None,
    }
}
