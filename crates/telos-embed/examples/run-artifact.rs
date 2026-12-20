//! A runtime-only host: load an artifact written by `telos compile` and call one of
//! its entries with Int arguments. This binary links `telos-embed`, `telos-runtime`,
//! `telos-ir` and `telos-core` only: no parser, no checker.
//!
//! ```text
//! telos compile examples/ranges.telos -o target/ranges.telosc
//! cargo run -p telos-embed --example run-artifact -- target/ranges.telosc sum
//! ```
//! (`mise run example:artifact` does both.)

use std::process::ExitCode;

use telos_embed::{HostValue, Program};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, entry, rest @ ..] = args.as_slice() else {
        eprintln!("usage: run-artifact ARTIFACT ENTRY [INT...]");
        return ExitCode::from(64);
    };
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("{file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let program = match Program::load(&bytes) {
        Ok(program) => program,
        Err(e) => {
            eprintln!("{file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut values = Vec::new();
    for arg in rest {
        match arg.parse::<i64>() {
            Ok(n) => values.push(HostValue::int(n)),
            Err(_) => {
                eprintln!("{arg}: not an Int");
                return ExitCode::from(64);
            }
        }
    }
    let signature = match program.signature(entry) {
        Ok(signature) => signature,
        Err(e) => {
            eprintln!("{e}; entries: {}", program.entries().join(", "));
            return ExitCode::from(64);
        }
    };
    println!("{entry}({}) requires {:?}", signature.params.join(", "), signature.requirements);
    match program.call(entry, &values) {
        Ok(value) => {
            println!("{value:?}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
