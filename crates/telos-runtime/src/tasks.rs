//! Structured concurrency on the evaluator (spec §9, §9.1; provisional API):
//! `Task.scope`, `Task.Fork`, `tasks.Fork` and `handle.Join`, run by the
//! deterministic [`Scheduler`].
//!
//! A run starts with one fiber: the machine's registers (frames, control, handler
//! state). The first `Task.scope` creates the scheduler with the running code as its
//! root task. From then on the machine's registers belong to the current task, and
//! every other task's are parked in the scheduler as a [`Fiber`]; a turn switch swaps
//! them. All tasks share the run's heap, so a child reads its captures directly.
//!
//! - **Fork** creates a fiber whose stack is a [`BuiltinFrame::TaskBase`] under a
//!   [`BuiltinFrame::TaskStart`] that calls the callback when the child first runs. It
//!   inherits the handler context of the fork site (§9 rule 2), but no prompts: a
//!   request to an inherited installation runs its clause in place on the child's
//!   stack (an implicit or transition clause; an explicit `resume` would need the
//!   prompt and is a defect).
//! - **Exit.** The callback's value reaching `TaskBase` ends the task: `Err(e)` is a
//!   failure (it cancels the live siblings, §9 rule 4), anything else a success; a
//!   cancellation unwinding to it ends it cancelled.
//! - **Scope.** When the callback of `Task.scope` finishes (with a value or a
//!   transfer), the scope cancels its children if it is being left early, then waits
//!   for every child (§9 rule 3) and completes: a value becomes `Ok(value)` unless a
//!   child failed, in which case the first failure is the result `Err(e)`; further
//!   failures are secondary causes of the exit report.
//! - **Join** observes a child's exit: success gives its value, failure `Err(e)`.
//! - **Host requests.** A task whose operation reaches the host parks; the run
//!   reports every outstanding request with its task path, and an answer resumes its
//!   task at the next turn. When no task can run and none waits on the host, the run
//!   is deadlocked (a defect).
//! - **Cancellation** is delivered at turn boundaries and when a task waits; a task
//!   in a release defers it until the release completes (masking, §9.1).

use telos_core::{Diagnostic, Span};

use crate::builtins::{Builtin, BuiltinFrame, Next, err_payload};
use crate::codes;
use crate::handlers::{self, HostRequest};
use crate::machine::{Control, Frame, Machine, Transfer, defect};
use crate::scheduler::{
    Close, Coordinated, Exit, HostEvent, Resume, Scheduler, ScopeId, TaskId, TaskPath, WaitKey,
};
use crate::stack::Stack;
use crate::value::Value;

/// The registers of a task that is not running.
#[derive(Debug, Default)]
pub(crate) struct Fiber {
    pub(crate) frames: Stack,
    pub(crate) control: Option<Control>,
    pub(crate) handlers: handlers::State,
    pub(crate) cancel_requested: bool,
    /// The task's open scopes, innermost last.
    pub(crate) scopes: Vec<ScopeId>,
}

/// A host request a parked task waits on.
#[derive(Debug, Clone)]
pub(crate) struct HostWait {
    /// Unique within the run, in issue order.
    pub(crate) id: u64,
    pub(crate) key: WaitKey,
    pub(crate) task: TaskId,
    /// The alternative of the task's decision this request settles (§9.5).
    pub(crate) branch: u32,
    /// A `Wait` leaf's description; `None`: the task's suspended operation.
    pub(crate) leaf: Option<Value>,
}

/// The tasks of a run, once it forked.
#[derive(Debug)]
pub(crate) struct Tasks {
    pub(crate) sched: Scheduler<Fiber, Value>,
    /// The task whose registers are in the machine; `None` between turns.
    pub(crate) current: Option<TaskId>,
    root: TaskId,
    /// The current task's open scopes, innermost last.
    scopes: Vec<ScopeId>,
    /// Outstanding host requests, in issue order.
    pub(crate) host: Vec<HostWait>,
    pub(crate) next_request: u64,
    /// Requests withdrawn by the runtime (a cancelled task), not yet reported.
    pub(crate) withdrawn: Vec<u64>,
    /// Requests issued since the host last looked, withdrawn ones included: a
    /// request is dispatched when its task parks, even if a later turn of the same
    /// step cancels the task.
    pub(crate) issued: Vec<TaskRequest>,
}

