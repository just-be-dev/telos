//! `telos-conformance`: run the corpus against the Rust implementation.
//!
//! Loading uses the real `telos-syntax` parser followed by `telos-check` as the semantic
//! gate ([`checked_parser`]): a syntax error or a static rejection is the load outcome
//! and is judged; an incomplete check stays pending. Checker reports come from
//! `telos-check` ([`TelosChecker`]). Signatures and runs go to the `telos` façade
//! ([`TelosRuntime`]), effects, handlers, machines and host requests included. The
//! extension corpus's pending durability programs run as host checks on
//! `telos-journal` ([`JournalHost`]).
//! See `conformance/README.md`.

use std::process::ExitCode;

use telos_conformance::{
    Implementation, JournalHost, TelosChecker, TelosRuntime, checked_parser, cli,
};

fn main() -> ExitCode {
    let imp = Implementation {
        parser: checked_parser(),
        checker: TelosChecker,
        runtime: TelosRuntime::default(),
    };
    cli::main_with_host(imp, JournalHost, std::env::args().skip(1))
}
