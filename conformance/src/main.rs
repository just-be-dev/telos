//! `telos-conformance`: run the corpus against the Rust implementation.
//!
//! Loading uses the real `telos-syntax` parser followed by `telos-check` as the semantic
//! gate ([`checked_parser`]): a syntax error or a static rejection is the load outcome
//! and is judged; an incomplete check stays pending. Checker reports come from
//! `telos-check` ([`TelosChecker`]). Signatures and runs go to the `telos` façade
//! ([`TelosRuntime`]); what it cannot run yet (effects, handlers, machines) is pending.
//! See `conformance/README.md`.

use std::process::ExitCode;

use telos_conformance::{Implementation, TelosChecker, TelosRuntime, checked_parser, cli};

fn main() -> ExitCode {
    let imp = Implementation {
        parser: checked_parser(),
        checker: TelosChecker,
        runtime: TelosRuntime::default(),
    };
    cli::main(imp, std::env::args().skip(1))
}
