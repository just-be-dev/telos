//! `telos compile`: load a script as `telos run` does (its module graph, the checker
//! gate, the runtime's load) and write its checked artifact (`docs/artifacts.md`),
//! which a host loads with the runtime alone (`telos_embed::Program::load`) and
//! `telos run` runs.

use std::io;
use std::path::Path;

use crate::cli::{CompileOptions, Io};
use crate::exit::Exit;
use crate::input;
use crate::modules::{self, Graph};
use crate::run::refused;

/// The extension of an artifact written next to its script.
pub(crate) const EXTENSION: &str = "telosc";

pub(crate) fn compile(options: &CompileOptions, io: &mut Io<'_>) -> io::Result<Exit> {
    let Some(out) = output(options) else {
        return crate::cli::usage(io.err, "compile reads standard input only with --out");
    };
    if out == options.file {
        return crate::cli::usage(io.err, "compile would overwrite FILE; name another --out");
    }
    let mut linked = match modules::load(&options.file, io.stdin) {
        Ok(Graph::Linked(linked)) => linked,
        Ok(graph @ Graph::Rejected(_)) => {
            let Graph::Rejected(rejected) = &graph else { unreachable!() };
            for d in &rejected.diagnostics {
                writeln!(io.err, "{}", rejected.sources.render(d))?;
            }
            writeln!(io.err, "{}: rejected", graph.name())?;
            return Ok(Exit::Rejected);
        }
        Err(reason) => {
            writeln!(io.err, "{}: error[read]: {reason}", input::display_name(&options.file))?;
            return Ok(Exit::Rejected);
        }
    };
    let source = linked.sources.iter().next().map(|(_, s)| s.clone()).expect("the entry is loaded");
    let parsed = telos_syntax::ast::Program { decls: std::mem::take(&mut linked.program.decls) };
    let compiled = match telos::Compiled::from_parsed(&source, parsed) {
        Ok(compiled) => compiled,
        Err(error) => return refused(&linked, &error, io.err),
    };
    for d in &compiled.report().diagnostics {
        writeln!(io.err, "{}", linked.render(d))?;
    }
    if out == input::STDIN {
        io.out.write_all(compiled.artifact())?;
        io.out.flush()?;
    } else if let Err(e) = std::fs::write(&out, compiled.artifact()) {
        writeln!(io.err, "{out}: error[write]: {e}")?;
        return Ok(Exit::Io);
    }
    Ok(Exit::Ok)
}

/// `--out`, or FILE with the extension [`EXTENSION`]; `None` for standard input
/// without `--out`.
fn output(options: &CompileOptions) -> Option<String> {
    if let Some(out) = &options.out {
        return Some(out.clone());
    }
    if options.file == input::STDIN {
        return None;
    }
    Some(Path::new(&options.file).with_extension(EXTENSION).to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(file: &str, out: Option<&str>) -> CompileOptions {
        CompileOptions { file: file.to_owned(), out: out.map(str::to_owned) }
    }

    #[test]
    fn the_artifact_goes_next_to_its_script() {
        assert_eq!(output(&options("app/main.telos", None)).as_deref(), Some("app/main.telosc"));
        assert_eq!(output(&options("main", None)).as_deref(), Some("main.telosc"));
        assert_eq!(output(&options("a.telos", Some("-"))).as_deref(), Some("-"));
        assert_eq!(output(&options("-", None)), None);
        assert_eq!(output(&options("-", Some("x.telosc"))).as_deref(), Some("x.telosc"));
    }
}
