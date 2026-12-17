//! `telos inspect`: the host contract of a script (see `telos-contract`), as JSON on
//! standard output. The script is loaded as `telos run` loads it, through the checker
//! gate; only a verified program has a contract, and nothing runs.

use std::io;

use telos_check::{LoadPolicy, Status};
use telos_contract::{ContractError, Origins};

use crate::cli::{InspectOptions, Io};
use crate::exit::Exit;
use crate::input;
use crate::modules::{self, Graph};

pub(crate) fn inspect(options: &InspectOptions, io: &mut Io<'_>) -> io::Result<Exit> {
    let mut linked = match modules::load(&options.file, io.stdin) {
        Ok(Graph::Linked(linked)) => linked,
        Ok(Graph::Rejected(rejected)) => {
            for d in &rejected.diagnostics {
                writeln!(io.err, "{}", rejected.sources.render(d))?;
            }
            return Ok(Exit::Rejected);
        }
        Err(reason) => {
            writeln!(io.err, "{}: error[read]: {reason}", input::display_name(&options.file))?;
            return Ok(Exit::Rejected);
        }
    };
    let name = linked.sources.iter().next().map_or("<program>", |(_, s)| s.name()).to_owned();
    let decls = std::mem::take(&mut linked.program.decls);
    let program = telos_syntax::ast::Program { decls };
    let report = match telos_check::admit(program, LoadPolicy::AllowIncomplete) {
        Ok(loaded) => loaded.into_parts().1,
        Err(error) => {
            for d in &error.diagnostics {
                writeln!(io.err, "{}", linked.render(d))?;
            }
            writeln!(io.err, "{name}: {}", error.status)?;
            return Ok(Exit::Rejected);
        }
    };
    for d in &report.diagnostics {
        writeln!(io.err, "{}", linked.render(d))?;
    }
    if report.status == Status::Incomplete {
        writeln!(io.err, "{name}: {}", report.status)?;
        return Ok(Exit::Incomplete);
    }
    let entries = (!options.entries.is_empty()).then_some(options.entries.as_slice());
    match telos_contract::contract(&report, &Origins::linked(&linked), entries) {
        Ok(json) => {
            write!(io.out, "{}", json.pretty())?;
            Ok(Exit::Ok)
        }
        Err(e @ ContractError::UnknownEntry(_)) => {
            writeln!(io.err, "{name}: error[host-call]: {e}")?;
            Ok(Exit::Usage)
        }
        Err(e @ ContractError::NotVerified(_)) => {
            writeln!(io.err, "{name}: {e}")?;
            Ok(Exit::Rejected)
        }
    }
}
