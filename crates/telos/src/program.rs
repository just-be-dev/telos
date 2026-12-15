//! Loading through the checker gate, and running entries.

use telos_check::{CheckReport, LoadPolicy, Status};
use telos_core::{Code, Diagnostic, Phase, Source};
use telos_runtime::completion::{Insertion, Target, Wrap};
use telos_runtime::{Limits, Value, codes};
use telos_syntax::ast::{self, Decl, TypeKind};
use telos_syntax::lexer::{Keyword, Token, TokenKind, tokenize};

use crate::entries::{Entries, Entry, Requirements};
use crate::error::{CallError, LoadError, Unestablished};
use crate::value::{Declared, HostValue};

/// An entry's contract, as `Program#signature` describes it (§10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// Parameter names, in order.
    pub params: Vec<String>,
    /// The effects the host must grant, sorted. Only entries whose row is proven empty
    /// have a signature yet (see [`Requirements`]).
    pub requirements: Vec<String>,
}

/// A program that passed the syntax gate, the checker gate and the runtime's load:
/// the only thing this crate runs.
#[derive(Clone, Debug)]
pub struct Program {
    runtime: telos_runtime::Program,
    report: CheckReport,
    entries: Entries,
    declared: Declared,
}

/// Parse, check and load `source`.
///
/// # Errors
///
/// A [`LoadError`]: syntax, a checker rejection, an incomplete check, or a runtime
/// load refusal.
pub fn load(source: &Source) -> Result<Program, LoadError> {
    let parsed = telos_syntax::parse(source).map_err(LoadError::Syntax)?;
    Program::from_parsed(source, parsed)
}

impl Program {
    /// Check and load `parsed`, the tree of `source` (for hosts that parse with their
    /// own options). Only a [`Status::Verified`] report (warnings allowed) is admitted;
    /// the runtime then applies exactly the checker's completions (§8.3.2) through
    /// `telos_runtime::Program::load_elaborated`.
    ///
    /// # Errors
    ///
    /// As [`load`], without the syntax case.
    pub fn from_parsed(source: &Source, parsed: ast::Program) -> Result<Self, LoadError> {
        // `AllowIncomplete` keeps the report of an incomplete program for the error.
        let loaded =
            telos_check::admit(parsed, LoadPolicy::AllowIncomplete).map_err(LoadError::Rejected)?;
        let tokens = tokenize(source).unwrap_or_default();
        let (program, report) = loaded.into_parts();
        if report.status == Status::Incomplete {
            return Err(LoadError::Incomplete {
                reason: Unestablished::Check,
                report: Box::new(report),
            });
        }
        let entries = Entries::of(source, &tokens, &program);
        if !entries.effects.is_empty()
            && let Some(span) = explicit_row(source, &tokens)
        {
            return Err(LoadError::Incomplete {
                reason: Unestablished::RequirementRows(span),
                report: Box::new(report),
            });
        }
        let insertions: Vec<Insertion> =
            report.elaboration.insertions.iter().map(insertion).collect();
        let runtime =
            telos_runtime::Program::load_elaborated(&program, insertions).map_err(|d| {
                if d.code == codes::UNSUPPORTED {
                    LoadError::Unsupported(d)
                } else {
                    LoadError::Runtime(d)
                }
            })?;
        let errors = program
            .decls
            .iter()
            .filter_map(|d| match d {
                Decl::Error(e) => Some((e.name.name.clone(), e.fields.len())),
                _ => None,
            })
            .collect();
        Ok(Self { runtime, report, entries, declared: Declared { errors } })
    }

    /// The checker's report: warnings, declaration types and the elaboration.
    #[must_use]
    pub const fn report(&self) -> &CheckReport {
        &self.report
    }

    /// What is known about `entry`'s requirement row; `None` if there is no such
    /// function.
    #[must_use]
    pub fn requirements(&self, entry: &str) -> Option<Requirements> {
        self.entries.functions.get(entry).map(|e| e.requirements)
    }

    /// The contract of `entry`.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] if there is no such function, [`CallError::Unsupported`]
    /// if its requirements are not established.
    pub fn signature(&self, entry: &str) -> Result<Signature, CallError> {
        let e = self.entry(entry)?;
        pure(entry, e)?;
        Ok(Signature {
            params: e.params.iter().map(|p| p.name.name.clone()).collect(),
            requirements: Vec::new(),
        })
    }

