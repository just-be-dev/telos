//! The command line: parse `argv` into a [`Command`] and dispatch it.

use std::io::{self, Read, Write};

use crate::exit::Exit;
use crate::input::STDIN;
use crate::{bind, check, compile, format, inspect, run};

pub(crate) const USAGE: &str = "\
usage: telos check [--types] [--allow-incomplete] FILE...
       telos run [--entry NAME] [--grant EFFECT]... FILE [ARG...]
       telos compile [--out PATH] FILE
       telos inspect [--entry NAME]... FILE
       telos fmt [--check | --write] FILE...
       telos bind --target TARGET --out DIR [--entry NAME]... [--option KEY=VALUE]...
                  [--force | --check] FILE
       telos bind --list-targets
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
       FILE may also be an artifact written by compile: it runs without the
       parser or the checker, the same way.
compile
       Load FILE through the checker, as run does, and write its checked
       artifact (docs/artifacts.md) to PATH (default: FILE with the extension
       .telosc; - for stdout). The artifact is versioned and runs, without the
       compiler, in a runtime of the same artifact format version (telos run,
       telos_embed::Program::load, the Wasm module's loadArtifact).
inspect
       Load FILE through the checker, as run does, and print its host contract as
       JSON (format telos.host-contract version 1, docs/host-contract.md): the
       entries (every function of FILE, or each --entry NAME) with their
       parameter and result types and required effects, and the effects, types
       and errors they reach, by module. Nothing runs.
fmt    Format syntax using the bundled formatter written in Telos. Print one
       FILE to stdout by default (including -); --check reports unformatted files
       and exits 1, --write formats files in place. Imports need not resolve.
       Formatting never evaluates the input program.
bind   Load FILE as inspect does and write host bindings for its entries (every
       function of FILE a host can call, or each --entry NAME) into DIR, with
       the generator of TARGET (docs/telos-bind.md). DIR keeps a manifest,
       telos-bind.json, of the files bind wrote: bind updates and removes only
       those, and refuses to replace other files or edited ones unless --force.
       --check writes nothing and exits 1 when DIR is not what bind would write.
       --option passes a setting to the target; --list-targets lists targets.

exit status:
   0  verified (check) or a value returned (run)
   1  a FILE was rejected or could not be read (or is a damaged artifact, or one
      of another format version); bind --check: stale bindings; fmt --check: needs formatting
   2  some part could not be checked (check without --allow-incomplete, run)
   3  run: the entry returned Err(...)
   4  run: a defect ended the run
   5  run: standard input ended while a request was pending; the run was cancelled
  64  bad usage, no such entry, arguments that do not fit, or an operation of
      an effect that was not granted; bind: an unknown target or option
  69  not supported by this implementation yet; bind: a target not in this
      build, or an entry or type the target cannot bind
  70  internal error: the runtime refused a checked program
  73  bind: files in the way in DIR (nothing was written)
  74  output could not be written (compile: the artifact)";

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
    Compile(CompileOptions),
    Inspect(InspectOptions),
    Bind(BindOptions),
    Format(FormatOptions),
    BindTargets,
}

/// `telos fmt`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FormatOptions {
    pub(crate) mode: FormatMode,
    pub(crate) files: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FormatMode {
    Print,
    Check,
    Write,
}

/// `telos bind`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BindOptions {
    pub(crate) target: String,
    pub(crate) out: String,
    /// The entries asked for with `--entry`, in order; empty for every function a
    /// host can call.
    pub(crate) entries: Vec<String>,
    /// The `--option KEY=VALUE` settings, in order.
    pub(crate) options: Vec<(String, String)>,
    pub(crate) force: bool,
    pub(crate) check: bool,
    pub(crate) file: String,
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