/// One outstanding host request of a run with tasks.
#[derive(Debug, Clone)]
pub struct TaskRequest {
    /// Unique within the run, in issue order.
    pub id: u64,
    /// The requesting task's path (`0`, `0.1`, ...).
    pub path: TaskPath,
    /// The request.
    pub request: HostRequest,
}

fn internal(message: &str) -> Diagnostic {
    defect(codes::INTERNAL, format!("Internal error: {message}"), None)
}

pub(crate) fn misuse(e: impl std::fmt::Display) -> Diagnostic {
    internal(&format!("scheduler: {e}"))
}

pub(crate) fn tasks(m: &mut Machine) -> Result<&mut Tasks, Diagnostic> {
    m.tasks.as_deref_mut().ok_or_else(|| internal("no tasks"))
}

/// Make the running code the root task, once.
pub(crate) fn ensure(m: &mut Machine) -> Result<(), Diagnostic> {
    if m.tasks.is_some() {
        return Ok(());
    }
    let mut sched = Scheduler::new();
    let root = sched.spawn_root(Fiber::default()).map_err(misuse)?;
    let current = sched.next_turn().map_err(misuse)?;
    m.tasks = Some(Box::new(Tasks {
        sched,
        current,
        root,
        scopes: Vec::new(),
        host: Vec::new(),
        next_request: 0,
        withdrawn: Vec::new(),
        issued: Vec::new(),
    }));
    Ok(())
}

/// Move the machine's registers out.
fn save(m: &mut Machine, scopes: Vec<ScopeId>) -> Fiber {
    Fiber {
        frames: std::mem::take(&mut m.frames),
        control: m.control.take(),
        handlers: std::mem::take(&mut m.handlers),
        cancel_requested: std::mem::take(&mut m.cancel_requested),
        scopes,
    }
}

/// Put the current task's registers into its scheduler slot; no task is current.
pub(crate) fn park_registers(m: &mut Machine) -> Result<(), Diagnostic> {
    let scopes = std::mem::take(&mut tasks(m)?.scopes);
    let fiber = save(m, scopes);
    let t = tasks(m)?;
    let id = t.current.take().ok_or_else(|| internal("no current task"))?;
    *t.sched.fiber_mut(id).ok_or_else(|| internal("parked task without a fiber"))? = fiber;
    Ok(())
}

/// Start the next turn: load the front of the ready queue and give it what it resumes
/// with. `false`: no task can run.
pub(crate) fn switch(m: &mut Machine) -> Result<bool, Diagnostic> {
    let t = tasks(m)?;
    let Some(id) = t.sched.next_turn().map_err(misuse)? else { return Ok(false) };
    let fiber = std::mem::take(
        t.sched.fiber_mut(id).ok_or_else(|| internal("ready task without a fiber"))?,
    );
    t.current = Some(id);
    t.scopes = fiber.scopes;
    m.frames = fiber.frames;
    m.control = fiber.control;
    m.handlers = fiber.handlers;
    m.cancel_requested = fiber.cancel_requested;
    let resume = tasks(m)?.sched.take_resume(id);
    match resume {
        None => {}
        // An actor's wrapper or owner waiting on its mailboxes or its owner.
        Some(r @ (Resume::Received { .. } | Resume::Joined { .. }))
            if crate::actors::waiting(m) =>
        {
            crate::actors::wake(m, r)?;
        }
        Some(Resume::Value { value, branch }) => {
            let t = tasks(m)?;
            t.host.retain(|w| w.task != id);
            if crate::wait::waiting(m) {
                crate::wait::wake(m, branch, value)?;
            } else if handlers::is_suspended(m) {
                handlers::answer(m, value)?;
            } else {
                // An actor's reply (§9.4.1).
                m.give(value);
            }
        }
        Some(Resume::Joined { exit, .. }) => m.give(exit_value(exit, None)?),
        Some(Resume::ScopeSettled) => m.give(Value::Unit),
        Some(Resume::Received { .. }) => return Err(internal("unexpected mailbox delivery")),
        Some(Resume::Cancelled) => {
            withdraw(m, id)?;
            start_cancel(m);
            return Ok(true);
        }
    }
    if tasks(m)?.sched.take_cancellation(id) {
        withdraw(m, id)?;
        start_cancel(m);
    }
    Ok(true)
}

/// The current task was cancelled while it waited: withdraw its request and unwind.
pub(crate) fn cancel_current(m: &mut Machine) -> Result<(), Diagnostic> {
    let id = tasks(m)?.current.ok_or_else(|| internal("no current task"))?;
    withdraw(m, id)?;
    start_cancel(m);
    Ok(())
}

