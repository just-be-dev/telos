//! The command line: parse `argv` into a [`Command`] and dispatch it.

use std::io::{self, Read, Write};

use crate::exit::Exit;
use crate::input::STDIN;
use crate::{check, inspect, run};

pub(crate) const USAGE: &str = "\
usage: telos check [--types] [--allow-incomplete] FILE...
       telos run [--entry NAME] [--grant EFFECT]... FILE [ARG...]
       telos inspect [--entry NAME]... FILE
       telos help | --version

FILE is a Telos script, or - for standard input.

check  Statically check each FILE without running it. Prints every diagnostic as
       FILE:LINE:COL: SEVERITY[CODE]: MESSAGE, then FILE: verified | incomplete |
       rejected. --types also prints each declaration's type.
run    Load FILE through the checker (only a verified program runs) and call its
       entry (default main) with the ARGs. Prints the result to stdout and
       diagnostics to stderr. Each ARG is one Telos literal: 42, -7,
       123456789012345678901234567890, true, \"text\", (), (1, \"a\"), -5..3,
       Some(1), None, Ok(1), Err(NotFound(\"x\")).
       --grant EFFECT lets operations of EFFECT reach the host: each request is
       printed to stdout as `? Effect.Op(ARG, ...)` and answered by one line of
       standard input, a Telos literal like an ARG (a refused answer is reported
       and asked again). End of input cancels the run. An effect of an imported
       module is named with its module path: --grant io.Ask, --grant
       counters/local.Tick (or local.Tick when no other module's path ends in
       local); a plain name only names an effect of FILE itself.
inspect
       Load FILE through the checker, as run does, and print its host contract as
       JSON (format telos.host-contract version 1, docs/host-contract.md): the
       entries (every function of FILE, or each --entry NAME) with their
       parameter and result types and required effects, and the effects, types
       and errors they reach, by module. Nothing runs.

exit status:
   0  verified (check) or a value returned (run)
   1  a FILE was rejected or could not be read
   2  some part could not be checked (check without --allow-incomplete, run)
   3  run: the entry returned Err(...)
   4  run: a defect ended the run
   5  run: standard input ended while a request was pending; the run was cancelled
  64  bad usage, no such entry, arguments that do not fit, or an operation of
      an effect that was not granted
  69  not supported by this implementation yet
  70  internal error: the runtime refused a checked program
  74  output could not be written";

/// Where a command reads and writes; the binary passes the process's streams,
/// tests pass buffers.
pub(crate) struct Io<'a> {
    pub(crate) stdin: &'a mut dyn Read,
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

/// A parsed command line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Help,
    Version,
    Check(CheckOptions),
    Run(RunOptions),
    Inspect(InspectOptions),
}

/// `telos inspect`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct InspectOptions {
    /// The entries asked for with `--entry`, in order; empty for every function.
    pub(crate) entries: Vec<String>,
    pub(crate) file: String,
}

/// `telos check`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CheckOptions {
    pub(crate) types: bool,
    pub(crate) allow_incomplete: bool,
    pub(crate) files: Vec<String>,
}

/// `telos run`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RunOptions {
    pub(crate) entry: String,
    /// The effects granted with `--grant`, in order.
    pub(crate) grants: Vec<String>,
    pub(crate) file: String,
    /// The entry arguments, as written; [`crate::args`] parses them.
    pub(crate) args: Vec<String>,
}

/// Run the command line `argv` (without the program name).
pub(crate) fn main(argv: &[String], io: &mut Io<'_>) -> Exit {
    let result = match parse(argv) {
        Ok(Command::Help) => writeln!(io.out, "{USAGE}").map(|()| Exit::Ok),
        Ok(Command::Version) => writeln!(
            io.out,
            "telos {} (std {})",
            env!("CARGO_PKG_VERSION"),
            telos_modules::STD_VERSION
        )
        .map(|()| Exit::Ok),
        Ok(Command::Check(options)) => check::check(&options, io),
        Ok(Command::Run(options)) => run::run(&options, io),
        Ok(Command::Inspect(options)) => inspect::inspect(&options, io),
        Err(message) => usage(io.err, &message),
    };
    result.unwrap_or_else(|e| {
        // The error stream may be the one that failed; nothing more to do then.
        let _ = writeln!(io.err, "telos: {e}");
        Exit::Io
    })
}

/// Report a usage error.
pub(crate) fn usage(err: &mut dyn Write, message: &str) -> io::Result<Exit> {
    writeln!(err, "telos: {message}")?;
    writeln!(err, "{}", USAGE.lines().take(4).collect::<Vec<_>>().join("\n"))?;
    writeln!(err, "Run `telos help` for more.")?;
    Ok(Exit::Usage)
}

/// Parse `argv`.
///
/// # Errors
///
/// The usage error's message.
pub(crate) fn parse(argv: &[String]) -> Result<Command, String> {
    let Some((command, rest)) = argv.split_first() else {
        return Err("no command".into());
    };
    match command.as_str() {
        "help" | "--help" | "-h" => Ok(Command::Help),
        "--version" | "-V" => Ok(Command::Version),
        "check" => parse_check(rest).map(Command::Check),
        "run" => parse_run(rest).map(Command::Run),
        "inspect" => parse_inspect(rest).map(Command::Inspect),
        other => Err(format!("unknown command `{other}`")),
    }
}

