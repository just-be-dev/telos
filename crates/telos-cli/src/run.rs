//! `telos run`: load a script through the `telos` façade (syntax, then the checker
//! gate, then the runtime's load) and drive one entry to completion.
//!
//! The host loop is [`drive`]: it steps an [`Execution`] with a budget. When an
//! operation of a granted effect (`--grant`) reaches the host, it prints the request
//! to stdout as `? Effect.Op(ARG, ...)` and reads the answer, one Telos literal per
//! line, from standard input; a refused answer (malformed, or not of the declared
//! answer type) is reported on stderr and the same request is asked again, since the
//! token stays pending. End of input cancels the execution.

use std::io::{self, BufRead, BufReader, Write};

use telos::{
    CallError, Execution, Family, HostValue, LoadError, Progress, Suspension, Unestablished,
};
use telos_core::{Code, Diagnostic, Phase, Severity, Source};

use crate::cli::{Io, RunOptions, usage};
use crate::exit::Exit;
use crate::{args, input};

/// Evaluation steps per [`Execution::step`]; the slice only bounds how long the host
/// goes without control.
const BUDGET: u64 = 1 << 20;

/// The code of the diagnostic `run` prints for an explicit `requires` row, which the
/// checker does not check yet ([`Unestablished::RequirementRows`]).
const REQUIREMENT_ROWS: Code = Code::new("requirement-rows-unchecked");

pub(crate) fn run(options: &RunOptions, io: &mut Io<'_>) -> io::Result<Exit> {
    let mut values = Vec::with_capacity(options.args.len());
    for (i, text) in options.args.iter().enumerate() {
        match args::parse(i + 1, text) {
            Ok(value) => values.push(value),
            Err(message) => return usage(io.err, &message),
        }
    }
    let source = match input::read(&options.file, io.stdin) {
        Ok(source) => source,
        Err(reason) => {
            writeln!(io.err, "{}: error[read]: {reason}", input::display_name(&options.file))?;
            return Ok(Exit::Rejected);
        }
    };
    let program = match telos::load(&source) {
        Ok(program) => program,
        Err(error) => return refused(&source, &error, io.err),
    };
    for d in &program.report().diagnostics {
        writeln!(io.err, "{}", d.render(&source))?;
    }
    let grants: Vec<&str> = options.grants.iter().map(String::as_str).collect();
    let mut answers = BufReader::new(&mut *io.stdin);
    let ended = program
        .start(&options.entry, &values, &grants)
        .map_err(Driven::Call)
        .and_then(|execution| drive(execution, &mut answers, io.out, io.err));
    match ended {
        Ok(Some(value)) => {
            writeln!(io.out, "{value}")?;
            Ok(if is_err(&value) { Exit::ErrValue } else { Exit::Ok })
        }
        Ok(None) => {
            writeln!(
                io.err,
                "{}: cancelled: standard input ended while a request was pending",
                source.name()
            )?;
            Ok(Exit::Cancelled)
        }
        Err(Driven::Io(e)) => Err(e),
        Err(Driven::Call(error)) => {
            writeln!(io.err, "{}", error.diagnostic().render(&source))?;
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
    mut execution: Execution,
    answers: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<Option<HostValue>, Driven> {
    loop {
        match execution.step(BUDGET)? {
            Progress::Done(value) => return Ok(Some(value)),
            Progress::Paused => {}
            Progress::Suspended(suspension) => {
                if !answer(&mut execution, &suspension, answers, out, err)? {
                    execution.cancel(suspension.token)?;
                    return Ok(None);
                }
            }
        }
    }
}

/// Ask for an answer to `suspension` until one is accepted (`true`) or input ends.
fn answer(
    execution: &mut Execution,
    suspension: &Suspension,
    answers: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, Driven> {
    let request = &suspension.request;
    let args: Vec<String> = request.args.iter().map(ToString::to_string).collect();
    let mut line = String::new();
    loop {
        writeln!(out, "? {}.{}({})", request.effect, request.op, args.join(", "))?;
        out.flush()?;
        line.clear();
        if answers.read_line(&mut line)? == 0 {
            return Ok(false);
        }
        let text = line.trim_end_matches(['\n', '\r']);
        let refusal = match args::parse_answer(text) {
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
fn refused(source: &Source, error: &LoadError, err: &mut dyn Write) -> io::Result<Exit> {
    let (diagnostics, status, exit) = match error {
        LoadError::Syntax(d) => (vec![d.clone()], "rejected", Exit::Rejected),
        LoadError::Rejected(e) => (e.diagnostics.clone(), "rejected", Exit::Rejected),
        LoadError::Incomplete { reason: Unestablished::Check, report } => {
            (report.diagnostics.clone(), "incomplete", Exit::Incomplete)
        }
        LoadError::Incomplete { reason: Unestablished::RequirementRows(span), .. } => {
            let d = Diagnostic::new(
                Phase::Check,
                Severity::Incomplete,
                REQUIREMENT_ROWS,
                "Requirement rows are not checked yet, so a program that declares effects \
                 and writes an explicit `requires` row does not run",
            )
            .with_span(*span);
            (vec![d], "incomplete", Exit::Incomplete)
        }
        LoadError::Unsupported(d) => (vec![d.clone()], "unsupported", Exit::Unsupported),
        LoadError::Runtime(d) => (vec![d.clone()], "refused by the runtime", Exit::Internal),
    };
    for d in &diagnostics {
        writeln!(err, "{}", d.render(source))?;
    }
    writeln!(err, "{}: {status}", source.name())?;
    Ok(exit)
}