/// `telos compile`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CompileOptions {
    /// `--out PATH`; `None` for the default next to FILE.
    pub(crate) out: Option<String>,
    pub(crate) file: String,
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
        Ok(Command::Compile(options)) => compile::compile(&options, io),
        Ok(Command::Inspect(options)) => inspect::inspect(&options, io),
        Ok(Command::Format(options)) => format::format(&options, io),
        Ok(Command::Bind(options)) => bind::bind(&bind::registry(), &options, io),
        Ok(Command::BindTargets) => bind::list_targets(&bind::registry(), io),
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
        "compile" => parse_compile(rest).map(Command::Compile),
        "inspect" => parse_inspect(rest).map(Command::Inspect),
        "bind" => parse_bind(rest),
        "fmt" => parse_format(rest).map(Command::Format),
        other => Err(format!("unknown command `{other}`")),
    }
}

fn parse_format(rest: &[String]) -> Result<FormatOptions, String> {
    let mut mode = FormatMode::Print;
    let mut files = Vec::new();
    let mut flags = true;
    for arg in rest {
        match arg.as_str() {
            "--" if flags => flags = false,
            "--check" | "--write" if flags => {
                let next = if arg == "--check" { FormatMode::Check } else { FormatMode::Write };
                if mode != FormatMode::Print && mode != next {
                    return Err("--check and --write do not go together".into());
                }
                mode = next;
            }
            flag if flags && flag.starts_with('-') && flag != STDIN => {
                return Err(format!("unknown flag `{flag}` for fmt"));
            }
            file => files.push(file.to_owned()),
        }
    }
    if files.is_empty() {
        return Err("fmt needs at least one FILE".into());
    }
    if mode == FormatMode::Print && files.len() != 1 {
        return Err("fmt prints one FILE; use --check or --write for multiple files".into());
    }
    if mode == FormatMode::Write && files.iter().any(|f| f == STDIN) {
        return Err("fmt --write cannot write standard input".into());
    }
    if files.iter().filter(|f| *f == STDIN).count() > 1 {
        return Err("standard input (-) can be read only once".into());
    }
    Ok(FormatOptions { mode, files })
}

/// Flags may come anywhere; `--` ends them. One FILE.
fn parse_compile(rest: &[String]) -> Result<CompileOptions, String> {
    let mut out = None;
    let mut file = None;
    let mut flags = true;
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--" if flags => flags = false,
            "--out" | "-o" if flags => match iter.next() {
                Some(path) if !path.is_empty() => out = Some(path.clone()),
                _ => return Err("--out needs a PATH".into()),
            },
            flag if flags && flag.starts_with("--out=") => match &flag["--out=".len()..] {
                "" => return Err("--out needs a PATH".into()),
                path => out = Some(path.to_owned()),
            },
            flag if flags && flag.starts_with('-') && flag != STDIN => {
                return Err(format!("unknown flag `{flag}` for compile"));
            }
            path if file.is_none() => file = Some(path.to_owned()),
            _ => return Err("compile takes one FILE".into()),
        }
    }
    let file = file.ok_or("compile needs a FILE")?;
    Ok(CompileOptions { out, file })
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

