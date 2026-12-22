//! The Telos runtime: values and a stack-safe explicit-frame evaluator, ported from the
//! TypeScript reference (`src/interpreter.ts`, `src/values.ts`).
//!
//! It runs a [`CheckedProgram`] (`telos-ir`) and depends on neither the parser nor
//! the checker: the compile side (`telos-syntax`, `telos-check`) produces the
//! program, here through the checker's load gate.
//!
//! ```
//! use telos_check::{LoadPolicy, load};
//! use telos_core::Source;
//! use telos_runtime::Program;
//!
//! let source = Source::new("example", "fn add(a, b) { a + b }\nfn main() { 1 |> add(2) }").unwrap();
//! let (checked, _report) = load(&source, LoadPolicy::RequireVerified).unwrap().into_checked();
//! let program = Program::load_checked(&checked).unwrap();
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
//! - [`completion`]: applying the checker's completion decisions (spec §8.3.2).
//! - `machine`: the control register, frames and the transition loop.
//! - `stack`: the frame stack in segments, one per installation, so a request moves
//!   and `resume` restores a continuation in O(installations), not O(frames).
//! - `handlers`: effects, implementations, `given`, one-shot continuations and host
//!   requests. Installations are delimiter frames on the machine's stack; a request
//!   moves the frames above its handler's delimiter into a one-shot continuation.
//! - `patterns`: `match`, its load-time checks and the matcher handlers share.
//! - [`scheduler`]: deterministic task scheduling primitives (spec §9.3–§9.5): the
//!   ready queue, task paths, scopes and cancellation, decisions and mailboxes. Generic
//!   over the per-task fiber; not yet wired to the evaluator.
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
//! Not here: the requirement analysis and capability check before a run starts, and
//! host value conversion (the `telos` crate, from the requirement rows a
//! [`CheckedProgram`] records).

#![forbid(unsafe_code)]

mod actors;
mod builtins;
pub mod codes;
pub mod completion;
mod data;
mod fallible;
mod fast;
mod fixed;
mod handlers;
mod heap;
pub mod int;
mod ir;
mod lists;
mod lower;
mod machine;
mod patterns;
pub mod scheduler;
mod stack;
mod tasks;
pub mod value;
mod views;
mod wait;

use std::rc::Rc;

use telos_core::{Diagnostic, Phase, TokenTable};
use telos_ir::ast;

pub use telos_ir::{CheckedProgram, Completion};

pub use builtins::Builtin;
/// Counters of what leaves the register VM, for measurement.
pub use fast::stats as fast_stats;
pub use handlers::HostRequest;
pub use heap::Heap;
pub use int::Int;
pub use machine::{Collection, Limits, Machine};
pub use scheduler::TaskPath;
pub use tasks::TaskRequest;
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
    /// The functions compiled for the fast path ([`fast`]).
    fast: Rc<fast::Table>,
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
    /// Once the run forked (§9): the outstanding requests of its tasks by token, in
    /// issue order, with the scheduler's request id.
    outstanding: Vec<(Token, u64)>,
    /// Requests the runtime withdrew (it cancelled their task), not yet taken by the
    /// host.
    withdrawn: Vec<Outstanding>,
    /// The task and request of each outstanding request, by scheduler id.
    issued: Vec<(u64, TaskPath, HostRequest)>,
    /// Every request issued since the host last looked ([`Run::take_issued`]), in
    /// issue order, withdrawn ones included.
    fresh: Vec<Outstanding>,
}

/// One outstanding host request of a run with tasks ([`Run::requests`]).
#[derive(Debug, Clone)]
pub struct Outstanding {
    /// The one-shot handle of this request.
    pub token: Token,
    /// The requesting task's path (`0` is the entry's task, `0.1` its first child).
    pub task: TaskPath,
    /// The operation and its arguments.
    pub request: HostRequest,
}

impl Program {
    fn new(code: Code, globals: Globals) -> Self {
        let fast = Rc::new(fast::compile(&code, &globals));
        Self { code: Rc::new(code), globals: Rc::new(globals), fast }
    }

