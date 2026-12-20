//! `telos run`: load a script through the `telos` façade (syntax, then the checker
//! gate, then the runtime's load) and drive one entry to completion.
//!
//! The host loop is [`drive`]: it steps an [`Execution`] with a budget. When an
//! operation of a granted effect (`--grant`) reaches the host, it prints the request
//! to stdout as `? Effect.Op(ARG, ...)` and reads the answer, one Telos literal per
//! line, from standard input; a refused answer (malformed, or not of the declared
//! answer type) is reported on stderr and the same request is asked again, since the
//! token stays pending. End of input cancels the execution.
//!
//! A FILE that starts with the artifact magic (`telos compile`) is not source: it is
//! loaded by the runtime alone ([`telos::embed::Program::load`]), without the
//! parser or the checker, and runs the same way. Its diagnostics have no source to
//! point into, so they print without a line and column.

use std::io::{self, BufRead, BufReader, Write};

use telos::artifact;
use telos::embed::Program;
use telos::{
    CallError, Execution, Family, HostValue, LoadError, Progress, State, Suspension, Unestablished,
};
use telos_core::Diagnostic;
use telos_modules::Linked;

use crate::cli::{Io, RunOptions, usage};
use crate::exit::Exit;
use crate::modules::{self, Graph};
use crate::{args, grants, input};

/// Evaluation steps per [`Execution::step`]; the slice only bounds how long the host
/// goes without control.
const BUDGET: u64 = 1 << 20;

pub(crate) fn run(options: &RunOptions, io: &mut Io<'_>) -> io::Result<Exit> {
    let (program, script) = match load(&options.file, io)? {
        Ok(loaded) => loaded,
        Err(exit) => return Ok(exit),
    };
    // Arguments are read once the program is loaded: a constructor is resolved
    // against its declarations.
    let mut values = Vec::with_capacity(options.args.len());
    for (i, text) in options.args.iter().enumerate() {
        match args::parse(&program, i + 1, text) {
            Ok(value) => values.push(value),
            Err(message) => return usage(io.err, &message),
        }
    }
    let grants = match grants::resolve(&program, &options.grants) {
        Ok(grants) => grants,
        Err(message) => {
            writeln!(io.err, "{}: error[host-call]: {message}", script.name())?;
            return Ok(Exit::Usage);
        }
    };
    let grants: Vec<&str> = grants.iter().map(String::as_str).collect();
    let mut answers = BufReader::new(&mut *io.stdin);
    let ended = program
        .start(&options.entry, &values, &grants)
        .map_err(Driven::Call)
        .and_then(|execution| drive(&program, execution, &mut answers, io.out, io.err));
    match ended {
        Ok(Some(value)) => {
            writeln!(io.out, "{}", args::render(&program, &value))?;
            Ok(if is_err(&value) { Exit::ErrValue } else { Exit::Ok })
        }
        Ok(None) => {
            writeln!(
                io.err,
                "{}: cancelled: standard input ended while a request was pending",
                script.name()
            )?;
            Ok(Exit::Cancelled)
        }
        Err(Driven::Io(e)) => Err(e),
        Err(Driven::Call(error)) => {
            writeln!(io.err, "{}", script.render(error.diagnostic()))?;
            Ok(match error {
                CallError::Host(_) => Exit::Usage,
                CallError::Failed(_) => Exit::Defect,
                CallError::Unsupported(_) => Exit::Unsupported,
            })
        }
    }
}

/// Why [`drive`] stopped without a value.
enum Driven {
    Call(CallError),
    Io(io::Error),
}

impl From<CallError> for Driven {
    fn from(e: CallError) -> Self {
        Self::Call(e)
    }
}

