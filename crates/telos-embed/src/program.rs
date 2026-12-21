//! Loading checked programs and running their entries.

use std::rc::Rc;

use telos_ir::artifact::{self, Limits as ArtifactLimits};
use telos_ir::ast::Decl;
use telos_ir::{CheckedProgram, Completion};
use telos_runtime::{Limits, Value};

use crate::conform::conforms;
use crate::entries::{Entries, Entry};
use crate::error::{CallError, LoadError};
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

/// A checked program loaded by the runtime: the only thing this crate runs.
#[derive(Clone, Debug)]
pub struct Program {
    runtime: telos_runtime::Program,
    entries: Entries,
    declared: Rc<Declared>,
}

impl Program {
    /// Load artifact `bytes` (`telos compile`, `telos::compile`) within the default
    /// [`artifact::Limits`].
    ///
    /// The artifact is trusted: its completions, rows and requirement rows are taken
    /// as the checker recorded them (`docs/artifacts.md`, "Trust").
    ///
    /// # Errors
    ///
    /// [`LoadError::Artifact`] for bytes that are not an artifact of this format
    /// version, are damaged or exceed a limit; [`LoadError::Runtime`] or
    /// [`LoadError::Unsupported`] for a program the runtime refuses.
    pub fn load(bytes: &[u8]) -> Result<Self, LoadError> {
        Self::load_with(bytes, &ArtifactLimits::default())
    }

    /// [`Program::load`] within `limits`.
    ///
    /// # Errors
    ///
    /// As [`Program::load`].
    pub fn load_with(bytes: &[u8], limits: &ArtifactLimits) -> Result<Self, LoadError> {
        Self::from_checked(&artifact::decode(bytes, limits)?)
    }

    /// Load a checked program already in memory (what `telos_check` compiles).
    ///
    /// # Errors
    ///
    /// [`LoadError::Unchecked`] for a program whose completions the checker did not
    /// decide ([`Completion::Inferred`]); otherwise as [`Program::load`].
    pub fn from_checked(checked: &CheckedProgram) -> Result<Self, LoadError> {
        if matches!(checked.completion(), Completion::Inferred) {
            return Err(LoadError::Unchecked);
        }
        let program = checked.program();
        let entries = Entries::of(checked);
        let runtime = telos_runtime::Program::load_checked(checked).map_err(LoadError::runtime)?;
        let errors = program
            .decls
            .iter()
            .filter_map(|d| match d {
                Decl::Error(e) => Some((e.name.name.clone(), e.fields.len())),
                _ => None,
            })
            .collect();
        let unions = crate::value::declared_unions(program);
        let types = crate::conform::Types::of(program);
        let declared = Rc::new(Declared { errors, unions, types });
        Ok(Self { runtime, entries, declared })
    }

    /// The same program run by the runtime's reference tree walker alone, without its
    /// fast path: the same results, requests and defects, more slowly (for differential
    /// testing and measurement).
    #[must_use]
    pub fn reference(&self) -> Self {
        Self { runtime: self.runtime.reference(), ..self.clone() }
    }

    /// How many of the program's functions (lambdas included) run on the runtime's
    /// fast path, of how many.
    #[must_use]
    pub fn fast_coverage(&self) -> (usize, usize) {
        let (compiled, total, _) = self.runtime.fast_coverage();
        (compiled, total)
    }

    /// Why each function that does not run on the fast path was rejected: each
    /// reason with its number of functions, most frequent first.
    #[must_use]
    pub fn fast_rejections(&self) -> Vec<(&'static str, usize)> {
        let (_, _, rejected) = self.runtime.fast_coverage();
        let mut counts: Vec<(&'static str, usize)> = Vec::new();
        for (_, why) in rejected {
            match counts.iter_mut().find(|(w, _)| *w == why) {
                Some((_, n)) => *n += 1,
                None => counts.push((why, 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        counts
    }

    /// The effects a host may grant: `effect` declarations and inline machine effects,
    /// sorted.
    pub fn effects(&self) -> impl Iterator<Item = &str> {
        self.entries.effects.iter().map(String::as_str)
    }

    /// The top-level functions a host can call, sorted.
    #[must_use]
    pub fn entries(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.entries.functions.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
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

#[cfg(test)]
mod tests {
    use telos_ir::ast;

    use super::*;

    #[test]
    fn unannotated_parameters_take_any_value() {
        let ty = ast::Type { kind: ast::TypeKind::Hole, span: telos_core::Span::new(0, 0) };
        let types = crate::conform::Types::default();
        assert!(conforms(&types, Some(&ty), &HostValue::Unit, "x").is_ok());
    }

    #[test]
    fn unchecked_programs_are_refused() {
        let inferred =
            CheckedProgram::new(ast::Program { decls: Vec::new() }, Completion::Inferred);
        assert!(matches!(Program::from_checked(&inferred), Err(LoadError::Unchecked)));
    }
}
