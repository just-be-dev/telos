//! Executions: stepping, host requests, one-shot tokens, answers and cancellation
//! (spec §10, "Start", "Suspend", "Complete", "Cancel").

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use telos_core::{Diagnostic, Phase};
use telos_runtime::{Cancel, Run, codes};

use crate::conform::conforms;
use crate::error::CallError;
use crate::value::{Declared, HostValue};

/// Distinguishes executions, so a token from one is refused by another.
static EXECUTIONS: AtomicU64 = AtomicU64::new(0);

/// A one-shot handle to a suspended execution's pending request. Completing or
/// cancelling consumes it; any later use, and any use on another execution, is a
/// [`CallError::Host`]. Tokens are process-local, never durable operation IDs (§10.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token {
    execution: u64,
    seq: u64,
}

impl Token {
    /// The token's place in its execution's issue order, from 0: a stable number a
    /// host can name it by ([`Execution::token`] gives the token back).
    #[must_use]
    pub fn index(self) -> u64 {
        self.seq
    }
}

/// An operation that reached the host (`HostRequest` of the reference).
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// The effect, e.g. `Approval`.
    pub effect: String,
    /// The operation, e.g. `Wait`.
    pub op: String,
    /// The arguments, converted exactly; values that hold code (closures, handlers)
    /// come out as [`HostValue::Opaque`].
    pub args: Vec<HostValue>,
}

/// A pending request and the token that answers it.
#[derive(Clone, Debug, PartialEq)]
pub struct Suspension {
    /// The one-shot token: pass it to [`Execution::resume`], [`Execution::complete`]
    /// or [`Execution::cancel`].
    pub token: Token,
    /// What the execution asks of the host.
    pub request: Request,
}

/// One of several requests outstanding at once ([`Execution::outstanding`]): once
/// an execution forks tasks (§9), each task may wait on the host, and the host may
/// answer them in any order (provisional host protocol for the reference scheduler,
/// §9.3).
#[derive(Clone, Debug, PartialEq)]
pub struct Outstanding {
    /// The requesting task's path: `0` is the entry's task, `0.1` the second child
    /// it forked. Deterministic, so it identifies the task across re-executions.
    pub task: String,
    /// The request and its token.
    pub suspension: Suspension,
}

/// What an [`Execution`] did in one [`Execution::step`].
#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    /// The entry returned this value (an `Err` for an entry that failed).
    Done(HostValue),
    /// The budget ran out; step again to continue.
    Paused,
    /// The execution waits on the host. Stepping again returns the same suspension
    /// until it is completed or cancelled.
    Suspended(Suspension),
    /// The execution was cancelled ([`Execution::cancel`]) and its cleanup completed.
    Cancelled,
}

/// Where an execution stands after [`Execution::run`] or [`Execution::resume`].
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// The entry returned this value (an `Err` for an entry that failed).
    Done(HostValue),
    /// The execution waits on the host. After [`Execution::cancel`] this is a request
    /// made by cleanup (a release), or the masked request the cancellation waits for.
    Suspended(Suspension),
    /// The execution was cancelled and its cleanup completed.
    Cancelled,
}

/// An execution of an entry: heap data the host drives with [`Execution::step`] (or
/// [`Execution::run`]), answering each [`Suspension`] once with
/// [`Execution::resume`] or ending the execution with [`Execution::cancel`].
#[derive(Debug)]
pub struct Execution {
    run: Run,
    id: u64,
    declared: Rc<Declared>,
    granted: BTreeSet<String>,
    /// The pending requests, in issue order: façade token and the runtime's. At most
    /// one until the execution forks tasks.
    pending: Vec<(Token, telos_core::Token)>,
    /// Requests the runtime withdrew (their task was cancelled), not yet taken by
    /// the host.
    withdrawn: Vec<Outstanding>,
    /// Every token the runtime withdrew, to say how a reused one was consumed.
    retired: Vec<Token>,
    /// Tokens issued so far; a token below this was consumed.
    issued: u64,
    /// The token that cancelled this execution, to say how a reused token was consumed.
    cancelled: Option<Token>,
    ended: bool,
}

impl Execution {
    pub(crate) fn new(run: Run, declared: Rc<Declared>, capabilities: &[&str]) -> Self {
        Self {
            run,
            id: EXECUTIONS.fetch_add(1, Ordering::Relaxed),
            declared,
            granted: capabilities.iter().map(|c| (*c).to_owned()).collect(),
            pending: Vec::new(),
            withdrawn: Vec::new(),
            retired: Vec::new(),
            issued: 0,
            cancelled: None,
            ended: false,
        }
    }

