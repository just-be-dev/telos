//! `telos-conformance`: run the corpus against the Rust implementation.
//!
//! Loading uses the real `telos-syntax` parser followed by `telos-check` as the semantic
//! gate ([`checked_parser`]): a syntax error or a static rejection is the load outcome
//! and is judged; an incomplete check stays pending. Checker reports come from
//! `telos-check` ([`TelosChecker`]). Signatures and runs go to the `telos` façade
//! ([`TelosRuntime`]), effects, handlers, machines and host requests included. The
//! extension corpus's pending durability programs run as host checks on
//! `telos-journal` ([`JournalHost`]). `--artifacts` loads every verified program
//! from its compiled artifact instead (`docs/artifacts.md`).
//! See `conformance/README.md`.

use std::process::ExitCode;

use telos_conformance::{
    CheckedLoad, Implementation, JournalHost, SyntaxParser, TelosChecker, TelosRuntime, cli,
};

fn main() -> ExitCode {
    // `--artifacts`: load every verified program from its compiled artifact.
    let (artifacts, args): (Vec<String>, Vec<String>) =
        std::env::args().skip(1).partition(|a| a == "--artifacts");
    let semantics =
        if artifacts.is_empty() { CheckedLoad::default() } else { CheckedLoad::artifacts() };
    let imp = Implementation {
        parser: SyntaxParser::new().with_semantics(semantics),
        checker: TelosChecker,
        runtime: TelosRuntime::default(),
    };
    cli::main_with_host(imp, JournalHost, args)
}
