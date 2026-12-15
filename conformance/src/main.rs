//! `telos-conformance`: run the corpus against the Rust implementation.
//!
//! Loading uses the real `telos-syntax` parser followed by `telos-check` as the semantic
//! gate ([`checked_parser`]): a syntax error or a static rejection is the load outcome
//! and is judged; an incomplete check stays pending. Checker reports come from
//! `telos-check` ([`TelosChecker`]). No runtime exists yet, so signatures and runs are
//! pending: nothing is executed. See `conformance/README.md`.

use std::process::ExitCode;

use telos_conformance::{Implementation, NoRuntime, TelosChecker, checked_parser, cli};

fn main() -> ExitCode {
    let imp =
        Implementation { parser: checked_parser(), checker: TelosChecker, runtime: NoRuntime };
    cli::main(imp, std::env::args().skip(1))
}