    /// Take up to `budget` evaluation steps. While a request is pending this returns
    /// it again without running.
    ///
    /// # Errors
    ///
    /// [`CallError::Failed`] for a defect; [`CallError::Unsupported`] when the run
    /// reaches a construct this runtime does not implement; [`CallError::Host`] for an
    /// operation of an effect the host did not grant (the execution ends: it unwinds
    /// as for a defect, and the requests its releases make are returned first) or a
    /// step after the execution ended.
    pub fn step(&mut self, budget: u64) -> Result<Progress, CallError> {
        if self.ended {
            return Err(host("This execution has already finished".to_owned()));
        }
        loop {
            let step = self.run.step(budget);
            self.sync_withdrawn();
            return match step {
                telos_runtime::Step::Done(v) => {
                    self.ended = true;
                    Ok(Progress::Done(HostValue::from_runtime(&v)))
                }
                telos_runtime::Step::Paused => Ok(Progress::Paused),
                telos_runtime::Step::Cancelled => {
                    self.ended = true;
                    Ok(Progress::Cancelled)
                }
                telos_runtime::Step::Failed(d) => {
                    self.ended = true;
                    self.pending.clear();
                    Err(classify(d))
                }
                telos_runtime::Step::Suspended { token: inner, request } => {
                    if self.sync(inner)? {
                        // An ungranted request ended the run as a defect: its cleanup
                        // runs now.
                        continue;
                    }
                    let token = self
                        .pending
                        .iter()
                        .find(|(_, i)| *i == inner)
                        .map(|(t, _)| *t)
                        .ok_or_else(|| host("Internal error: lost a pending request".to_owned()))?;
                    Ok(Progress::Suspended(Suspension { token, request: convert(&request) }))
                }
            };
        }
    }

    /// Issue façade tokens for the runtime's new requests (refusing ungranted ones)
    /// and retire withdrawn ones.
    fn sync_withdrawn(&mut self) {
        for w in self.run.take_withdrawn() {
            let token = match self.pending.iter().position(|(_, x)| *x == w.token) {
                Some(i) => self.pending.remove(i).0,
                // Issued and withdrawn within one step: the host learns of it now.
                None => {
                    let token = Token { execution: self.id, seq: self.issued };
                    self.issued += 1;
                    token
                }
            };
            self.retired.push(token);
            self.withdrawn.push(Outstanding {
                task: w.task.to_string(),
                suspension: Suspension { token, request: convert(&w.request) },
            });
        }
    }

    /// Issue façade tokens for the runtime's new requests. `true`: one of them was
    /// ungranted, so the run now fails with a defect (as the reference's `Execution`:
    /// its open scopes release first, and their requests are returned like any
    /// other) and must be stepped again.
    fn sync(&mut self, first: telos_core::Token) -> Result<bool, CallError> {
        let mut new: Vec<(telos_core::Token, telos_runtime::HostRequest)> =
            self.run.requests().into_iter().map(|r| (r.token, r.request)).collect();
        if new.is_empty()
            && let Some(request) = self.run.pending(first)
        {
            new.push((first, request));
        }
        for (inner, request) in new {
            if self.pending.iter().any(|(_, x)| *x == inner) {
                continue;
            }
            if !self.granted.contains(request.effect.as_ref()) {
                let d = Diagnostic::error(
                    Phase::Host,
                    codes::HOST_CALL,
                    format!(
                        "Unhandled operation {}.{}: the host does not provide {}",
                        request.effect, request.op, request.effect
                    ),
                );
                self.run.fail(inner, d).map_err(classify)?;
                return Ok(true);
            }
            let token = Token { execution: self.id, seq: self.issued };
            self.issued += 1;
            self.pending.push((token, inner));
        }
        Ok(false)
    }

    /// Every request the execution waits on, in issue order. Before the execution
    /// forks this is at most the one [`Execution::pending`] reports; with tasks
    /// (§9), several tasks may wait at once: answer any of them with
    /// [`Execution::complete`] and step again (provisional, §9.3).
    #[must_use]
    pub fn outstanding(&self) -> Vec<Outstanding> {
        let requests = self.run.requests();
        self.pending
            .iter()
            .filter_map(|(token, inner)| {
                let r = requests.iter().find(|r| r.token == *inner)?;
                Some(Outstanding {
                    task: r.task.to_string(),
                    suspension: Suspension { token: *token, request: convert(&r.request) },
                })
            })
            .collect()
    }