/// Flags may come anywhere; `--` ends them.
fn parse_bind(rest: &[String]) -> Result<Command, String> {
    let (mut target, mut out, mut file) = (None, None, None);
    let (mut entries, mut options) = (Vec::new(), Vec::new());
    let (mut force, mut check, mut list) = (false, false, false);
    let mut iter = rest.iter();
    let mut flags = true;
    while let Some(arg) = iter.next() {
        if !flags || arg == STDIN || !arg.starts_with('-') {
            if file.replace(arg.clone()).is_some() {
                return Err("bind takes one FILE".into());
            }
            continue;
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_owned())),
            _ => (arg.as_str(), None),
        };
        let mut value = |what: &str| {
            inline
                .clone()
                .or_else(|| iter.next().cloned())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{flag} needs {what}"))
        };
        match flag {
            "--" => flags = false,
            "--target" => target = Some(value("a TARGET")?),
            "--out" => out = Some(value("a DIR")?),
            "--entry" => entries.push(value("a NAME")?),
            "--option" => {
                let setting = value("KEY=VALUE")?;
                match setting.split_once('=') {
                    Some((k, v)) if !k.is_empty() => options.push((k.to_owned(), v.to_owned())),
                    _ => return Err(format!("--option needs KEY=VALUE, got `{setting}`")),
                }
            }
            "--force" if inline.is_none() => force = true,
            "--check" if inline.is_none() => check = true,
            "--list-targets" if inline.is_none() => list = true,
            _ => return Err(format!("unknown flag `{arg}` for bind")),
        }
    }
    if list {
        return Ok(Command::BindTargets);
    }
    if force && check {
        return Err("--force and --check do not go together".into());
    }
    let target = target.ok_or("bind needs --target TARGET (telos bind --list-targets)")?;
    let out = out.ok_or("bind needs --out DIR")?;
    let file = file.ok_or("bind needs a FILE")?;
    Ok(Command::Bind(BindOptions { target, out, entries, options, force, check, file }))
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
    fn bind_takes_flags_anywhere() {
        assert_eq!(
            parse(&argv(&[
                "bind",
                "--entry",
                "a",
                "main.telos",
                "--target=outline",
                "--out",
                "gen",
                "--option",
                "crate=telos",
                "--option=x=1=2",
                "--entry=b",
                "--check",
            ])),
            Ok(Command::Bind(BindOptions {
                target: "outline".into(),
                out: "gen".into(),
                entries: argv(&["a", "b"]),
                options: vec![("crate".into(), "telos".into()), ("x".into(), "1=2".into())],
                force: false,
                check: true,
                file: "main.telos".into(),
            }))
        );
        assert_eq!(parse(&argv(&["bind", "--list-targets"])), Ok(Command::BindTargets));
        assert_eq!(
            parse(&argv(&["compile", "a.telos", "-o", "b"])),
            Ok(Command::Compile(CompileOptions { out: Some("b".into()), file: "a.telos".into() }))
        );
        assert_eq!(
            parse(&argv(&["compile", "--out=b", "--", "-"])),
            Ok(Command::Compile(CompileOptions { out: Some("b".into()), file: "-".into() }))
        );
        let stdin = parse(&argv(&["bind", "--target", "t", "--out", "o", "--", "-"]));
        assert!(matches!(stdin, Ok(Command::Bind(BindOptions { ref file, .. })) if file == "-"));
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
            (&["compile"][..], "compile needs a FILE"),
            (&["compile", "a", "b"][..], "compile takes one FILE"),
            (&["compile", "--out"][..], "--out needs a PATH"),
            (&["compile", "--out=", "a"][..], "--out needs a PATH"),
            (&["compile", "--fast", "a"][..], "unknown flag `--fast` for compile"),
            (&["run", "--entry"][..], "--entry needs a NAME"),
            (&["run", "--entry=", "a"][..], "--entry needs a NAME"),
            (&["run", "--grant"][..], "--grant needs an EFFECT"),
            (&["run", "--grant=", "a"][..], "--grant needs an EFFECT"),
            (
                &["run", "--grant", "A", "-"][..],
                "standard input (-) cannot be both the script and the host's answers",
            ),
            (&["run", "-x", "a"][..], "unknown flag `-x` for run"),
            (&["bind", "a"][..], "bind needs --target TARGET (telos bind --list-targets)"),
            (&["bind", "--target=x", "a"][..], "bind needs --out DIR"),
            (&["bind", "--target=x", "--out", "o"][..], "bind needs a FILE"),
            (&["bind", "--target"][..], "--target needs a TARGET"),
            (&["bind", "--entry=", "a"][..], "--entry needs a NAME"),
            (&["bind", "--option", "x"][..], "--option needs KEY=VALUE, got `x`"),
            (&["bind", "--option==1"][..], "--option needs KEY=VALUE, got `=1`"),
            (&["bind", "--force", "--check"][..], "--force and --check do not go together"),
            (&["bind", "--force=1"][..], "unknown flag `--force=1` for bind"),
            (&["bind", "-q"][..], "unknown flag `-q` for bind"),
            (&["bind", "a", "b"][..], "bind takes one FILE"),
        ] {
            assert_eq!(parse(&argv(args)), Err(expected.to_owned()), "{args:?}");
        }
    }
}