impl From<io::Error> for Driven {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// The host loop: step until the execution returns (`Some`) or fails, answering each
/// request from `answers`; `None` if `answers` ended and the execution was cancelled.
fn drive(
    program: &Program,
    mut execution: Execution,
    answers: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<Option<HostValue>, Driven> {
    let mut cancelled = false;
    loop {
        match execution.step(BUDGET)? {
            Progress::Done(value) => return Ok(Some(value)),
            Progress::Cancelled => return Ok(None),
            Progress::Paused => {}
            Progress::Suspended(suspension) => {
                if !answer(program, &mut execution, &suspension, answers, out, err)? {
                    if cancelled {
                        // Input ended while cleanup waits on the host: nothing can answer
                        // it. Say so instead of dropping the remaining releases silently.
                        let request = &suspension.request;
                        writeln!(
                            err,
                            "telos: cleanup abandoned: a release waits on {}.{} and no answer can follow; the remaining releases do not run",
                            grants::spell(&request.effect),
                            request.op
                        )?;
                        execution.abandon();
                        return Ok(None);
                    }
                    // Cancel; the cleanup it runs is stepped (and answered) like any work.
                    cancelled = true;
                    if let State::Cancelled = execution.cancel(suspension.token)? {
                        return Ok(None);
                    }
                }
            }
        }
    }
}

/// Ask for an answer to `suspension` until one is accepted (`true`) or input ends.
fn answer(
    program: &Program,
    execution: &mut Execution,
    suspension: &Suspension,
    answers: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, Driven> {
    let request = &suspension.request;
    let args: Vec<String> = request.args.iter().map(|v| args::render(program, v)).collect();
    let mut line = String::new();
    loop {
        writeln!(out, "? {}.{}({})", grants::spell(&request.effect), request.op, args.join(", "))?;
        out.flush()?;
        line.clear();
        if answers.read_line(&mut line)? == 0 {
            return Ok(false);
        }
        let text = line.trim_end_matches(['\n', '\r']);
        let refusal = match args::parse_answer(program, text) {
            Ok(value) => match execution.complete(suspension.token, &value) {
                Ok(()) => return Ok(true),
                Err(CallError::Host(d)) => d.message,
                Err(other) => return Err(other.into()),
            },
            Err(message) => message,
        };
        writeln!(err, "telos: answer refused: {refusal}")?;
    }
}

fn is_err(value: &HostValue) -> bool {
    matches!(value, HostValue::Variant { family: Family::Result, tag, .. } if tag == "Err")
}

/// Print why the program was refused and choose the exit status: a fault of the
/// program (1), something the checker did not establish (2), something this
/// implementation does not run yet (69), or a disagreement between the checker and
/// the runtime (70).
pub(crate) fn refused(linked: &Linked, error: &LoadError, err: &mut dyn Write) -> io::Result<Exit> {
    let (diagnostics, status, exit) = match error {
        LoadError::Syntax(d) => (vec![d.clone()], "rejected", Exit::Rejected),
        LoadError::Rejected(e) => (e.diagnostics.clone(), "rejected", Exit::Rejected),
        LoadError::Incomplete { reason: Unestablished::Check, report } => {
            (report.diagnostics.clone(), "incomplete", Exit::Incomplete)
        }
        LoadError::Unsupported(d) => (vec![d.clone()], "unsupported", Exit::Unsupported),
        LoadError::Runtime(d) => (vec![d.clone()], "refused by the runtime", Exit::Internal),
    };
    for d in &diagnostics {
        writeln!(err, "{}", linked.render(d))?;
    }
    let name = linked.sources.iter().next().map_or("<program>", |(_, s)| s.name());
    writeln!(err, "{name}: {status}")?;
    Ok(exit)
}

/// What `telos run` loaded: the module graph of a script, or an artifact.
pub(crate) enum Script {
    Linked(Linked),
    Artifact(String),
}

impl Script {
    /// The name the `name: status` lines use.
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Linked(linked) => {
                linked.sources.iter().next().map_or("<program>", |(_, s)| s.name())
            }
            Self::Artifact(name) => name,
        }
    }

    /// `d` with its location, when there is a source to locate it in.
    pub(crate) fn render(&self, d: &Diagnostic) -> String {
        match self {
            Self::Linked(linked) => linked.render(d),
            Self::Artifact(name) => format!("{name}: {}[{}]: {}", d.severity, d.code, d.message),
        }
    }
}

/// Load `file`: an artifact by its magic, otherwise a script through the checker,
/// printing its warnings. `Err` is the exit status of a refusal already reported.
fn load(file: &str, io: &mut Io<'_>) -> io::Result<Result<(Program, Script), Exit>> {
    if file != input::STDIN {
        match std::fs::read(file) {
            Ok(bytes) if bytes.starts_with(&artifact::MAGIC) => {
                return load_artifact(file, &bytes, io.err);
            }
            // Not an artifact: read again as a script below, which reports a read error.
            _ => {}
        }
    }
    let mut linked = match modules::load(file, io.stdin) {
        Ok(Graph::Linked(linked)) => linked,
        Ok(graph @ Graph::Rejected(_)) => {
            let Graph::Rejected(rejected) = &graph else { unreachable!() };
            for d in &rejected.diagnostics {
                writeln!(io.err, "{}", rejected.sources.render(d))?;
            }
            writeln!(io.err, "{}: rejected", graph.name())?;
            return Ok(Err(Exit::Rejected));
        }
        Err(reason) => {
            writeln!(io.err, "{}: error[read]: {reason}", input::display_name(file))?;
            return Ok(Err(Exit::Rejected));
        }
    };
    let source = linked.sources.iter().next().map(|(_, s)| s.clone()).expect("the entry is loaded");
    let parsed = std::mem::take(&mut linked.program.decls);
    let program =
        match telos::Program::from_parsed(&source, telos_syntax::ast::Program { decls: parsed }) {
            Ok(program) => program,
            Err(error) => return refused(&linked, &error, io.err).map(Err),
        };
    for d in &program.report().diagnostics {
        writeln!(io.err, "{}", linked.render(d))?;
    }
    Ok(Ok((program.into_runtime(), Script::Linked(linked))))
}

/// Load the artifact `bytes` read from `file`. A damaged artifact, or one of another
/// format version, is refused (1); a construct this build does not run is 69; a
/// program the runtime refuses otherwise is 70.
fn load_artifact(
    file: &str,
    bytes: &[u8],
    err: &mut dyn Write,
) -> io::Result<Result<(Program, Script), Exit>> {
    let script = Script::Artifact(file.to_owned());
    let error = match Program::load(bytes) {
        Ok(program) => return Ok(Ok((program, script))),
        Err(error) => error,
    };
    let exit = match &error {
        telos::embed::LoadError::Artifact(_) | telos::embed::LoadError::Unchecked => {
            writeln!(err, "{file}: error[artifact]: {error}")?;
            Exit::Rejected
        }
        telos::embed::LoadError::Unsupported(d) => {
            writeln!(err, "{}", script.render(d))?;
            Exit::Unsupported
        }
        telos::embed::LoadError::Runtime(d) => {
            writeln!(err, "{}", script.render(d))?;
            Exit::Internal
        }
    };
    Ok(Err(exit))
}