/// Withdraw task `id`'s host request, if it has one (the runtime cancelled it).
fn withdraw(m: &mut Machine, id: TaskId) -> Result<(), Diagnostic> {
    let t = tasks(m)?;
    let gone: Vec<u64> = t.host.iter().filter(|w| w.task == id).map(|w| w.id).collect();
    t.host.retain(|w| w.task != id);
    t.withdrawn.extend(gone);
    m.handlers.withdraw();
    Ok(())
}

/// Unwind the current task for cancellation, unless a release is running (masking).
pub(crate) fn start_cancel(m: &mut Machine) {
    if handlers::releasing(m) {
        m.cancel_requested = true;
    } else {
        m.transfer(Transfer::Cancel);
    }
}

/// The current task's operation reached the host: park it on a fresh decision.
/// `false` if it must instead unwind now (a cancellation was pending).
pub(crate) fn suspend(m: &mut Machine) -> Result<(), Diagnostic> {
    let t = tasks(m)?;
    let task = t.current.ok_or_else(|| internal("no current task"))?;
    match t.sched.park_current().map_err(misuse)? {
        Coordinated::Parked(key) => {
            let id = t.next_request;
            t.next_request += 1;
            t.host.push(HostWait { id, key, task, branch: 0, leaf: None });
            let path =
                t.sched.path(task).cloned().ok_or_else(|| internal("task without a path"))?;
            let request =
                m.handlers.request().ok_or_else(|| internal("suspended without a request"))?;
            tasks(m)?.issued.push(TaskRequest { id, path, request });
            park_registers(m)
        }
        Coordinated::Immediate(_) => {
            // Cancelled before it could wait: the request is never issued.
            m.handlers.withdraw();
            start_cancel(m);
            Ok(())
        }
    }
}

/// The value a join observes.
fn exit_value(exit: Exit<Value>, site: Option<Span>) -> Result<Value, Diagnostic> {
    match exit {
        Exit::Success(v) => Ok(v),
        Exit::Failure(e) => Ok(Value::err(e)),
        Exit::Cancelled => Err(defect(
            codes::CONTROL,
            "Joined a task that was cancelled; it has no value (provisional)",
            site,
        )),
    }
}

/// `Task.scope(f)`.
pub(crate) fn scope(m: &mut Machine, f: Value, site: Option<Span>) -> Result<(), Diagnostic> {
    ensure(m)?;
    let t = tasks(m)?;
    let scope = t.sched.open_scope().map_err(misuse)?;
    t.scopes.push(scope);
    let args = match &f {
        Value::Closure(c) if c.arity() == 1 => vec![Value::Builtin(Builtin::TaskScopeValue(scope))],
        _ => Vec::new(),
    };
    m.push(Frame::Builtin(Box::new(BuiltinFrame::TaskScope { scope, closing: None })));
    m.apply(f, args, site, true)
}

/// `Task.Fork(f)` or `tasks.Fork(f)`.
pub(crate) fn fork(
    m: &mut Machine,
    scope: Option<ScopeId>,
    f: Value,
    site: Option<Span>,
) -> Result<(), Diagnostic> {
    let outside =
        || defect(codes::CONTROL, "Task.Fork outside a Task.scope of the current task", site);
    let Some(t) = m.tasks.as_deref_mut() else { return Err(outside()) };
    let scope = match scope {
        Some(s) => s,
        None => *t.scopes.last().ok_or_else(outside)?,
    };
    if !t.scopes.contains(&scope) {
        return Err(defect(
            codes::CONTROL,
            "tasks.Fork on a scope that has closed or belongs to another task",
            site,
        ));
    }
    let mut frames = Stack::default();
    frames.push(Frame::Builtin(Box::new(BuiltinFrame::TaskBase)));
    frames.push(Frame::Builtin(Box::new(BuiltinFrame::TaskStart { f })));
    let fiber = Fiber {
        frames,
        control: Some(Control::Return(Value::Unit)),
        handlers: handlers::State::forked(m.handlers.ctx.clone()),
        cancel_requested: false,
        scopes: Vec::new(),
    };
    let t = tasks(m)?;
    let id = t.sched.fork(scope, fiber).map_err(misuse)?;
    m.give(Value::Builtin(Builtin::TaskHandle(id)));
    Ok(())
}

