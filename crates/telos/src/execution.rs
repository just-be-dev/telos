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
    /// The pending request: its façade token and the runtime's.
    pending: Option<(Token, telos_core::Token)>,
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
            pending: None,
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
            return match self.run.step(budget) {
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
                    Err(classify(d))
                }
                telos_runtime::Step::Suspended { token: inner, request } => {
                    let request = Request {
                        effect: request.effect.to_string(),
                        op: request.op.to_string(),
                        args: request.args.iter().map(HostValue::from_runtime).collect(),
                    };
                    if !self.granted.contains(&request.effect) {
                        // As the reference's `Execution`: an ungranted operation ends the run,
                        // as a defect, so its open scopes release first (their requests are
                        // returned like any other) and the run then fails with this.
                        let d = Diagnostic::error(
                            Phase::Host,
                            codes::HOST_CALL,
                            format!(
                                "Unhandled operation {}.{}: the host does not provide {}",
                                request.effect, request.op, request.effect
                            ),
                        );
                        self.run.fail(inner, d).map_err(classify)?;
                        continue;
                    }
                    let token = match self.pending {
                        Some((token, _)) => token,
                        None => {
                            let token = Token { execution: self.id, seq: self.issued };
                            self.issued += 1;
                            self.pending = Some((token, inner));
                            token
                        }
                    };
                    Ok(Progress::Suspended(Suspension { token, request }))
                }
            };
        }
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
        let (token, inner) = self.pending?;
        let request = self.run.pending(inner)?;
        Some(Suspension {
            token,
            request: Request {
                effect: request.effect.to_string(),
                op: request.op.to_string(),
                args: request.args.iter().map(HostValue::from_runtime).collect(),
            },
        })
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
        self.pending = None;
        Ok(())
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
            self.pending = None;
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
        self.pending = None;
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
        match self.pending {
            Some((pending, inner)) if pending == token => Ok(inner),
            _ if token.seq < self.issued => {
                let how = if self.cancelled == Some(token) { "cancelled" } else { "resumed" };
                Err(host(format!("This suspension token was already {how}; a token is one-shot")))
            }
            _ => Err(host("This token was not issued by this execution".to_owned())),
        }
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
