//! The Telos runtime: values and a stack-safe explicit-frame evaluator, ported from the
//! TypeScript reference (`src/interpreter.ts`, `src/values.ts`).
//!
//! ```
//! use telos_core::Source;
//! use telos_runtime::{Program, Value};
//!
//! let source = Source::new("example", "fn add(a, b) { a + b }\nfn main() { 1 |> add(2) }").unwrap();
//! let program = Program::load(&telos_syntax::parse(&source).unwrap()).unwrap();
//! assert_eq!(program.call("main", vec![]).unwrap().to_string(), "3");
//! ```
//!
//! # Structure
//!
//! - [`value`]: [`Value`] and printing, equality and stack-safe drop.
//! - [`int`]: exact unbounded integers.
//! - `heap`: lexical scopes in a per-run heap with a tracing collector, so closures
//!   capturing their own scope (or each other) form no `Rc` cycles.
//! - `ir`, `lower`: the AST lowered to a node table that frames refer to by index.
//! - `fallible`: when a function wraps its result in `Ok` without a checker (the
//!   reference's run-time rule).
//! - [`completion`]: the checker's completion decisions (spec §8.3.2), applied by
//!   [`Program::load_elaborated`].
//! - `machine`: the control register, frames and the transition loop.
//! - `patterns`: `match`, its load-time checks and the matcher handlers share.
//! - `handlers`: the seam for effects, handlers and machines, filled by later work.
//!   Its constructs fail at run time with [`codes::UNSUPPORTED`] until then.
//!
//! Not here yet: the load-time requirement analysis (`telos-check`), host requests and
//! tokens (with `handlers`), and host value conversion (`telos`).

#![forbid(unsafe_code)]

mod builtins;
pub mod codes;
pub mod completion;
mod fallible;
mod handlers;
mod heap;
pub mod int;
mod ir;
mod lower;
mod machine;
mod patterns;
pub mod value;

use std::rc::Rc;

use telos_core::{Diagnostic, Phase};
use telos_syntax::ast;

pub use builtins::Builtin;
pub use heap::Heap;
pub use int::Int;
pub use machine::{Limits, Machine};
pub use value::Value;

use completion::{Completions, Insertion};
use ir::Code;
use lower::{Global, Globals};
use machine::Outcome;

/// A loaded program: its lowered code and globals (`buildGlobals`). Cheap to clone;
/// runs share it.
#[derive(Clone, Debug)]
pub struct Program {
    code: Rc<Code>,
    globals: Rc<Globals>,
}

/// The result of [`Run::step`].
#[derive(Debug)]
pub enum Step {
    /// The entry returned this value. A function that failed returns `Err(e)`.
    Done(Value),
    /// A defect ended the run (spec §8: not an expected error).
    Failed(Diagnostic),
    /// The step budget ran out; call [`Run::step`] again to continue.
    Paused,
}

/// One execution of an entry function. Owns its frames and heap; dropping it frees
/// both, including cycles between closures and scopes.
#[derive(Debug)]
pub struct Run {
    machine: Machine,
    finished: bool,
}

impl Program {
    /// Build the globals of `program`. Fails on a duplicate declaration.
    ///
    /// # Errors
    ///
    /// A runtime [`Diagnostic`] for a duplicate declaration.
    pub fn load(program: &ast::Program) -> Result<Self, Diagnostic> {
        let (code, globals) = lower::load(program, Completions::Inferred)?;
        Ok(Self { code: Rc::new(code), globals: Rc::new(globals) })
    }

    /// Build the globals of a program the checker accepted, completing its tails with
    /// exactly the checker's `insertions` (spec §8.3.2; see [`completion`]) instead of
    /// the reference's run-time rule.
    ///
    /// # Errors
    ///
    /// As [`Program::load`].
    pub fn load_elaborated(
        program: &ast::Program,
        insertions: impl IntoIterator<Item = Insertion>,
    ) -> Result<Self, Diagnostic> {
        let (code, globals) = lower::load(program, Completions::elaborated(insertions))?;
        Ok(Self { code: Rc::new(code), globals: Rc::new(globals) })
    }

    /// The top-level function `name`, if there is one.
    #[must_use]
    pub fn function(&self, name: &str) -> Option<&value::Closure> {
        match self.globals.get(name) {
            Some(Global::Value(Value::Closure(c))) => Some(c),
            _ => None,
        }
    }

    /// Start `name(args...)` with the default [`Limits`].
    ///
    /// # Errors
    ///
    /// A host [`Diagnostic`] if there is no such function or the argument count is wrong.
    pub fn start(&self, name: &str, args: Vec<Value>) -> Result<Run, Diagnostic> {
        self.start_with(name, args, Limits::default())
    }

    /// Start `name(args...)` with `limits`.
    ///
    /// # Errors
    ///
    /// As [`Program::start`].
    pub fn start_with(
        &self,
        name: &str,
        args: Vec<Value>,
        limits: Limits,
    ) -> Result<Run, Diagnostic> {
        let host = |message: String| Diagnostic::error(Phase::Host, codes::HOST_CALL, message);
        let Some(Global::Value(Value::Closure(entry))) = self.globals.get(name) else {
            return Err(host(format!("No function named {name}")));
        };
        if args.len() != entry.arity() {
            return Err(host(format!(
                "{name} expects {} argument(s), got {}",
                entry.arity(),
                args.len()
            )));
        }
        let mut machine = Machine::new(Rc::clone(&self.code), Rc::clone(&self.globals), limits);
        // The host receives an `error` result as a value, as `apply` does in `call()`.
        machine.apply(Value::Closure(Rc::clone(entry)), args, None, true)?;
        Ok(Run { machine, finished: false })
    }

    /// Run `name(args...)` to completion (`Program.call` of the reference).
    ///
    /// # Errors
    ///
    /// A host diagnostic from [`Program::start`] or the runtime defect that ended the run.
    pub fn call(&self, name: &str, args: Vec<Value>) -> Result<Value, Diagnostic> {
        let mut run = self.start(name, args)?;
        loop {
            match run.step(u64::MAX) {
                Step::Done(v) => return Ok(v),
                Step::Failed(d) => return Err(d),
                Step::Paused => {}
            }
        }
    }
}

impl Run {
    /// Take up to `budget` evaluation steps.
    pub fn step(&mut self, budget: u64) -> Step {
        if self.finished {
            return Step::Failed(Diagnostic::error(
                Phase::Host,
                codes::HOST_CALL,
                "This run has already finished",
            ));
        }
        match self.machine.run(budget) {
            Ok(Outcome::Paused) => Step::Paused,
            Ok(Outcome::Done(v)) => {
                self.finished = true;
                Step::Done(v)
            }
            Err(d) => {
                self.finished = true;
                Step::Failed(d)
            }
        }
    }

    /// The machine, for inspection (frame depth, heap size).
    #[must_use]
    pub fn machine(&self) -> &Machine {
        &self.machine
    }
}
