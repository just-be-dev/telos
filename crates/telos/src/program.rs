//! Loading through the checker gate, and running entries.

use std::rc::Rc;

use telos_check::{CheckReport, LoadPolicy, Status};
use telos_core::Source;
use telos_runtime::completion::{Insertion, Target, Wrap};
use telos_runtime::{Limits, Value, codes};
use telos_syntax::ast::{self, Decl};

use crate::conform::conforms;
use crate::entries::{Entries, Entry};
use crate::error::{CallError, LoadError, Unestablished};
use crate::execution::{Execution, classify, host};
use crate::value::{Declared, Family, HostValue};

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
        let types = crate::conform::Types::of(&program);
        let declared = Rc::new(Declared { errors, unions, types });
        Ok(Self { runtime, report, entries, declared })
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

    /// The family a host value built with constructor `tag` belongs to, as a host
    /// reads a written constructor (`Some(1)`, `NotFound("x")`, `Circle(1.0)`): `Ok`
    /// and `Err` are [`Family::Result`], `Some` and `None` [`Family::Option`], a
    /// declared `error` is [`Family::Error`] and a tagged union's constructor is
    /// [`Family::Named`] by the union that declares it. `union` qualifies the name
    /// (`DoorState.Open`, spec §2.3.3), which is needed when several unions declare
    /// `tag`; a union that spreads another names its constructors too. This only
    /// resolves names: [`Program::start`] and [`Execution::complete`] check the value
    /// against the declared types.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] for a name that is not a constructor, or is ambiguous.
    pub fn constructor(&self, union: Option<&str>, tag: &str) -> Result<Family, CallError> {
        let types = &self.declared.types;
        let builtin = match tag {
            "Ok" | "Err" => Some(("Result", Family::Result)),
            "Some" | "None" => Some(("Option", Family::Option)),
            _ => None,
        };
        match union {
            Some(u) => {
                if let Some((_, family)) = builtin.filter(|(name, _)| *name == u) {
                    return Ok(family);
                }
                if !types.is_type(u) {
                    return Err(host(format!("No union named {u}")));
                }
                types
                    .member_of(u, tag)
                    .map(Family::Named)
                    .ok_or_else(|| host(format!("No constructor {tag} in {u}")))
            }
            None => {
                if let Some((_, family)) = builtin {
                    return Ok(family);
                }
                let unions = types.unions_declaring(tag);
                match (unions.as_slice(), types.is_error(tag)) {
                    ([], true) => Ok(Family::Error),
                    ([u], false) => Ok(Family::Named((*u).to_owned())),
                    ([], false) => Err(host(format!("No constructor or error named {tag}"))),
                    (many, error) => {
                        let mut names: Vec<String> =
                            many.iter().map(|u| format!("{u}.{tag}")).collect();
                        if error {
                            names.push(format!("the error {tag}"));
                        }
                        Err(host(format!("{tag} is ambiguous: write {}", names.join(" or "))))
                    }
                }
            }
        }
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

    /// Convert `args` and check them against `entry`'s declared parameter types
    /// ([`conforms`]).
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
            // The constructors are checked against the declarations first, then the
            // whole value against the parameter's declared type.
            let value = arg.to_runtime(&self.declared).map_err(|r| host(r.0))?;
            if let Some(ty) = &param.ty {
                conforms(&self.declared.types, Some(ty), arg, &what).map_err(|r| host(r.0))?;
            }
            values.push(value);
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
            telos_check::Target::Absence => Target::Absence,
            telos_check::Target::Value => Target::Value,
            telos_check::Target::Reply => Target::Reply,
            telos_check::Target::Recovery => Target::Recovery,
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
        let ty = ast::Type { kind: ast::TypeKind::Hole, span: telos_core::Span::new(0, 0) };
        let types = crate::conform::Types::default();
        assert!(conforms(&types, Some(&ty), &HostValue::Unit, "x").is_ok());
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
             fn both() requires { Log, Counter } { draw() }\n\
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
