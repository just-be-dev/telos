//! `telos check`: the static checker over files, as the TypeScript `telos-check`
//! (`src/check/cli.ts`) prints and exits.

use std::io;

use telos_check::Status;

use crate::cli::{CheckOptions, Io};
use crate::exit::Exit;
use crate::input;

/// What one file came to. A syntax or read error counts as rejected.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Verified,
    Incomplete,
    Rejected,
}

pub(crate) fn check(options: &CheckOptions, io: &mut Io<'_>) -> io::Result<Exit> {
    let mut outcomes = Vec::with_capacity(options.files.len());
    for file in &options.files {
        outcomes.push(check_file(file, options.types, io)?);
    }
    Ok(if outcomes.contains(&Outcome::Rejected) {
        Exit::Rejected
    } else if outcomes.contains(&Outcome::Incomplete) && !options.allow_incomplete {
        Exit::Incomplete
    } else {
        Exit::Ok
    })
}

fn check_file(file: &str, types: bool, io: &mut Io<'_>) -> io::Result<Outcome> {
    let source = match input::read(file, io.stdin) {
        Ok(source) => source,
        Err(reason) => {
            writeln!(io.out, "{}: error[read]: {reason}", input::display_name(file))?;
            return Ok(Outcome::Rejected);
        }
    };
    let name = source.name();
    let mut program = match telos_syntax::parse(&source) {
        Ok(program) => program,
        Err(d) => {
            writeln!(io.out, "{}", d.render(&source))?;
            writeln!(io.out, "{name}: {}", Status::Rejected)?;
            return Ok(Outcome::Rejected);
        }
    };
    telos_syntax::library::link(&mut program);
    let report = telos_check::check(&program);
    for d in &report.diagnostics {
        writeln!(io.out, "{}", d.render(&source))?;
    }
    if types {
        for (decl, ty) in &report.types {
            writeln!(io.out, "  {decl}: {ty}")?;
        }
    }
    writeln!(io.out, "{name}: {}", report.status)?;
    Ok(match report.status {
        Status::Verified => Outcome::Verified,
        Status::Incomplete => Outcome::Incomplete,
        Status::Rejected => Outcome::Rejected,
    })
}
