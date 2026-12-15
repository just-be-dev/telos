//! `telos-conformance`: run the corpus against the Rust implementation.
//!
//! Loading uses the real `telos-syntax` parser ([`SyntaxParser`]): a syntax error is the
//! load outcome and is judged, while a source that parses stays pending until a semantic
//! gate builds its declarations. No checker or runtime exists yet, so those items are
//! pending too: the lenient run passes unless a syntax verdict differs, and `--strict`
//! fails. Replace the remaining parts as they land (see `conformance/README.md`).

use std::process::ExitCode;

use telos_conformance::{Implementation, NoChecker, NoRuntime, SyntaxParser, cli};

fn main() -> ExitCode {
    let imp =
        Implementation { parser: SyntaxParser::new(), checker: NoChecker, runtime: NoRuntime };
    cli::main(imp, std::env::args().skip(1))
}
