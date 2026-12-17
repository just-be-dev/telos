//! `telos inspect`: the host contract of a script (see `telos-contract`), as JSON on
//! standard output. The script is loaded as `telos run` loads it, through the checker
//! gate; only a verified program has a contract, and nothing runs. `telos bind`
//! loads its program the same way ([`load`]).

use std::io;

use telos_check::{CheckReport, LoadPolicy, Status};
use telos_contract::{ContractError, Json, Origins};

use crate::cli::{InspectOptions, Io};
use crate::exit::Exit;
use crate::input;
use crate::modules::{self, Graph};

/// A verified program, ready for host contracts.
pub(crate) struct Verified {
    /// The entry's source name, for messages.
    pub(crate) name: String,
    report: CheckReport,
    origins: Origins,
    /// Every source of the module graph, entry first: (name, text).
    pub(crate) sources: Vec<(String, String)>,
}

impl Verified {
    /// The contract of `entries` (every function of the entry module when `None`).
    pub(crate) fn contract(&self, entries: Option<&[String]>) -> Result<Json, ContractError> {
        telos_contract::contract(&self.report, &self.origins, entries)
    }
}

/// Load `file` through the checker gate. Diagnostics go to `io.err`; a program that
/// is not verified (warnings allowed) gives the exit status to end with.
pub(crate) fn load(file: &str, io: &mut Io<'_>) -> io::Result<Result<Verified, Exit>> {
    let mut linked = match modules::load(file, io.stdin) {
        Ok(Graph::Linked(linked)) => linked,
        Ok(Graph::Rejected(rejected)) => {
            for d in &rejected.diagnostics {
                writeln!(io.err, "{}", rejected.sources.render(d))?;
            }
            return Ok(Err(Exit::Rejected));
        }
        Err(reason) => {
            writeln!(io.err, "{}: error[read]: {reason}", input::display_name(file))?;
            return Ok(Err(Exit::Rejected));
        }
    };
    let name = linked.sources.iter().next().map_or("<program>", |(_, s)| s.name()).to_owned();
    let sources =
        linked.sources.iter().map(|(_, s)| (s.name().to_owned(), s.text().to_owned())).collect();
    let decls = std::mem::take(&mut linked.program.decls);
    let program = telos_syntax::ast::Program { decls };
    let report = match telos_check::admit(program, LoadPolicy::AllowIncomplete) {
        Ok(loaded) => loaded.into_parts().1,
        Err(error) => {
            for d in &error.diagnostics {
                writeln!(io.err, "{}", linked.render(d))?;
            }
            writeln!(io.err, "{name}: {}", error.status)?;
            return Ok(Err(Exit::Rejected));
        }
    };
    for d in &report.diagnostics {
        writeln!(io.err, "{}", linked.render(d))?;
    }
    if report.status == Status::Incomplete {
        writeln!(io.err, "{name}: {}", report.status)?;
        return Ok(Err(Exit::Incomplete));
    }
    Ok(Ok(Verified { name, report, origins: Origins::linked(&linked), sources }))
}

/// Report a contract error as `telos inspect` does, and give its exit status.
pub(crate) fn contract_error(name: &str, e: &ContractError, io: &mut Io<'_>) -> io::Result<Exit> {
    match e {
        ContractError::UnknownEntry(_) => {
            writeln!(io.err, "{name}: error[host-call]: {e}")?;
            Ok(Exit::Usage)
        }
        ContractError::NotVerified(_) => {
            writeln!(io.err, "{name}: {e}")?;
            Ok(Exit::Rejected)
        }
    }
}

pub(crate) fn inspect(options: &InspectOptions, io: &mut Io<'_>) -> io::Result<Exit> {
    let verified = match load(&options.file, io)? {
        Ok(v) => v,
        Err(exit) => return Ok(exit),
    };
    let entries = (!options.entries.is_empty()).then_some(options.entries.as_slice());
    match verified.contract(entries) {
        Ok(json) => {
            write!(io.out, "{}", json.pretty())?;
            Ok(Exit::Ok)
        }
        Err(e) => contract_error(&verified.name, &e, io),
    }
}
