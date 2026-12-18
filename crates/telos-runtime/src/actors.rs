//! Scoped actors (spec §9.4; provisional API): `actor(implementation, f)`.
//!
//! `actor(counter(0), fn() { ... })` forks an **owner** task into a private scope of
//! the installing task. The owner installs the implementation (its setup runs once,
//! on the owner) and runs a service loop under it. Once the installation is ready,
//! the installing task runs `f` with a **forwarding capability** innermost in its
//! handler context: a request it (or a task forked inside `f`) routes there is
//! submitted to the owner's mailbox and the caller parks until the reply.
//!
//! - **Serialization.** The loop accepts one call at a time, in submission order,
//!   and runs its clause to completion (including while the clause waits) before it
//!   accepts the next. The clause runs on the owner, in the installer's handler
//!   context; its answer, `Err` layers included, is the reply.
//! - **Result.** `actor(i, f)` gives `f`'s value, as `f() with i` would. A setup
//!   failure skips `f` and fails the call the way a failing `given` setup does; an
//!   owner defect ends the run.
//! - **Cancellation.** A call cancelled before acceptance is withdrawn; after
//!   acceptance the owner finishes it and the reply is dropped (§9.4.2).
//! - **Shutdown.** When `f` returns, the capability is deactivated, admission stops
//!   and the loop gets a stop signal after the calls already queued; the wrapper
//!   then waits for the owner (its cleanup runs there). Leaving `f` early (a
//!   transfer or cancellation) cancels the owner instead and waits for it. Failures
//!   of the owner after it was ready are secondary causes of the exit report.
//!
//! Not modelled: the owner-to-owner wait-cycle check (§9.4.2 liveness), and
//! transfer checks for arguments and replies beyond the shared heap.

use std::rc::Rc;

use telos_core::{Diagnostic, Span};

use crate::builtins::{BuiltinFrame, Next};
use crate::codes;
use crate::handlers::{self, Installation};
use crate::heap::Tracer;
use crate::machine::{Frame, Machine, Transfer, defect};
use crate::scheduler::{
    Close, Coordinated, Exit, MailboxId, Misuse, Resume, ScopeId, TaskId, WaitKey,
};
use crate::stack::Stack;
use crate::tasks::{self, Fiber, misuse, park_registers};
use crate::value::Value;

/// The mailboxes of one actor.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Service {
    /// Forwarded calls, each with its caller's reply address.
    calls: MailboxId,
    /// The wrapper's stop signal.
    stop: MailboxId,
    /// The owner's signal that the installation is ready.
    ready: MailboxId,
}

/// The wrapper's frame.
#[derive(Debug)]
pub(crate) struct Wrapper {
    scope: ScopeId,
    owner: TaskId,
    service: Service,
    phase: Phase,
}

#[derive(Debug)]
enum Phase {
    /// Waiting for the owner's setup.
    Starting { config: Value, f: Value },
    /// `f` runs under the forwarding capability.
    Running { proxy: Rc<Installation> },
    /// Waiting for the owner to exit; `next` continues after.
    Closing { next: Next },
}

impl Wrapper {
    pub(crate) fn trace(&self, t: &mut Tracer) {
        match &self.phase {
            Phase::Starting { config, f } => {
                t.value(config);
                t.value(f);
            }
            Phase::Running { proxy } => handlers::trace_installation(proxy, t),
            Phase::Closing { next } => next.trace(t),
        }
    }
}

fn internal(message: &str) -> Diagnostic {
    defect(codes::INTERNAL, format!("Internal error: {message}"), None)
}

/// `actor(config, f)`.
pub(crate) fn start(
    m: &mut Machine,
    config: Value,
    f: Value,
    site: Option<Span>,
) -> Result<(), Diagnostic> {
    handlers::actor_def(&config, site)?;
    tasks::ensure(m)?;
    let ctx = m.handlers.ctx.clone();
    let t = tasks::tasks(m)?;
    let scope = t.sched.open_scope().map_err(misuse)?;
    let service = Service {
        calls: t.sched.open_mailbox(),
        stop: t.sched.open_mailbox(),
        ready: t.sched.open_mailbox(),
    };
    let mut frames = Stack::default();
    frames.push(Frame::Builtin(Box::new(BuiltinFrame::TaskBase)));
    frames.push(Frame::Builtin(Box::new(BuiltinFrame::ActorStart {
        config: config.clone(),
        service,
    })));
    let fiber = Fiber {
        frames,
        control: Some(crate::machine::Control::Return(Value::Unit)),
        handlers: handlers::State::forked(ctx),
        cancel_requested: false,
        scopes: Vec::new(),
    };
    let owner = t.sched.fork(scope, fiber).map_err(misuse)?;
    let w = Wrapper { scope, owner, service, phase: Phase::Starting { config, f } };
    // Wait for the owner's ready signal, or its exit if setup fails.
    let mut tr = t.sched.coordinate().map_err(misuse)?;
    tr.receive(service.ready, 0).map_err(misuse)?;
    tr.join(owner, 1).map_err(misuse)?;
    let outcome = tr.commit();
    m.push(Frame::Builtin(Box::new(BuiltinFrame::Actor(w))));
    match outcome {
        Coordinated::Parked(_) => park_registers(m),
        Coordinated::Immediate(Resume::Cancelled) => tasks::cancel_current(m),
        Coordinated::Immediate(r) => wake(m, r),
    }
}

