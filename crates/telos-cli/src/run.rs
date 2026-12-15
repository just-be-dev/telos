//! `telos run`: load a script through the `telos` façade (syntax, then the checker
//! gate, then the runtime's load) and drive one entry to completion.
//!
//! The host loop is [`drive`]: it steps an [`Execution`] with a budget until it ends.
//! Executions cannot suspend on a host request yet, so every run here is pure. When
//! the façade's [`Progress`] gains a suspended state, [`drive`] stops compiling until
//! that state is handled there, by a host that answers requests (the capabilities
//! `run` grants would be passed to [`telos::Program::start`] in [`run`]).

use std::io::{self, Write};

use telos::{CallError, Execution, Family, HostValue, LoadError, Program, Progress, Unestablished};
use telos_core::{Code, Diagnostic, Phase, Severity, Source};

use crate::cli::{Io, RunOptions, usage};
use crate::exit::Exit;
use crate::{args, input};

/// Evaluation steps per [`Execution::step`]. Pure runs need no interleaving; the
/// slice only bounds how long the host goes without control.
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
    match call(&program, &options.entry, &values) {
        Ok(value) => {
            writeln!(io.out, "{value}")?;
            Ok(if is_err(&value) { Exit::ErrValue } else { Exit::Ok })
        }
        Err(error) => {
            writeln!(io.err, "{}", error.diagnostic().render(&source))?;
            Ok(match error {
                CallError::Host(_) => Exit::Usage,
                CallError::Failed(_) => Exit::Defect,
                CallError::Unsupported(_) => Exit::Unsupported,
            })
        }
    }
}

/// Start `entry(args...)` with no capabilities and drive it.
fn call(program: &Program, entry: &str, args: &[HostValue]) -> Result<HostValue, CallError> {
    drive(program.start(entry, args, &[])?)
}

/// The host loop: step until the execution returns or fails.
fn drive(mut execution: Execution) -> Result<HostValue, CallError> {
    loop {
        match execution.step(BUDGET)? {
            Progress::Done(value) => return Ok(value),
            Progress::Paused => {}
        }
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