    /// The same program run by the reference tree walker alone, without the fast
    /// path (for differential testing and measurement).
    #[must_use]
    pub fn reference(&self) -> Self {
        Self { fast: Rc::new(fast::Table::default()), ..self.clone() }
    }

    /// The same program with its fast path compiled without the bytecode optimizer
    /// (for differential testing and measurement).
    #[must_use]
    pub fn unoptimized(&self) -> Self {
        Self { fast: Rc::new(fast::compile_with(&self.code, &self.globals, false)), ..self.clone() }
    }

    /// How many functions run on the fast path, of how many, and why each other one
    /// does not.
    #[must_use]
    pub fn fast_coverage(&self) -> (usize, usize, Vec<(u32, &'static str)>) {
        let (compiled, total, rejected) = self.fast.coverage();
        (compiled, total, rejected.to_vec())
    }
    /// Load a checked program: lower its tree and build its globals, completing
    /// tails as its [`Completion`] says and passing row evidence as its rows say.
    ///
    /// # Errors
    ///
    /// A runtime [`Diagnostic`] for what the runtime refuses to load: a duplicate
    /// declaration, an unsupported form or a pattern its load-time checks reject.
    pub fn load_checked(program: &CheckedProgram) -> Result<Self, Diagnostic> {
        let completions = Completions::of(program.completion());
        let (code, globals) = lower::load(
            program.program(),
            completions,
            program.rows().clone(),
            program.widths().clone(),
        )?;
        Ok(Self::new(code, globals))
    }

    /// Build the globals of a program the checker accepted, completing its tails with
    /// exactly the checker's `insertions` (spec §8.3.2; see [`completion`]) instead of
    /// the reference's run-time rule.
    ///
    /// # Errors
    ///
    /// As [`Program::load_checked`].
    pub fn load_elaborated(
        program: &ast::Program,
        insertions: impl IntoIterator<Item = Insertion>,
    ) -> Result<Self, Diagnostic> {
        Self::load_elaborated_rows(program, insertions, Rows::default())
    }

    /// As [`Program::load_elaborated`], also passing the checker's decisions about
    /// full computation rows (§5.8.1; see [`Rows`]). Fixed-width integer types (§2.3.9)
    /// are known only to [`Program::load_checked`].
    ///
    /// # Errors
    ///
    /// As [`Program::load_checked`].
    pub fn load_elaborated_rows(
        program: &ast::Program,
        insertions: impl IntoIterator<Item = Insertion>,
        rows: Rows,
    ) -> Result<Self, Diagnostic> {
        let (code, globals) = lower::load(
            program,
            Completions::elaborated(insertions),
            rows,
            telos_ir::Widths::new(),
        )?;
        Ok(Self::new(code, globals))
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
        let mut machine = Machine::new(
            Rc::clone(&self.code),
            Rc::clone(&self.globals),
            Rc::clone(&self.fast),
            limits,
        );
        // The host receives an `error` result as a value, as `apply` does in `call()`.
        machine.apply(Value::Closure(Rc::clone(entry)), args, None, true)?;
        Ok(Run {
            machine,
            finished: false,
            tokens: TokenTable::new(),
            pending: None,
            outstanding: Vec::new(),
            withdrawn: Vec::new(),
            issued: Vec::new(),
            fresh: Vec::new(),
        })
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
        if let Some(token) = self.pending
            && self.machine.tasks.is_none()
        {
            return match handlers::suspended(&self.machine) {
                Some(request) => Step::Suspended { token, request },
                None => Step::Failed(host_error("Internal error: lost the pending request")),
            };
        }
        // As `Machine::run`, but the tasks' last requests and withdrawals are taken
        // before a finished run drops its tasks.
        let outcome = self.machine.run(budget);
        if self.machine.tasks.is_some() {
            self.sync_tasks();
        }
        if !matches!(outcome, Ok(Outcome::Paused | Outcome::Suspended)) {
            self.machine.stop();
        }
        match outcome {
            Ok(Outcome::Paused) => Step::Paused,
            Ok(Outcome::Suspended) if self.machine.tasks.is_some() => {
                match self.requests().into_iter().next() {
                    Some(r) => Step::Suspended { token: r.token, request: r.request },
                    None => Step::Failed(host_error("Internal error: suspended without a request")),
                }
            }
            Ok(Outcome::Suspended) => match handlers::suspended(&self.machine) {
                Some(request) => {
                    let token = self.tokens.issue(());
                    self.pending = Some(token);
                    self.fresh.push(Outstanding {
                        token,
                        task: TaskPath::root(),
                        request: request.clone(),
                    });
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
        if self.machine.tasks.is_some() {
            return self.requests().into_iter().find(|r| r.token == token).map(|r| r.request);
        }
        handlers::suspended(&self.machine)
    }

    /// Every outstanding host request, in issue order. A run without tasks has at
    /// most one, the one [`Step::Suspended`] reports; once it forked (§9), several
    /// tasks may wait on the host at once, and answering any one of them lets its
    /// task continue at the next [`Run::step`] (provisional host protocol for the
    /// reference scheduler, §9.3).
    #[must_use]
    pub fn requests(&self) -> Vec<Outstanding> {
        if self.machine.tasks.is_none() {
            return match (self.pending, handlers::suspended(&self.machine)) {
                (Some(token), Some(request)) => {
                    vec![Outstanding { token, task: TaskPath::root(), request }]
                }
                _ => Vec::new(),
            };
        }
        self.outstanding
            .iter()
            .filter_map(|&(token, id)| {
                let (_, task, request) = self.issued.iter().find(|(x, _, _)| *x == id)?;
                Some(Outstanding { token, task: task.clone(), request: request.clone() })
            })
            .collect()
    }

    /// Take the requests the runtime withdrew since the last call, with their
    /// (consumed) tokens: their task was cancelled (a sibling failed, §9 rule 4, or
    /// the run is cancelled), so the host must stop serving them. This includes
    /// requests issued and withdrawn within one [`Run::step`], which
    /// [`Run::requests`] never listed.
    pub fn take_withdrawn(&mut self) -> Vec<Outstanding> {
        std::mem::take(&mut self.withdrawn)
    }

    /// Take every request issued since the last call, in issue order, with its token
    /// and task path: before the run forks at most one, the one [`Step::Suspended`]
    /// reported; with tasks, every request a task made, including those the runtime
    /// withdrew within the same step (they also appear in [`Run::take_withdrawn`]).
    /// A durable host journals requests from this list, so its order is the issue
    /// order replay reproduces.
    pub fn take_issued(&mut self) -> Vec<Outstanding> {
        std::mem::take(&mut self.fresh)
    }

    /// Issue tokens for new task requests and retire withdrawn ones.
    fn sync_tasks(&mut self) {
        let Some(t) = self.machine.tasks.as_deref_mut() else { return };
        for r in std::mem::take(&mut t.issued) {
            let token = self.tokens.issue(());
            self.outstanding.push((token, r.id));
            self.fresh.push(Outstanding {
                token,
                task: r.path.clone(),
                request: r.request.clone(),
            });
            self.issued.push((r.id, r.path, r.request));
        }
        for id in std::mem::take(&mut t.withdrawn) {
            if let Some(i) = self.outstanding.iter().position(|&(_, x)| x == id) {
                let (token, _) = self.outstanding.remove(i);
                let _ = self.tokens.take(token);
                if let Some(j) = self.issued.iter().position(|(x, _, _)| *x == id) {
                    let (_, task, request) = self.issued.remove(j);
                    self.withdrawn.push(Outstanding { token, task, request });
                }
            }
        }
    }

    fn forget(&mut self, token: Token) {
        if let Some(i) = self.outstanding.iter().position(|&(t, _)| t == token) {
            let (_, id) = self.outstanding.remove(i);
            self.issued.retain(|(x, _, _)| *x != id);
        }
    }

    fn task_request(&self, token: Token) -> Option<u64> {
        self.outstanding.iter().find(|(t, _)| *t == token).map(|&(_, id)| id)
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
        if let Some(id) = self.task_request(token) {
            tasks::check_answer(&self.machine, id, &answer)?;
            self.tokens.take(token).map_err(|e| host_error(e.to_string()))?;
            self.forget(token);
            tasks::answer(&mut self.machine, id, answer)?;
            // The decision's other alternatives lose now: retire their tokens.
            self.sync_tasks();
            return Ok(());
        }
        handlers::check_answer(&self.machine, &answer)?;
        self.tokens.take(token).map_err(|e| host_error(e.to_string()))?;
        self.pending = None;
        handlers::answer(&mut self.machine, answer)
    }

    /// Deliver several answers in one scheduler check (spec §9.5.2 rule 2,
    /// provisional): alternatives enabled together. Among answers to leaves of the
    /// same `Wait` decision, the first in depth-first list order wins and the others
    /// are withdrawn with their siblings (see [`Run::take_withdrawn`]); answers to
    /// different decisions are all delivered, in the given order. Every token and
    /// answer is checked first, so a refused batch changes nothing. Returns the
    /// tokens whose answers were delivered.
    ///
    /// # Errors
    ///
    /// As [`Run::complete`], for any entry, or a token given twice.
    pub fn complete_together(
        &mut self,
        answers: Vec<(Token, Value)>,
    ) -> Result<Vec<Token>, Diagnostic> {
        for (i, (token, answer)) in answers.iter().enumerate() {
            if answers[..i].iter().any(|(t, _)| t == token) {
                return Err(host_error("A token appears twice in one delivery"));
            }
            self.check_token(*token)?;
            match self.task_request(*token) {
                Some(id) => tasks::check_answer(&self.machine, id, answer)?,
                None => handlers::check_answer(&self.machine, answer)?,
            }
        }
        // The winner of each decision: the lowest depth-first position delivered.
        let decisions: Vec<Option<(scheduler::WaitKey, u32)>> = answers
            .iter()
            .map(|(t, _)| self.task_request(*t).and_then(|id| tasks::decision(&self.machine, id)))
            .collect();
        let mut delivered = Vec::new();
        for (i, (token, answer)) in answers.into_iter().enumerate() {
            let wins = match decisions[i] {
                Some((key, branch)) => {
                    !decisions.iter().any(|d| matches!(d, Some((k, b)) if *k == key && *b < branch))
                }
                None => true,
            };
            if wins {
                self.complete(token, answer)?;
                delivered.push(token);
            }
        }
        Ok(delivered)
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
        if let Some(id) = self.task_request(token) {
            if !tasks::cancel(&mut self.machine, id)? {
                return Ok(Cancel::Deferred);
            }
            // The whole run unwinds; every other task's request is withdrawn as its
            // task unwinds.
            self.tokens.take(token).map_err(|e| host_error(e.to_string()))?;
            self.forget(token);
            return Ok(Cancel::Unwinding);
        }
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
        if let Some(id) = self.task_request(token) {
            // With tasks the run is cancelled from the root first, so every task's
            // cleanup runs; then it fails with `d`.
            self.tokens.take(token).map_err(|e| host_error(e.to_string()))?;
            self.forget(token);
            return tasks::fail_request(&mut self.machine, id, d);
        }
        self.tokens.take(token).map_err(|e| host_error(e.to_string()))?;
        self.pending = None;
        handlers::fail(&mut self.machine, d);
        Ok(())
    }

    /// Abandon the run without running its cleanup, as a lost worker does (§10.4):
    /// its frames and installations are dropped and no code runs.
    pub fn abandon(&mut self) {
        self.pending = None;
        self.fresh.clear();
        self.outstanding.clear();
        self.issued.clear();
        self.finished = true;
        self.machine.stop();
    }

    /// Whether the run has forked (§9): its requests carry task paths, and several
    /// may be outstanding at once.
    #[must_use]
    pub fn forked(&self) -> bool {
        self.machine.tasks.is_some()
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
