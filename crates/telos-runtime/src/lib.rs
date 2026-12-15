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
//! - `stack`: the frame stack in segments, one per installation, so a request moves
//!   and `resume` restores a continuation in O(installations), not O(frames).
//! - `handlers`: effects, implementations, `with`, one-shot continuations and host
//!   requests. Installations are delimiter frames on the machine's stack; a request
//!   moves the frames above its handler's delimiter into a one-shot continuation.
//! - `patterns`: `match`, its load-time checks and the matcher handlers share.
//!
//! # Host requests
//!
//! An operation no installation handles reaches the host: [`Run::step`] returns
//! [`Step::Suspended`] with a one-shot [`Token`] and the [`HostRequest`]. The run keeps
//! its frames (nothing stays on the native stack) until the host calls
//! [`Run::complete`] with a checked answer or [`Run::cancel`], which unwinds the run
//! and ends every installation in it. Each token is accepted once; a duplicate, stale
//! or foreign token is rejected.
//!
//! Not here yet: the load-time requirement analysis (`telos-check`) with its
//! capability check before a run starts, and host value conversion (`telos`).

#![forbid(unsafe_code)]

mod builtins;
pub mod codes;
pub mod completion;
mod data;
mod fallible;
mod handlers;
mod heap;
pub mod int;
mod ir;
mod lower;
mod machine;
mod patterns;
mod stack;
pub mod value;

use std::rc::Rc;

use telos_core::{Diagnostic, Phase, TokenTable};
use telos_syntax::ast;

pub use builtins::Builtin;
pub use handlers::HostRequest;
pub use heap::Heap;
pub use int::Int;
pub use machine::{Collection, Limits, Machine};
pub use telos_core::{Token, TokenError};
pub use value::Value;

use completion::{Completions, Insertion};
pub use completion::{RowArg, Rows};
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
    /// An operation reached the host. Answer it with [`Run::complete`] or end the run
    /// with [`Run::cancel`], passing `token`.
    Suspended {
        /// The one-shot handle of this request.
        token: Token,
        /// The operation and its arguments.
        request: HostRequest,
    },
    /// A cancellation ([`Run::cancel`]) unwound the run and its cleanup completed.
    Cancelled,
}

/// What [`Run::cancel`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancel {
    /// The token was consumed and the run unwinds: step it to run its cleanup (which
    /// may make requests) until [`Step::Cancelled`].
    Unwinding,
    /// A release is running (cleanup is masked from cancellation): the request stays
    /// pending under the same token. Once it is answered and the release completes,
    /// the run unwinds as for [`Cancel::Unwinding`].
    Deferred,
}

/// One execution of an entry function. Owns its frames and heap; dropping it frees
/// both, including cycles between closures and scopes.
#[derive(Debug)]
pub struct Run {
    machine: Machine,
    finished: bool,
    /// The pending host request's token; a table so that stale tokens are told apart
    /// from foreign ones.
    tokens: TokenTable<()>,
    pending: Option<Token>,
}

impl Program {
    /// Build the globals of `program`. Fails on a duplicate declaration.
    ///
    /// # Errors
    ///
    /// A runtime [`Diagnostic`] for a duplicate declaration.
    pub fn load(program: &ast::Program) -> Result<Self, Diagnostic> {
        let (code, globals) = lower::load(program, Completions::Inferred, Rows::default())?;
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
        Self::load_elaborated_rows(program, insertions, Rows::default())
    }

    /// As [`Program::load_elaborated`], also passing the checker's decisions about
    /// full computation rows (§5.8.1; see [`Rows`]).
    ///
    /// # Errors
    ///
    /// As [`Program::load`].
    pub fn load_elaborated_rows(
        program: &ast::Program,
        insertions: impl IntoIterator<Item = Insertion>,
        rows: Rows,
    ) -> Result<Self, Diagnostic> {
        let (code, globals) = lower::load(program, Completions::elaborated(insertions), rows)?;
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
        Ok(Run { machine, finished: false, tokens: TokenTable::new(), pending: None })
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
                Step::Cancelled => return Err(host_error("The run was cancelled")),
                Step::Paused => {}
                Step::Suspended { request, .. } => {
                    return Err(host_error(format!(
                        "Unhandled operation {}.{}: the host does not provide {}",
                        request.effect, request.op, request.effect
                    )));
                }
            }
        }
    }
}

fn host_error(message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(Phase::Host, codes::HOST_CALL, message)
}

