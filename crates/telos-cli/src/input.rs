//! Reading a script from a file or from standard input.

use std::io::Read;

use telos_core::Source;

/// The `FILE` operand that means standard input.
pub(crate) const STDIN: &str = "-";

/// The name diagnostics use for a script read from standard input.
pub(crate) const STDIN_NAME: &str = "<stdin>";

/// Read `path` (or `stdin` for [`STDIN`]) into a [`Source`] named after it.
///
/// # Errors
///
/// The reason, for `name: error[read]: reason`.
pub(crate) fn read(path: &str, stdin: &mut dyn Read) -> Result<Source, String> {
    let (name, text) = if path == STDIN {
        let mut text = String::new();
        stdin.read_to_string(&mut text).map_err(|e| e.to_string())?;
        (STDIN_NAME, text)
    } else {
        (path, std::fs::read_to_string(path).map_err(|e| e.to_string())?)
    };
    Source::new(name, text).map_err(|e| e.to_string())
}

/// The name a [`read`] failure is reported under.
pub(crate) fn display_name(path: &str) -> &str {
    if path == STDIN { STDIN_NAME } else { path }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdin_is_named_for_diagnostics() {
        let source = read(STDIN, &mut "fn main() { 1 }".as_bytes()).expect("stdin source");
        assert_eq!(source.name(), STDIN_NAME);
        assert_eq!(source.text(), "fn main() { 1 }");
    }

    #[test]
    fn a_missing_file_is_a_read_error() {
        assert!(read("/nonexistent/telos/script.telos", &mut std::io::empty()).is_err());
        assert_eq!(display_name("x.telos"), "x.telos");
        assert_eq!(display_name(STDIN), STDIN_NAME);
    }
}