/// `handle.Join`: the child's value, now or once it exits.
fn join(m: &mut Machine, task: TaskId, site: Option<Span>) -> Result<(), Diagnostic> {
    let Some(t) = m.tasks.as_deref_mut() else {
        return Err(internal("a task handle without tasks"));
    };
    let mut tr = t.sched.coordinate().map_err(misuse)?;
    tr.join(task, 0)
        .map_err(|_| defect(codes::CONTROL, "Joined a task whose scope has closed", site))?;
    match tr.commit() {
        Coordinated::Immediate(Resume::Joined { exit, .. }) => {
            let v = exit_value(exit, site)?;
            m.give(v);
            Ok(())
        }
        Coordinated::Immediate(_) => {
            let id = tasks(m)?.current.ok_or_else(|| internal("no current task"))?;
            withdraw(m, id)?;
            start_cancel(m);
            Ok(())
        }
        Coordinated::Parked(_) => park_registers(m),
    }
}

/// `object.name` on a task value; `None` if `b` is not one.
pub(crate) fn member(
    m: &mut Machine,
    b: &Builtin,
    name: &str,
    site: Option<Span>,
) -> Option<Result<(), Diagnostic>> {
    match (b, name) {
        (Builtin::TaskHandle(id), "Join") => Some(join(m, *id, site)),
        (Builtin::TaskScopeValue(s), "Fork") => {
            m.give(Value::Builtin(Builtin::TaskFork(Some(*s))));
            Some(Ok(()))
        }
        (Builtin::TaskHandle(_) | Builtin::TaskScopeValue(_), _) => Some(Err(defect(
            codes::UNKNOWN_OPERATION,
            format!("A {} has no member {name}", b.name()),
            site,
        ))),
        _ => None,
    }
}

/// The callback of `scope` finished with `next`: wait for the children, then
/// complete.
pub(crate) fn close(m: &mut Machine, scope: ScopeId, next: Next) -> Result<(), Diagnostic> {
    let t = tasks(m)?;
    // Leaving early (a failure or a transfer) cancels the children first.
    let early = match &next {
        Next::Value(v) => err_payload(v).is_some(),
        Next::Transfer(_) | Next::Fail(_) | Next::Give { .. } | Next::Eval { .. } => true,
    };
    if early {
        t.sched.cancel_scope(scope).map_err(misuse)?;
    }
    match t.sched.close_scope(scope).map_err(misuse)? {
        Close::Waiting(_) => {
            m.push(Frame::Builtin(Box::new(BuiltinFrame::TaskScope {
                scope,
                closing: Some(next),
            })));
            park_registers(m)
        }
        Close::Done(report) => {
            t.scopes.pop();
            let mut failures = report.failures.into_iter().map(|(_, e)| e);
            match next {
                Next::Value(v) => {
                    let value = if err_payload(&v).is_some() {
                        m.causes.extend(failures);
                        v
                    } else if let Some(first) = failures.next() {
                        m.causes.extend(failures);
                        Value::err(first)
                    } else if v.is_result() {
                        v
                    } else {
                        Value::ok(v)
                    };
                    m.give(value);
                }
                other => {
                    m.causes.extend(failures);
                    other.proceed(m);
                }
            }
            Ok(())
        }
    }
}

/// The current task ended: `Ok(value)` its callback's value, `Err(())` cancelled.
pub(crate) fn exit(m: &mut Machine, outcome: Result<Value, ()>) -> Result<(), Diagnostic> {
    let exit = match outcome {
        Ok(v) => match err_payload(&v) {
            Some(e) => Exit::Failure(e.clone()),
            None => Exit::Success(v),
        },
        Err(()) => Exit::Cancelled,
    };
    let t = tasks(m)?;
    t.current = None;
    t.scopes.clear();
    let _placeholder = t.sched.exit_current(exit).map_err(misuse)?;
    m.control = None;
    m.handlers = handlers::State::default();
    m.cancel_requested = false;
    Ok(())
}

/// A defect ends the run (§2.5): keep the first as the primary outcome (a later
/// one is a secondary cause) and cancel the run from the root, so every task
/// unwinds and runs its cleanup before the run fails with it.
pub(crate) fn fail_run(m: &mut Machine, d: Diagnostic) -> Result<(), Diagnostic> {
    match &m.failing {
        Some(_) => m.causes.push(crate::machine::defect_cause(&d)),
        None => m.failing = Some(Box::new(d)),
    }
    let t = tasks(m)?;
    let root = t.root;
    t.sched.post(HostEvent::Cancel(root));
    Ok(())
}