    /// Run `entry(args...)` to completion with no host capabilities (`Program.call`).
    /// An entry that fails returns its `Err` as a value.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] for a missing entry, an entry with requirements, or
    /// arguments that do not fit; [`CallError::Failed`] for a defect;
    /// [`CallError::Unsupported`] for an entry this implementation cannot run yet.
    pub fn call(&self, entry: &str, args: &[HostValue]) -> Result<HostValue, CallError> {
        let e = self.entry(entry)?;
        pure(entry, e)?;
        let values = self.arguments(entry, e, args)?;
        let mut execution = self.begin(entry, values, Limits::default())?;
        execution.finish()
    }

    /// Start an execution of `entry(args...)`, granting `capabilities` (`Program.start`).
    /// It does not run until [`Execution::step`].
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] for a missing entry, arguments that do not fit, or a
    /// capability that is not an effect the program declares;
    /// [`CallError::Unsupported`] if the entry's requirements are not established
    /// (effects, handlers and machines are not implemented yet).
    pub fn start(
        &self,
        entry: &str,
        args: &[HostValue],
        capabilities: &[&str],
    ) -> Result<Execution, CallError> {
        self.start_with(entry, args, capabilities, Limits::default())
    }

    /// [`Program::start`] with the runtime's frame and heap `limits`.
    ///
    /// # Errors
    ///
    /// As [`Program::start`].
    pub fn start_with(
        &self,
        entry: &str,
        args: &[HostValue],
        capabilities: &[&str],
        limits: Limits,
    ) -> Result<Execution, CallError> {
        let e = self.entry(entry)?;
        let values = self.arguments(entry, e, args)?;
        for capability in capabilities {
            if !self.entries.effects.contains(*capability) {
                return Err(host(format!(
                    "Capability {capability} is not an effect declared by the script"
                )));
            }
        }
        pure(entry, e)?;
        self.begin(entry, values, limits)
    }

    fn entry(&self, name: &str) -> Result<&Entry, CallError> {
        self.entries.functions.get(name).ok_or_else(|| host(format!("No function named {name}")))
    }

    /// Check `args` against `entry`'s parameters as the reference's `checkValue`
    /// does, then convert them.
    fn arguments(
        &self,
        name: &str,
        entry: &Entry,
        args: &[HostValue],
    ) -> Result<Vec<Value>, CallError> {
        if args.len() != entry.params.len() {
            return Err(host(format!(
                "{name} expects {} argument(s), got {}",
                entry.params.len(),
                args.len()
            )));
        }
        let mut values = Vec::with_capacity(args.len());
        for (param, arg) in entry.params.iter().zip(args) {
            let what = format!("argument {} of {name}", param.name.as_str());
            if let Some(ty) = &param.ty {
                check_value(ty, arg, &what)?;
            }
            values.push(arg.to_runtime(&self.declared).map_err(|r| host(r.0))?);
        }
        Ok(values)
    }

    fn begin(&self, name: &str, args: Vec<Value>, limits: Limits) -> Result<Execution, CallError> {
        let run = self.runtime.start_with(name, args, limits).map_err(classify)?;
        Ok(Execution { run })
    }
}

/// An execution of an entry: heap data the host drives with [`Execution::step`].
#[derive(Debug)]
pub struct Execution {
    run: telos_runtime::Run,
}

/// What an [`Execution`] did in one [`Execution::step`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// The entry returned this value (an `Err` for an entry that failed).
    Done(HostValue),
    /// The budget ran out; step again to continue.
    Paused,
}

impl Execution {
    /// Take up to `budget` evaluation steps.
    ///
    /// # Errors
    ///
    /// [`CallError::Failed`] for a defect, [`CallError::Unsupported`] when the run
    /// reaches a construct this runtime does not implement, [`CallError::Host`] when
    /// stepped after it ended.
    pub fn step(&mut self, budget: u64) -> Result<Progress, CallError> {
        match self.run.step(budget) {
            telos_runtime::Step::Done(v) => Ok(Progress::Done(HostValue::from_runtime(&v))),
            telos_runtime::Step::Paused => Ok(Progress::Paused),
            telos_runtime::Step::Failed(d) => Err(classify(d)),
        }
    }