/// Whether the current task waits in an actor frame (its wake-up goes to [`wake`]).
pub(crate) fn waiting(m: &Machine) -> bool {
    matches!(
        m.frames.len().checked_sub(1).and_then(|top| m.frames.get(top)),
        Some(Frame::Builtin(b)) if matches!(
            &**b,
            BuiltinFrame::Actor(Wrapper { phase: Phase::Starting { .. }, .. })
                | BuiltinFrame::ActorServe { .. }
        )
    )
}

/// A waiting actor frame on top of the stack resumes with `resume`.
pub(crate) fn wake(m: &mut Machine, resume: Resume<Value>) -> Result<(), Diagnostic> {
    let Some(Frame::Builtin(b)) = m.frames.pop() else {
        return Err(internal("no actor frame to wake"));
    };
    match (*b, resume) {
        (
            BuiltinFrame::Actor(Wrapper {
                scope,
                owner,
                service,
                phase: Phase::Starting { config, f },
            }),
            Resume::Received { .. },
        ) => {
            // Ready: run `f` under the forwarding capability.
            let Some(proxy) = handlers::actor_proxy(&config, service.calls, m.handlers.ctx.clone())
            else {
                return Err(internal("actor without an implementation"));
            };
            let phase = Phase::Running { proxy: Rc::clone(&proxy) };
            m.push(Frame::Builtin(Box::new(BuiltinFrame::Actor(Wrapper {
                scope,
                owner,
                service,
                phase,
            }))));
            handlers::enter_proxy(m, proxy);
            m.apply(f, Vec::new(), None, true)
        }
        (
            BuiltinFrame::Actor(Wrapper { scope, phase: Phase::Starting { .. }, .. }),
            Resume::Joined { exit, .. },
        ) => {
            // The owner exited before it was ready: its setup failed.
            let t = tasks::tasks(m)?;
            let Close::Done(report) = t.sched.close_scope(scope).map_err(misuse)? else {
                return Err(internal("an actor's scope outlived its owner"));
            };
            m.causes.extend(report.failures.into_iter().skip(1).map(|(_, e)| e));
            match exit {
                Exit::Failure(e) => m.fail(e),
                Exit::Cancelled => m.transfer(Transfer::Cancel),
                Exit::Success(_) => {
                    return Err(internal("an actor's owner ended before it was ready"));
                }
            }
            Ok(())
        }
        (BuiltinFrame::ActorServe { service }, Resume::Received { branch: 0, value, reply_to }) => {
            accept(m, service, value, reply_to)
        }
        // The stop signal: the service loop ends and the installation with it.
        (BuiltinFrame::ActorServe { .. }, Resume::Received { .. }) => {
            m.give(Value::Unit);
            Ok(())
        }
        _ => Err(internal("an actor frame woke with an unexpected resumption")),
    }
}

/// On the owner: the installation is active. Signal the wrapper and serve.
pub(crate) fn ready(m: &mut Machine, service: Service) -> Result<(), Diagnostic> {
    let t = tasks::tasks(m)?;
    let mut tr = t.sched.coordinate().map_err(misuse)?;
    tr.submit(service.ready, Value::Unit, false).map_err(misuse)?;
    let _ = tr.publish_nonblocking();
    serve(m, service)
}

/// On the owner: wait for the next call, or the stop signal.
fn serve(m: &mut Machine, service: Service) -> Result<(), Diagnostic> {
    let t = tasks::tasks(m)?;
    let mut tr = t.sched.coordinate().map_err(misuse)?;
    // Calls first: when both are there, queued calls finish before the stop.
    tr.receive(service.calls, 0).map_err(misuse)?;
    tr.receive(service.stop, 1).map_err(misuse)?;
    let outcome = tr.commit();
    m.push(Frame::Builtin(Box::new(BuiltinFrame::ActorServe { service })));
    match outcome {
        Coordinated::Parked(_) => park_registers(m),
        Coordinated::Immediate(Resume::Cancelled) => tasks::cancel_current(m),
        Coordinated::Immediate(r) => wake(m, r),
    }
}