/// Flags may come anywhere, as in `telos-check`; `--` ends them.
fn parse_check(rest: &[String]) -> Result<CheckOptions, String> {
    let mut options = CheckOptions { types: false, allow_incomplete: false, files: Vec::new() };
    let mut flags = true;
    for arg in rest {
        match arg.as_str() {
            "--" if flags => flags = false,
            "--types" if flags => options.types = true,
            "--allow-incomplete" if flags => options.allow_incomplete = true,
            flag if flags && flag.starts_with('-') && flag != STDIN => {
                return Err(format!("unknown flag `{flag}` for check"));
            }
            file => options.files.push(file.to_owned()),
        }
    }
    if options.files.is_empty() {
        return Err("check needs at least one FILE".into());
    }
    if options.files.iter().filter(|f| *f == STDIN).count() > 1 {
        return Err("standard input (-) can be read only once".into());
    }
    Ok(options)
}

/// Flags come before FILE; everything after FILE is an entry argument, so `-7` needs
/// no `--`.
fn parse_run(rest: &[String]) -> Result<RunOptions, String> {
    let mut entry = None;
    let mut grants = Vec::new();
    let mut iter = rest.iter();
    let mut flags = true;
    let file = loop {
        let Some(arg) = iter.next() else {
            return Err("run needs a FILE".into());
        };
        match arg.as_str() {
            "--" if flags => flags = false,
            "--entry" if flags => match iter.next() {
                Some(name) => entry = Some(name.clone()),
                None => return Err("--entry needs a NAME".into()),
            },
            flag if flags && flag.starts_with("--entry=") => {
                entry = Some(flag["--entry=".len()..].to_owned());
            }
            "--grant" if flags => match iter.next() {
                Some(effect) if !effect.is_empty() => grants.push(effect.clone()),
                _ => return Err("--grant needs an EFFECT".into()),
            },
            flag if flags && flag.starts_with("--grant=") => match &flag["--grant=".len()..] {
                "" => return Err("--grant needs an EFFECT".into()),
                effect => grants.push(effect.to_owned()),
            },
            flag if flags && flag.starts_with('-') && flag != STDIN => {
                return Err(format!("unknown flag `{flag}` for run"));
            }
            file => break file.to_owned(),
        }
    };
    let entry = entry.unwrap_or_else(|| "main".into());
    if entry.is_empty() {
        return Err("--entry needs a NAME".into());
    }
    if file == STDIN && !grants.is_empty() {
        return Err("standard input (-) cannot be both the script and the host's answers".into());
    }
    Ok(RunOptions { entry, grants, file, args: iter.cloned().collect() })
}

fn parse_inspect(rest: &[String]) -> Result<InspectOptions, String> {
    let mut entries = Vec::new();
    let mut file = None;
    let mut iter = rest.iter();
    let mut flags = true;
    while let Some(arg) = iter.next() {
        let entry = match arg.as_str() {
            "--" if flags => {
                flags = false;
                continue;
            }
            "--entry" if flags => iter.next().cloned().unwrap_or_default(),
            flag if flags && flag.starts_with("--entry=") => flag["--entry=".len()..].to_owned(),
            flag if flags && flag.starts_with('-') && flag != STDIN => {
                return Err(format!("unknown flag `{flag}` for inspect"));
            }
            other => {
                if file.replace(other.to_owned()).is_some() {
                    return Err("inspect takes one FILE".into());
                }
                continue;
            }
        };
        if entry.is_empty() {
            return Err("--entry needs a NAME".into());
        }
        entries.push(entry);
    }
    let file = file.ok_or("inspect needs a FILE")?;
    Ok(InspectOptions { entries, file })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|&a| a.to_owned()).collect()
    }

    #[test]
    fn check_takes_flags_anywhere() {
        assert_eq!(
            parse(&argv(&["check", "a.telos", "--types", "-", "--", "--odd"])),
            Ok(Command::Check(CheckOptions {
                types: true,
                allow_incomplete: false,
                files: argv(&["a.telos", "-", "--odd"]),
            }))
        );
    }

    #[test]
    fn run_arguments_follow_the_file() {
        assert_eq!(
            parse(&argv(&["run", "--entry", "add", "-", "-7", "--entry"])),
            Ok(Command::Run(RunOptions {
                entry: "add".into(),
                grants: vec![],
                file: "-".into(),
                args: argv(&["-7", "--entry"]),
            }))
        );
        assert_eq!(
            parse(&argv(&["run", "--entry=f", "--grant", "A", "--grant=B", "x.telos", "--grant"])),
            Ok(Command::Run(RunOptions {
                entry: "f".into(),
                grants: argv(&["A", "B"]),
                file: "x.telos".into(),
                args: argv(&["--grant"]),
            }))
        );
    }

    #[test]
    fn usage_errors() {
        for (args, expected) in [
            (&[][..], "no command"),
            (&["build"][..], "unknown command `build`"),
            (&["check"][..], "check needs at least one FILE"),
            (&["check", "--fast", "a"][..], "unknown flag `--fast` for check"),
            (&["check", "-", "-"][..], "standard input (-) can be read only once"),
            (&["run"][..], "run needs a FILE"),
            (&["run", "--entry"][..], "--entry needs a NAME"),
            (&["run", "--entry=", "a"][..], "--entry needs a NAME"),
            (&["run", "--grant"][..], "--grant needs an EFFECT"),
            (&["run", "--grant=", "a"][..], "--grant needs an EFFECT"),
            (
                &["run", "--grant", "A", "-"][..],
                "standard input (-) cannot be both the script and the host's answers",
            ),
            (&["run", "-x", "a"][..], "unknown flag `-x` for run"),
        ] {
            assert_eq!(parse(&argv(args)), Err(expected.to_owned()), "{args:?}");
        }
    }
}