impl Run {
    /// Take up to `budget` evaluation steps. While a host request is pending this
    /// returns it again without running.
    pub fn step(&mut self, budget: u64) -> Step {
        if self.finished {
            return Step::Failed(host_error("This run has already finished"));
        }
        if let Some(token) = self.pending {
            return match handlers::suspended(&self.machine) {
                Some(request) => Step::Suspended { token, request },
                None => Step::Failed(host_error("Internal error: lost the pending request")),
            };
        }
        match self.machine.run(budget) {
            Ok(Outcome::Paused) => Step::Paused,
            Ok(Outcome::Suspended) => match handlers::suspended(&self.machine) {
                Some(request) => {
                    let token = self.tokens.issue(());
                    self.pending = Some(token);
                    Step::Suspended { token, request }
                }
                None => Step::Failed(host_error("Internal error: suspended without a request")),
            },
            Ok(Outcome::Done(v)) => {
                self.finished = true;
                Step::Done(v)
            }
            Ok(Outcome::Cancelled) => {
                self.finished = true;
                Step::Cancelled
            }
            Err(d) => {
                self.finished = true;
                Step::Failed(d)
            }
        }
    }

    /// The request `token` names, if it is still pending.
    #[must_use]
    pub fn pending(&self, token: Token) -> Option<HostRequest> {
        self.tokens.get(token)?;
        handlers::suspended(&self.machine)
    }

    fn check_token(&mut self, token: Token) -> Result<(), Diagnostic> {
        if self.tokens.get(token).is_some() {
            return Ok(());
        }
        // Not pending, so `take` consumes nothing; it says why.
        match self.tokens.take(token) {
            Ok(()) => Err(host_error("Internal error: token table out of sync")),
            Err(e) => Err(host_error(e.to_string())),
        }
    }

    /// Answer the pending host request (spec §10, "Complete"). The answer is checked
    /// against the operation's declared answer type before the token is consumed, so
    /// a rejected answer leaves the request pending. Continue with [`Run::step`].
    ///
    /// # Errors
    ///
    /// A host [`Diagnostic`] for a token that is not pending (already completed or
    /// cancelled, or never issued by this run) or an ill-typed answer.
    pub fn complete(&mut self, token: Token, answer: Value) -> Result<(), Diagnostic> {
        self.check_token(token)?;
        handlers::check_answer(&self.machine, &answer)?;
        self.tokens.take(token).map_err(|e| host_error(e.to_string()))?;
        self.pending = None;
        handlers::answer(&mut self.machine, answer)
    }

    /// Cancel the run at its pending host request (spec §10, "Cancel"). The suspended
    /// computation unwinds: every installation in it ends and every `bracket` scope in
    /// it releases once, innermost first. Releases are ordinary code: step the run
    /// until [`Step::Cancelled`], answering the requests they make. While a release
    /// runs, cancellation is masked ([`Cancel::Deferred`]).
    ///
    /// # Errors
    ///
    /// A host [`Diagnostic`] for a token that is not pending.
    pub fn cancel(&mut self, token: Token) -> Result<Cancel, Diagnostic> {
        self.check_token(token)?;
        if !handlers::cancel(&mut self.machine) {
            return Ok(Cancel::Deferred);
        }
        self.tokens.take(token).map_err(|e| host_error(e.to_string()))?;
        self.pending = None;
        Ok(Cancel::Unwinding)
    }

    /// End the run at its pending host request with the defect `d`, for a request
    /// the host cannot serve (an ungranted capability). As for any defect, the
    /// suspended computation first unwinds and every open `bracket` scope releases
    /// once, innermost first; this is not masked by a running release. Step the run
    /// until [`Step::Failed`], answering the requests the releases make; `d` stays the
    /// primary outcome and a later defect is a secondary cause.
    ///
    /// # Errors
    ///
    /// A host [`Diagnostic`] for a token that is not pending.
    pub fn fail(&mut self, token: Token, d: Diagnostic) -> Result<(), Diagnostic> {
        self.check_token(token)?;
        self.tokens.take(token).map_err(|e| host_error(e.to_string()))?;
        self.pending = None;
        handlers::fail(&mut self.machine, d);
        Ok(())
    }

    /// Abandon the run without running its cleanup, as a lost worker does (§10.4):
    /// its frames and installations are dropped and no code runs.
    pub fn abandon(&mut self) {
        self.pending = None;
        self.finished = true;
        self.machine.stop();
    }

    /// The secondary causes of the run's exit report so far (§9.1): failures of
    /// releases whose scope was already failing, being left by a transfer, discarded
    /// or cancelled. The primary outcome is the run's result.
    #[must_use]
    pub fn secondary_causes(&self) -> &[Value] {
        &self.machine.causes
    }

    /// The machine, for inspection (frame depth, heap size).
    #[must_use]
    pub fn machine(&self) -> &Machine {
        &self.machine
    }
}