/// On the owner: run the clause for an accepted call.
fn accept(
    m: &mut Machine,
    service: Service,
    request: Value,
    to: Option<WaitKey>,
) -> Result<(), Diagnostic> {
    m.push(Frame::Builtin(Box::new(BuiltinFrame::ActorReply { to, service })));
    handlers::perform(m, request, None, true)
}

/// On the owner: the clause answered. Reply (a caller cancelled after acceptance
/// drops it, §9.4.2) and serve the next call.
pub(crate) fn replied(
    m: &mut Machine,
    to: Option<WaitKey>,
    service: Service,
    answer: Value,
) -> Result<(), Diagnostic> {
    if let Some(to) = to {
        let _stale = tasks::tasks(m)?.sched.reply(to, answer);
    }
    serve(m, service)
}

/// On a caller: submit `request` to the actor and wait for its reply.
pub(crate) fn call(
    m: &mut Machine,
    calls: MailboxId,
    request: Value,
    site: Option<Span>,
    capture: bool,
) -> Result<(), Diagnostic> {
    let t = tasks::tasks(m)?;
    let mut tr = t.sched.coordinate().map_err(misuse)?;
    match tr.submit(calls, request, true) {
        Ok(()) => {}
        Err(Misuse::MailboxClosed) => {
            return Err(defect(codes::INACTIVE_INSTALLATION, "The actor has shut down", site));
        }
        Err(e) => return Err(misuse(e)),
    }
    let outcome = tr.commit();
    m.push(Frame::Builtin(Box::new(BuiltinFrame::ActorCall { capture })));
    match outcome {
        Coordinated::Parked(_) => park_registers(m),
        Coordinated::Immediate(Resume::Cancelled) => tasks::cancel_current(m),
        Coordinated::Immediate(_) => Err(internal("an actor call settled before its reply")),
    }
}

/// The wrapper's frame is left with `next`: `f` returned (stop the loop after the
/// queued calls) or something left early (cancel the owner); then wait for it.
pub(crate) fn finished(m: &mut Machine, w: Wrapper, next: Next) -> Result<(), Diagnostic> {
    let Wrapper { scope, owner, service, phase } = w;
    let early = !matches!(next, Next::Value(_));
    let t = tasks::tasks(m)?;
    match phase {
        // The owner exited: continue where the wrapper was going.
        Phase::Closing { next: going } if !early => {
            return close(
                m,
                Wrapper { scope, owner, service, phase: Phase::Closing { next: going } },
            );
        }
        Phase::Running { proxy } => handlers::deactivate(&proxy),
        // A cancellation supersedes where a closing wrapper was going.
        Phase::Starting { .. } | Phase::Closing { .. } => {}
    }
    if early {
        t.sched.cancel_scope(scope).map_err(misuse)?;
    } else {
        let mut tr = t.sched.coordinate().map_err(misuse)?;
        tr.submit(service.stop, Value::Unit, false).map_err(misuse)?;
        let _ = tr.publish_nonblocking();
    }
    // Stop admission. A capability cannot outlive `f`, so a queued call here comes
    // from a task that is itself being cancelled.
    for key in t.sched.close_mailbox(service.calls).map_err(misuse)? {
        t.sched.cancel(key.task());
    }
    close(m, Wrapper { scope, owner, service, phase: Phase::Closing { next } })
}

/// Wait for the owner, then continue.
fn close(m: &mut Machine, w: Wrapper) -> Result<(), Diagnostic> {
    let t = tasks::tasks(m)?;
    match t.sched.close_scope(w.scope).map_err(misuse)? {
        Close::Waiting(_) => {
            m.push(Frame::Builtin(Box::new(BuiltinFrame::Actor(w))));
            park_registers(m)
        }
        Close::Done(report) => {
            m.causes.extend(report.failures.into_iter().map(|(_, e)| e));
            let Phase::Closing { next } = w.phase else {
                return Err(internal("an actor closed while running"));
            };
            next.proceed(m);
            Ok(())
        }
    }
}

/// Leave the wrapper's frame with control transfer `t`.
pub(crate) fn leave(m: &mut Machine, w: Wrapper, t: Transfer) -> Result<(), Diagnostic> {
    finished(m, w, Next::Transfer(t))
}