/// The host fails request `id` with the defect `d` (an ungranted capability): the
/// request is gone, and the run fails with `d` once every task has unwound.
pub(crate) fn fail_request(m: &mut Machine, id: u64, d: Diagnostic) -> Result<(), Diagnostic> {
    tasks(m)?.host.retain(|w| w.id != id);
    fail_run(m, d)
}

/// Whether the machine is between turns with tasks.
pub(crate) fn between_turns(m: &Machine) -> bool {
    m.control.is_none() && m.tasks.as_ref().is_some_and(|t| t.current.is_none())
}

/// Every outstanding host request, in issue order.
pub(crate) fn requests(m: &Machine) -> Vec<TaskRequest> {
    let Some(t) = m.tasks.as_deref() else { return Vec::new() };
    t.host
        .iter()
        .filter_map(|w| {
            let request = match &w.leaf {
                Some(leaf) => match handlers::wait_node(leaf)? {
                    handlers::WaitNode::Leaf(r) => r,
                    _ => return None,
                },
                None => t.sched.fiber(w.task)?.handlers.request()?,
            };
            Some(TaskRequest { id: w.id, path: t.sched.path(w.task)?.clone(), request })
        })
        .collect()
}

fn wait(m: &Machine, id: u64) -> Option<HostWait> {
    m.tasks.as_deref()?.host.iter().find(|w| w.id == id).cloned()
}

/// Check an answer to request `id`.
/// The decision request `id` settles and its alternative's depth-first position.
pub(crate) fn decision(m: &Machine, id: u64) -> Option<(WaitKey, u32)> {
    wait(m, id).map(|w| (w.key, w.branch))
}

pub(crate) fn check_answer(m: &Machine, id: u64, value: &Value) -> Result<(), Diagnostic> {
    let t = m.tasks.as_deref().ok_or_else(|| internal("no tasks"))?;
    let w = wait(m, id).ok_or_else(|| internal("not an outstanding request"))?;
    if let Some(leaf) = &w.leaf {
        return handlers::check_described_answer(leaf, value);
    }
    let fiber = t.sched.fiber(w.task).ok_or_else(|| internal("request without a task"))?;
    handlers::check_answer_in(&fiber.handlers, value)
}

/// Answer request `id`: its task resumes at the next turn. The other alternatives of
/// the same decision (§9.5) lose: they are withdrawn now, so a later answer to one
/// of them is refused.
pub(crate) fn answer(m: &mut Machine, id: u64, value: Value) -> Result<(), Diagnostic> {
    let w = wait(m, id).ok_or_else(|| internal("not an outstanding request"))?;
    let t = tasks(m)?;
    t.host.retain(|x| x.id != id);
    let losers: Vec<u64> = t.host.iter().filter(|x| x.key == w.key).map(|x| x.id).collect();
    t.host.retain(|x| x.key != w.key);
    t.withdrawn.extend(losers);
    t.sched.post(HostEvent::Complete { key: w.key, branch: w.branch, value });
    Ok(())
}

/// The host cancels at request `id`: the whole run is cancelled (every task, from the
/// root). `false`: the requesting task is in a release, so the cancellation waits
/// until the release completes and the request stays outstanding.
pub(crate) fn cancel(m: &mut Machine, id: u64) -> Result<bool, Diagnostic> {
    let w = wait(m, id).ok_or_else(|| internal("not an outstanding request"))?;
    let t = tasks(m)?;
    if let Some(fiber) = t.sched.fiber_mut(w.task)
        && fiber_releasing(fiber)
    {
        fiber.cancel_requested = true;
        return Ok(false);
    }
    let root = t.root;
    t.sched.post(HostEvent::Cancel(root));
    Ok(true)
}

fn fiber_releasing(fiber: &Fiber) -> bool {
    fiber
        .frames
        .iter()
        .any(|f| matches!(f, Frame::Builtin(b) if matches!(**b, BuiltinFrame::Release { .. })))
}

/// Report the values the parked tasks keep alive.
pub(crate) fn trace(t: &Tasks, tr: &mut crate::heap::Tracer) {
    t.sched.for_each_root(|root| match root {
        crate::scheduler::Root::Fiber(f) => {
            crate::machine::trace_control(f.control.as_ref(), tr);
            for frame in f.frames.iter() {
                crate::machine::trace_frame(frame, tr);
            }
            handlers::trace_state(&f.handlers, tr);
        }
        crate::scheduler::Root::Value(v) => tr.value(v),
    });
}
