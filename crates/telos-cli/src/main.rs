//! `telos`, the native command for Telos scripts:
//!
//! ```text
//! telos check [--types] [--allow-incomplete] FILE...
//! telos run [--entry NAME] FILE [ARG...]
//! telos fmt [--check | --write] FILE...
//! telos inspect [--entry NAME]... FILE
//! telos bind --target TARGET --out DIR [--entry NAME]... FILE
//! ```
//!
//! `check` is the Rust port of the TypeScript `telos-check` (`src/check/cli.ts`): same
//! output and exit statuses. `run` loads through the `telos` façade, so only a program
//! the checker verified runs, and calls a pure entry with exact host values. See the
//! crate README for the interface and `telos help` for the exit statuses.

mod args;
mod bind;
mod check;
mod cli;
mod compile;
mod exit;
mod format;
mod grants;
mod input;
mod inspect;
mod modules;
mod run;

use std::ffi::OsString;
use std::io;
use std::process::ExitCode;

use crate::cli::Io;
use crate::exit::Exit;

fn main() -> ExitCode {
    let argv: Result<Vec<String>, OsString> =
        std::env::args_os().skip(1).map(OsString::into_string).collect();
    let (stdin, stdout, stderr) = (io::stdin(), io::stdout(), io::stderr());
    let (mut stdin, mut out, mut err) = (stdin.lock(), stdout.lock(), stderr.lock());
    let mut io = Io { stdin: &mut stdin, out: &mut out, err: &mut err };
    let exit = match argv {
        Ok(argv) => cli::main(&argv, &mut io),
        Err(arg) => {
            cli::usage(io.err, &format!("argument {arg:?} is not valid UTF-8")).unwrap_or(Exit::Io)
        }
    };
    let exit = match io.out.flush() {
        Ok(()) => exit,
        Err(_) => Exit::Io,
    };
    ExitCode::from(exit.code())
}
