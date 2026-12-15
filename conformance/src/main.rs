//! `telos-conformance`: run the corpus against the Rust implementation.
//!
//! No Rust parser, checker or runtime exists yet, so every item is pending: the lenient
//! run passes and `--strict` fails. Replace `Implementation::pending()` with the real
//! parts as they land (see `conformance/README.md`).

use std::process::ExitCode;

use telos_conformance::{Implementation, cli};

fn main() -> ExitCode {
    cli::main(Implementation::pending(), std::env::args().skip(1))
}