    /// Take the requests the runtime withdrew since the last call, in order: their
    /// task was cancelled (a sibling failed, §9 rule 4, or the execution was
    /// cancelled), so the host must stop serving them. Their tokens are consumed.
    /// This includes requests issued and withdrawn within one step, which
    /// [`Execution::outstanding`] never listed (they were dispatched when their task
    /// parked).
    pub fn take_withdrawn(&mut self) -> Vec<Outstanding> {
        std::mem::take(&mut self.withdrawn)
    }

    /// The token this execution issued `index`-th ([`Token::index`]), for a host that
    /// names tokens by number. Any index gives a token; using one never issued, or
    /// already consumed, is refused as usual.
    #[must_use]
    pub fn token(&self, index: u64) -> Token {
        Token { execution: self.id, seq: index }
    }

    /// How many heap collections this execution ran (see [`crate::Collection`]); for
    /// host tests of collection independence.
    #[must_use]
    pub fn collections(&self) -> u64 {
        self.run.machine().heap().collections()
    }

    /// Step until the execution ends or waits on the host.
    ///
    /// # Errors
    ///
    /// As [`Execution::step`].
    pub fn run(&mut self) -> Result<State, CallError> {
        loop {
            match self.step(u64::MAX)? {
                Progress::Done(v) => return Ok(State::Done(v)),
                Progress::Suspended(s) => return Ok(State::Suspended(s)),
                Progress::Cancelled => return Ok(State::Cancelled),
                Progress::Paused => {}
            }
        }
    }

    /// Step until the execution ends; a host request is an error.
    ///
    /// # Errors
    ///
    /// As [`Execution::step`], and [`CallError::Host`] if the execution suspends (it
    /// stays suspended).
    pub fn finish(&mut self) -> Result<HostValue, CallError> {
        match self.run()? {
            State::Done(v) => Ok(v),
            State::Cancelled => Err(host("The execution was cancelled".to_owned())),
            State::Suspended(s) => Err(host(format!(
                "The execution waits on {}.{}; resume or cancel it",
                s.request.effect, s.request.op
            ))),
        }
    }

    /// The pending request, if the execution is suspended.
    #[must_use]
    pub fn pending(&self) -> Option<Suspension> {
        let &(token, inner) = self.pending.first()?;
        let request = self.run.pending(inner)?;
        Some(Suspension { token, request: convert(&request) })
    }

    /// Answer the request `token` was issued for (spec §10, "Complete"), without
    /// running. The answer is converted exactly and checked against the operation's
    /// declared answer type before the token is consumed, so a refused answer leaves
    /// the request pending.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] for a token that is not pending (already resumed or
    /// cancelled, or from another execution) or an answer that does not fit.
    pub fn complete(&mut self, token: Token, answer: &HostValue) -> Result<(), CallError> {
        let inner = self.take_check(token)?;
        let value = answer.to_runtime(&self.declared).map_err(|r| host(r.0))?;
        if let Some(request) = self.run.pending(inner)
            && let Some(ty) =
                self.declared.types.answer(request.effect.as_ref(), request.op.as_ref())
        {
            let what = format!("answer to {}.{}", request.effect, request.op);
            conforms(&self.declared.types, ty, answer, &what).map_err(|r| host(r.0))?;
        }
        self.run.complete(inner, value).map_err(classify)?;
        self.pending.retain(|(t, _)| *t != token);
        // An answer that settles a choice (§9.5) withdraws its other alternatives.
        self.sync_withdrawn();
        Ok(())
    }

    /// Answer several requests in one scheduler check (spec §9.5.2 rule 2,
    /// provisional): use it for alternatives that became ready at the same time,
    /// such as a timer and a message the host observed together. Among answers to
    /// leaves of the same `Wait` choice, the first in depth-first list order wins and
    /// the others are withdrawn with their siblings ([`Execution::take_withdrawn`]);
    /// answers to different requests are all delivered. Every entry is checked
    /// before anything is delivered, so a refused batch leaves every request
    /// pending. Returns the tokens whose answers were delivered.
    ///
    /// # Errors
    ///
    /// As [`Execution::complete`], for any entry, or a token given twice.
    pub fn complete_together(
        &mut self,
        answers: &[(Token, HostValue)],
    ) -> Result<Vec<Token>, CallError> {
        let mut inner = Vec::with_capacity(answers.len());
        for (token, answer) in answers {
            let id = self.take_check(*token)?;
            let value = answer.to_runtime(&self.declared).map_err(|r| host(r.0))?;
            if let Some(request) = self.run.pending(id)
                && let Some(ty) =
                    self.declared.types.answer(request.effect.as_ref(), request.op.as_ref())
            {
                let what = format!("answer to {}.{}", request.effect, request.op);
                conforms(&self.declared.types, ty, answer, &what).map_err(|r| host(r.0))?;
            }
            inner.push((id, value));
        }
        let delivered = self.run.complete_together(inner).map_err(classify)?;
        let mut out = Vec::with_capacity(delivered.len());
        for d in delivered {
            if let Some(i) = self.pending.iter().position(|(_, x)| *x == d) {
                out.push(self.pending.remove(i).0);
            }
        }
        self.sync_withdrawn();
        Ok(out)
    }

