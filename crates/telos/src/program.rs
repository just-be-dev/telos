//! Loading through the checker gate, and running entries.

use std::rc::Rc;

use telos_check::{CheckReport, LoadPolicy, Status};
use telos_core::Source;
use telos_runtime::completion::{Insertion, Target, Wrap};
use telos_runtime::{Limits, Value, codes};
use telos_syntax::ast::{self, Decl, TypeKind};

use crate::entries::{Entries, Entry};
use crate::error::{CallError, LoadError, Unestablished};
use crate::execution::{Execution, classify, host};
use crate::value::{Declared, HostValue};

/// An entry's contract, as `Program#signature` describes it (§10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// Parameter names, in order.
    pub params: Vec<String>,
    /// The effects the host must grant: the written `requires` row in its order, or
    /// the inferred row sorted (`Heap`, a runtime operation, is not listed).
    pub requirements: Vec<String>,
}

/// A program that passed the syntax gate, the checker gate and the runtime's load:
/// the only thing this crate runs.
#[derive(Clone, Debug)]
pub struct Program {
    runtime: telos_runtime::Program,
    report: CheckReport,
    entries: Entries,
    declared: Rc<Declared>,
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
    pub fn from_parsed(_source: &Source, parsed: ast::Program) -> Result<Self, LoadError> {
        // `AllowIncomplete` keeps the report of an incomplete program for the error.
        let loaded =
            telos_check::admit(parsed, LoadPolicy::AllowIncomplete).map_err(LoadError::Rejected)?;
        let (program, report) = loaded.into_parts();
        if report.status == Status::Incomplete {
            return Err(LoadError::Incomplete {
                reason: Unestablished::Check,
                report: Box::new(report),
            });
        }
        let entries = Entries::of(&program, &report);
        let insertions: Vec<Insertion> =
            report.elaboration.insertions.iter().map(insertion).collect();
        let rows = rows(&report.elaboration);
        let runtime = telos_runtime::Program::load_elaborated_rows(&program, insertions, rows)
            .map_err(|d| {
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
        let unions = crate::value::declared_unions(&program);
        Ok(Self { runtime, report, entries, declared: Rc::new(Declared { errors, unions }) })
    }

    /// The checker's report: warnings, declaration types and the elaboration.
    #[must_use]
    pub const fn report(&self) -> &CheckReport {
        &self.report
    }

    /// The effects a host may grant: `effect` declarations and inline machine effects,
    /// sorted.
    pub fn effects(&self) -> impl Iterator<Item = &str> {
        self.entries.effects.iter().map(String::as_str)
    }

    /// The effects `entry` requires of the host (as in [`Signature::requirements`]);
    /// `None` if there is no such function.
    #[must_use]
    pub fn requirements(&self, entry: &str) -> Option<&[String]> {
        self.entries.functions.get(entry).map(|e| e.requirements.as_slice())
    }

    /// The contract of `entry`.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] if there is no such function.
    pub fn signature(&self, entry: &str) -> Result<Signature, CallError> {
        let e = self.entry(entry)?;
        Ok(Signature {
            params: e.params.iter().map(|p| p.name.name.clone()).collect(),
            requirements: e.requirements.clone(),
        })
    }

    /// Run `entry(args...)` to completion with no host capabilities (`Program.call`).
    /// An entry that fails returns its `Err` as a value.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] for a missing entry, arguments that do not fit, or a run
    /// that reaches the host with an operation (no capability is granted);
    /// [`CallError::Failed`] for a defect; [`CallError::Unsupported`] for a construct
    /// this implementation cannot run yet.
    pub fn call(&self, entry: &str, args: &[HostValue]) -> Result<HostValue, CallError> {
        let e = self.entry(entry)?;
        if !e.requirements.is_empty() {
            return Err(host(format!(
                "{entry} requires host capabilities; use start() or run() to execute it"
            )));
        }
        let values = self.arguments(entry, e, args)?;
        let mut execution = self.begin(entry, values, &[], Limits::default())?;
        execution.finish()
    }

    /// Start an execution of `entry(args...)`, granting `capabilities` (`Program.start`).
    /// It does not run until [`Execution::step`] or [`Execution::run`]. An operation
    /// that reaches the host suspends the execution with a one-shot token if its
    /// effect is granted, and ends it with [`CallError::Host`] otherwise.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] for a missing entry, arguments that do not fit, or a
    /// capability that is not an effect the program declares, or a required effect
    /// the host does not grant (the entry's checked requirement row, §10 "Start").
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
        let missing: Vec<&str> = e
            .requirements
            .iter()
            .map(String::as_str)
            .filter(|r| !capabilities.contains(r))
            .collect();
        if !missing.is_empty() {
            return Err(host(format!(
                "{entry} requires {}, which the host does not provide",
                missing.join(", ")
            )));
        }
        self.begin(entry, values, capabilities, limits)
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

    fn begin(
        &self,
        name: &str,
        args: Vec<Value>,
        capabilities: &[&str],
        limits: Limits,
    ) -> Result<Execution, CallError> {
        let run = self.runtime.start_with(name, args, limits).map_err(classify)?;
        Ok(Execution::new(run, self.declared.clone(), capabilities))
    }
}

/// The reference's `checkValue`: `Int`, `Float`, `Bool`, `String` and `Unit` (also
/// written `()`) are checked, tuples and `List<T>` item by item and records field by
/// field; other annotations accept any value.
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
            TypeKind::Name { name, args } if name.as_str() == "List" && args.len() == 1 => {
                let HostValue::List(items) = value else {
                    return Err(host(format!("Expected a List for {what}, got {value}")));
                };
                work.extend(items.iter().map(|v| (&args[0], v)));
            }
            TypeKind::Name { name, .. } => {
                let fits = match name.as_str() {
                    "Int" => matches!(value, HostValue::Int(_)),
                    "Float" => matches!(value, HostValue::Float(_)),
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
            // A record needs its written fields; without `..R`, no others (§2.3.2).
            TypeKind::Record { fields, rest } => {
                let HostValue::Record(values) = value else {
                    return Err(host(format!("Expected a record for {what}, got {value}")));
                };
                for field in fields {
                    let Some(v) = values.get(field.name.as_str()) else {
                        return Err(host(format!(
                            "Expected field {} in {what}, got {value}",
                            field.name.as_str()
                        )));
                    };
                    work.push((&field.ty, v));
                }
                if rest.is_none()
                    && let Some(extra) =
                        values.keys().find(|k| !fields.iter().any(|f| f.name.as_str() == *k))
                {
                    return Err(host(format!("Unexpected field {extra} in {what}, got {value}")));
                }
            }
            TypeKind::Hole
            | TypeKind::Union(_)
            | TypeKind::Fn { .. }
            | TypeKind::Full { .. }
            | TypeKind::Spread(_) => {}
        }
    }
    Ok(())
}

/// The checker's full-row decisions in the runtime's terms (§5.8.1).
fn rows(e: &telos_check::Elaboration) -> telos_runtime::Rows {
    let wrap = |w: telos_check::Wrap| match w {
        telos_check::Wrap::Ok => Wrap::Ok,
        telos_check::Wrap::Some => Wrap::Some,
        telos_check::Wrap::OkSome => Wrap::OkSome,
    };
    telos_runtime::Rows {
        functions: e.row_functions.iter().cloned().collect(),
        evidence: e
            .evidence
            .iter()
            .map(|ev| {
                let arg = match ev.shape {
                    telos_check::RowShape::Known(w) => telos_runtime::RowArg::Known(w.map(wrap)),
                    telos_check::RowShape::Inherited => telos_runtime::RowArg::Inherited,
                };
                (ev.span, arg)
            })
            .collect(),
        tails: e.row_tails.iter().copied().collect(),
    }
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

    fn program(text: &str) -> Program {
        let source = Source::new("t.telos", text).expect("small source");
        load(&source).expect("loads")
    }

    #[test]
    fn signatures_list_checked_requirement_rows() {
        let p = program(
            "effect Counter =\n    | Next -> Int\neffect Log =\n    | Info(m: String) -> Unit\n\
             fn draw() { Counter.Next }\n\
             fn both() requires Log | Counter { draw() }\n\
             fn pure(n: Int) { n + 1 }\n",
        );
        let sig = |name| p.signature(name).expect("signature").requirements;
        assert_eq!(sig("draw"), ["Counter"]);
        // A written row is the advertised contract, in its written order.
        assert_eq!(sig("both"), ["Log", "Counter"]);
        assert!(sig("pure").is_empty());
        assert_eq!(
            p.call("pure", &[HostValue::Int(telos_runtime::Int::from(1))]),
            Ok(HostValue::Int(telos_runtime::Int::from(2)))
        );
        assert!(matches!(p.call("draw", &[]), Err(CallError::Host(_))));
        assert!(matches!(p.start("draw", &[], &[]), Err(CallError::Host(_))));
    }

    #[test]
    fn a_row_violation_is_rejected_at_load() {
        let source = Source::new(
            "t.telos",
            "effect Counter =\n    | Next -> Int\nfn f() requires {} { Counter.Next }\n",
        )
        .expect("small source");
        assert!(matches!(load(&source), Err(LoadError::Rejected(_))));
    }
}
