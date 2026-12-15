//! Parse Telos sources and print their trees in the [`telos_syntax::dump`] format.
//!
//! Reads sources from standard input, separated by NUL bytes. For each one it
//! prints `ok <n>` followed by the `n` declaration lines of its dump, or
//! `error <line>:<col> <JSON message>` when the parser rejects it. The Tree-sitter
//! grammar's parity check (`tree-sitter-telos/scripts/check-fixtures.mjs`) reads
//! this output.
//!
//! ```sh
//! printf 'fn main() { 1 }\0' | cargo run -q -p telos-syntax --example dump
//! ```

use std::io::{self, Read, Write};

use telos_core::Source;
use telos_syntax::{dump, parse};

fn main() -> io::Result<()> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    let sources = input.strip_suffix('\0').unwrap_or(&input);
    if sources.is_empty() {
        return Ok(());
    }
    for (i, text) in sources.split('\0').enumerate() {
        let Ok(source) = Source::new(format!("source {i}"), text) else {
            writeln!(out, "error - \"source too large\"")?;
            continue;
        };
        match parse(&source) {
            Ok(program) => {
                let text = dump::dump(&program, &source);
                let lines: Vec<&str> =
                    if text.is_empty() { Vec::new() } else { text.lines().collect() };
                writeln!(out, "ok {}", lines.len())?;
                for line in lines {
                    writeln!(out, "{line}")?;
                }
            }
            Err(error) => {
                let at = error.js_location(&source).map_or("-".into(), |(l, c)| format!("{l}:{c}"));
                writeln!(out, "error {at} {}", dump::json_string(&error.message))?;
            }
        }
    }
    out.flush()
}