    /// [`Execution::complete`], then [`Execution::run`].
    ///
    /// # Errors
    ///
    /// As [`Execution::complete`] and [`Execution::step`].
    pub fn resume(&mut self, token: Token, answer: &HostValue) -> Result<State, CallError> {
        self.complete(token, answer)?;
        self.run()
    }

    /// Cancel the execution at the request `token` was issued for (spec §10,
    /// "Cancel"), then run its cleanup: the suspended computation unwinds, every
    /// installation in it ends and every `bracket` scope in it releases once,
    /// innermost first. Returns [`State::Cancelled`] once that completes, or the
    /// request cleanup waits on: answer it with [`Execution::resume`] as usual. If a
    /// release is running, cancellation is masked: the same request (same token)
    /// stays pending and the run unwinds once the release completes.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] for a token that is not pending; as [`Execution::step`]
    /// for a defect in cleanup.
    pub fn cancel(&mut self, token: Token) -> Result<State, CallError> {
        self.begin_cancel(token)?;
        self.run()
    }

    /// Cancel the execution at the request `token` was issued for without stepping
    /// it, for a host that steps with a budget (as [`Execution::complete`] is to
    /// [`Execution::resume`]): step it until [`Progress::Cancelled`], answering the
    /// requests its releases make. [`Cancel::Deferred`] when a release is running:
    /// the same request (same token) stays pending until it is answered.
    ///
    /// # Errors
    ///
    /// [`CallError::Host`] for a token that is not pending.
    pub fn begin_cancel(&mut self, token: Token) -> Result<Cancel, CallError> {
        let inner = self.take_check(token)?;
        let cancel = self.run.cancel(inner).map_err(classify)?;
        if cancel == Cancel::Unwinding {
            self.pending.retain(|(t, _)| *t != token);
            self.cancelled = Some(token);
        }
        Ok(cancel)
    }

    /// Whether the execution ended: it returned, failed, was cancelled and its
    /// cleanup completed, or was abandoned. An execution dropped before it ended
    /// skips the releases of its open `bracket` scopes, as [`Execution::abandon`].
    #[must_use]
    pub fn is_ended(&self) -> bool {
        self.ended
    }

    /// Abandon the execution without running cleanup, as a lost worker does (§10.4).
    pub fn abandon(&mut self) {
        self.pending.clear();
        self.ended = true;
        self.run.abandon();
    }

    /// The secondary causes of the exit report so far (§9.1): failures of releases
    /// whose scope was already failing, left by a transfer, discarded or cancelled.
    #[must_use]
    pub fn secondary_causes(&self) -> Vec<HostValue> {
        self.run.secondary_causes().iter().map(HostValue::from_runtime).collect()
    }

    /// The runtime token of `token` if it is pending; otherwise why not.
    fn take_check(&self, token: Token) -> Result<telos_core::Token, CallError> {
        if token.execution != self.id {
            return Err(host("This token belongs to another execution".to_owned()));
        }
        if let Some(&(_, inner)) = self.pending.iter().find(|(t, _)| *t == token) {
            return Ok(inner);
        }
        match () {
            () if token.seq < self.issued => {
                let how = if self.cancelled == Some(token) {
                    "cancelled"
                } else if self.retired.contains(&token) {
                    "withdrawn by the runtime"
                } else {
                    "resumed"
                };
                Err(host(format!("This suspension token was already {how}; a token is one-shot")))
            }
            _ => Err(host("This token was not issued by this execution".to_owned())),
        }
    }
}

fn convert(request: &telos_runtime::HostRequest) -> Request {
    Request {
        effect: request.effect.to_string(),
        op: request.op.to_string(),
        args: request.args.iter().map(HostValue::from_runtime).collect(),
    }
}

pub(crate) fn host(message: String) -> CallError {
    CallError::Host(Diagnostic::error(Phase::Host, codes::HOST_CALL, message))
}

pub(crate) fn classify(d: Diagnostic) -> CallError {
    if d.code == codes::UNSUPPORTED {
        CallError::Unsupported(d)
    } else if d.phase == Phase::Host {
        CallError::Host(d)
    } else {
        CallError::Failed(d)
    }
}