    /// Step until the execution ends.
    ///
    /// # Errors
    ///
    /// As [`Execution::step`].
    pub fn finish(&mut self) -> Result<HostValue, CallError> {
        loop {
            if let Progress::Done(v) = self.step(u64::MAX)? {
                return Ok(v);
            }
        }
    }
}

fn host(message: String) -> CallError {
    CallError::Host(Diagnostic::error(Phase::Host, codes::HOST_CALL, message))
}

fn classify(d: Diagnostic) -> CallError {
    if d.code == codes::UNSUPPORTED {
        CallError::Unsupported(d)
    } else if d.phase == Phase::Host {
        CallError::Host(d)
    } else {
        CallError::Failed(d)
    }
}

/// `Ok` if `entry`'s requirement row is proven empty.
fn pure(name: &str, entry: &Entry) -> Result<(), CallError> {
    match entry.requirements {
        Requirements::None => Ok(()),
        Requirements::Unknown => Err(CallError::Unsupported(Diagnostic::error(
            Phase::Host,
            REQUIREMENTS_UNKNOWN,
            format!(
                "The requirements of {name} are not established: requirement rows, effects, \
                 handlers and machines are not implemented yet"
            ),
        ))),
    }
}

/// An entry whose requirement row this implementation cannot establish yet.
pub const REQUIREMENTS_UNKNOWN: Code = Code::new("requirements-unknown");

/// The reference's `checkValue`: `Int`, `Bool`, `String` and `Unit` (also written
/// `()`) are checked, tuples item by item; other annotations accept any value.
fn check_value(ty: &ast::Type, value: &HostValue, what: &str) -> Result<(), CallError> {
    let mut work = vec![(ty, value)];
    while let Some((ty, value)) = work.pop() {
        match &ty.kind {
            TypeKind::Tuple(items) if items.is_empty() => {
                if *value != HostValue::Unit {
                    return Err(host(format!("Expected Unit for {what}, got {value}")));
                }
            }
            TypeKind::Tuple(items) => match value {
                HostValue::Tuple(values) if values.len() == items.len() => {
                    work.extend(items.iter().zip(values));
                }
                _ => {
                    return Err(host(format!(
                        "Expected a {}-tuple for {what}, got {value}",
                        items.len()
                    )));
                }
            },
            TypeKind::Name { name, .. } => {
                let fits = match name.as_str() {
                    "Int" => matches!(value, HostValue::Int(_)),
                    "Bool" => matches!(value, HostValue::Bool(_)),
                    "String" => matches!(value, HostValue::String(_)),
                    "Unit" => *value == HostValue::Unit,
                    _ => true,
                };
                if !fits {
                    return Err(host(format!(
                        "Expected {} for {what}, got {value}",
                        name.as_str()
                    )));
                }
            }
            TypeKind::Hole | TypeKind::Union(_) => {}
        }
    }
    Ok(())
}

/// The first explicit `requires` row (anything but `requires _`), by its row's span.
fn explicit_row(source: &Source, tokens: &[Token]) -> Option<telos_core::Span> {
    tokens.windows(2).find_map(|pair| {
        (matches!(pair[0].kind, TokenKind::Keyword(Keyword::Requires))
            && source.slice(pair[1].span) != Some("_"))
        .then_some(pair[0].span)
    })
}

fn insertion(i: &telos_check::Insertion) -> Insertion {
    Insertion {
        span: i.span,
        wrap: match i.wrap {
            telos_check::Wrap::Ok => Wrap::Ok,
            telos_check::Wrap::Some => Wrap::Some,
            telos_check::Wrap::OkSome => Wrap::OkSome,
        },
        target: match i.target {
            telos_check::Target::Value => Target::Value,
            telos_check::Target::Reply => Target::Reply,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertions_convert_field_for_field() {
        let span = telos_core::Span::new(3, 9);
        let i = insertion(&telos_check::Insertion {
            span,
            wrap: telos_check::Wrap::OkSome,
            target: telos_check::Target::Reply,
        });
        assert_eq!(i, Insertion { span, wrap: Wrap::OkSome, target: Target::Reply });
    }

    #[test]
    fn unannotated_parameters_take_any_value() {
        let ty = ast::Type { kind: TypeKind::Hole, span: telos_core::Span::new(0, 0) };
        assert!(check_value(&ty, &HostValue::Unit, "x").is_ok());
    }
}
