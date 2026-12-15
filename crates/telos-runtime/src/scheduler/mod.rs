//! Deterministic scheduling primitives for structured concurrency (spec §9.3–§9.5).
//!
//! The [`Scheduler`] owns the tasks of one run and decides, from logical state and
//! ordered host input alone, which task runs next. It knows nothing about evaluation:
//! a task carries an opaque fiber `F` (for the evaluator: its frame stack, control
//! register and handler context, sharing the run's heap) and the scheduler hands values
//! `R` (task results, host answers, messages) between tasks without inspecting them.
//! Nothing here starts a thread or blocks; a run is data, as the rest of the runtime.
//!
//! # Model
//!
//! - **Ready queue (§9.3).** FIFO. [`Scheduler::fork`] appends the child and the
//!   parent keeps running; [`Scheduler::yield_current`] appends the current task; a
//!   parked or finished task leaves the queue. Wakeups caused by one event are appended
//!   in task creation order ([`TaskId`] order), which is the specified tie rule.
//! - **Turns.** [`Scheduler::next_turn`] is the turn boundary: it delivers posted host
//!   events ([`Scheduler::post`]) in the order they were posted, then makes the front
//!   of the ready queue current. A step budget running out or a collection is not a
//!   turn boundary: the current task stays current until it parks, yields or exits.
//! - **Decisions.** Every wait is one decision, named by a [`WaitKey`] that is valid
//!   until the decision settles, is cancelled, or the task waits again. Settling a
//!   stale key is refused ([`Stale`]), so a late timer, a host answer after
//!   cancellation or a notification for an earlier invocation of the same choice
//!   cannot wake the task (§9.5.2 rule 1, 12.24).
//! - **`coordinate` (§9.5.3).** A [`Transition`] stages registrations and
//!   settlements for the current task's fresh decision; [`Transition::commit`]
//!   publishes them together (or parks the caller), dropping it publishes nothing.
//!   Leaves are offered in call order, so the first eligible leaf of a choice wins.
//! - **Scopes (§9, §9.1).** A task opens scopes and forks children into them. A scope
//!   closes only once its children have exited; an uncaught child failure cancels its
//!   live siblings; cancelling a task cancels its descendants. The [`ScopeReport`]
//!   keeps every failure and cancellation in completion order.
//! - **Mailboxes (§9.4).** An ordered queue of submissions. A submission can carry the
//!   submitter's decision as its reply address: it is withdrawn if that decision goes
//!   stale before acceptance, and its reply is refused if it goes stale after.
//!
//! The scheduler holds the only references to parked fibers and in-flight values, so
//! the heap's collector must trace them: [`Scheduler::for_each_root`].

mod path;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::fmt;

pub use path::TaskPath;

/// A task of one [`Scheduler`]. Ids increase in creation order and are never reused,
/// so ordering ids is ordering by creation: the tie rule of §9.3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskId(u32);

/// A task scope (`Task.scope`), owned by the task that opened it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScopeId(u32);

/// An ordered mailbox (an actor's submission queue).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MailboxId(u32);

/// One pending decision of one task: the authority to settle it, once. It goes stale
/// when the decision settles, is cancelled, or the task waits again, and a stale key
/// settles nothing. It grants no access to the task's fiber.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaitKey {
    task: TaskId,
    generation: u32,
}

impl WaitKey {
    /// The waiting task.
    #[must_use]
    pub const fn task(self) -> TaskId {
        self.task
    }
}

/// How a task ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit<R> {
    /// The task returned this value.
    Success(R),
    /// The task failed with this outer error (§9.1): its scope records the failure
    /// and cancels the live siblings.
    Failure(R),
    /// The task finished unwinding after cancellation.
    Cancelled,
}

/// What a parked task resumes with. A decision settles once, with one of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resume<R> {
    /// An answer for alternative `branch`: a host completion, a timer, a reply.
    Value {
        /// The alternative that won, as the waiter numbered it.
        branch: u32,
        /// The answer.
        value: R,
    },
    /// A submission taken from a mailbox by alternative `branch`.
    Received {
        /// The alternative that won.
        branch: u32,
        /// The submitted value.
        value: R,
        /// Where to send the reply ([`Scheduler::reply`]), if the submitter waits.
        reply_to: Option<WaitKey>,
    },
    /// The observed task exited (alternative `branch`).
    Joined {
        /// The alternative that won.
        branch: u32,
        /// The observed task's exit.
        exit: Exit<R>,
    },
    /// The scope this task was closing has no live children left; close it again.
    ScopeSettled,
    /// Cancellation was delivered: unwind. Delivered once per cancellation request.
    Cancelled,
}

/// A settlement was refused: the key's decision already settled, was cancelled, or was
/// superseded by a later wait of the same task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stale(pub WaitKey);

impl fmt::Display for Stale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "stale wake for task {:?}", self.0.task)
    }
}

impl std::error::Error for Stale {}

/// A misuse of the scheduler by its integrator (a runtime defect, never a script
/// outcome).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Misuse {
    /// The operation needs a current task and there is none.
    NoCurrentTask,
    /// [`Scheduler::next_turn`] was called while a task is still current.
    TurnInProgress,
    /// A root task already exists.
    RootExists,
    /// The task, scope or mailbox does not exist (or was reclaimed).
    Unknown,
    /// Only the scope's owner may fork into it or close it.
    NotScopeOwner,
    /// Scopes close innermost first.
    NotInnermostScope,
    /// A task cannot exit while it still owns an open scope.
    ScopeStillOpen,
    /// The mailbox no longer admits submissions.
    MailboxClosed,
}

impl fmt::Display for Misuse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

impl std::error::Error for Misuse {}

/// The lifecycle state of a task, for inspection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    /// In the ready queue.
    Ready,
    /// The current task.
    Running,
    /// Waiting on a decision.
    Parked,
    /// Exited; its exit stays observable until its scope closes.
    Done,
}

/// The result of [`Transition::commit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Coordinated<R> {
    /// The decision settled during the transition: continue the current turn with
    /// this answer. The task was not added to the ready queue.
    Immediate(Resume<R>),
    /// The task is parked on this decision and is no longer current.
    Parked(WaitKey),
}

/// The result of [`Scheduler::close_scope`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Close<R> {
    /// Every child exited; the scope is gone and its children reclaimed.
    Done(ScopeReport<R>),
    /// Children are still live. The owner is parked and resumes with
    /// [`Resume::ScopeSettled`] (or [`Resume::Cancelled`]); then close again.
    Waiting(WaitKey),
}

/// What a scope's children did, in exit order (§9.1: every occurrence is kept;
/// choosing a primary error is the caller's policy).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeReport<R> {
    /// Children that failed, with their outer errors.
    pub failures: Vec<(TaskPath, R)>,
    /// Children that exited cancelled.
    pub cancelled: Vec<TaskPath>,
}

impl<R> Default for ScopeReport<R> {
    fn default() -> Self {
        Self { failures: Vec::new(), cancelled: Vec::new() }
    }
}

/// An external input, delivered at the next turn boundary in posting order (§9.3: the
/// relative order of competing events is part of the input).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEvent<R> {
    /// A host answer, timer or other external completion for alternative `branch`.
    Complete {
        /// The decision to settle.
        key: WaitKey,
        /// The alternative it answers.
        branch: u32,
        /// The answer.
        value: R,
    },
    /// A cancellation request for a task and its descendants.
    Cancel(TaskId),
}

/// A posted completion that found its decision stale at delivery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The posting sequence number ([`Scheduler::post`]).
    pub seq: u64,
    /// The stale key.
    pub key: WaitKey,
}

/// A value the collector must treat as a root ([`Scheduler::for_each_root`]).
#[derive(Debug)]
pub enum Root<'a, F, R> {
    /// A live task's fiber, parked or not.
    Fiber(&'a F),
    /// A retained value: a pending resumption, an unobserved exit, a scope failure, a
    /// queued submission or a posted host answer.
    Value(&'a R),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cancel {
    None,
    Requested,
    Delivered,
}

#[derive(Debug)]
struct Task<F, R> {
    path: TaskPath,
    /// The scope this task was forked into; `None` for the root.
    scope: Option<ScopeId>,
    /// `None` once the task exited.
    fiber: Option<F>,
    state: TaskState,
    /// Bumped by every wait: a key is valid while `state` is `Parked` with this
    /// generation.
    generation: u32,
    forks: u32,
    /// Open scopes this task owns, innermost last.
    scopes: Vec<ScopeId>,
    cancel: Cancel,
    resume: Option<Resume<R>>,
    exit: Option<Exit<R>>,
    /// Decisions observing this task's exit, with their branches.
    joiners: Vec<(WaitKey, u32)>,
}

#[derive(Debug)]
struct Scope<R> {
    owner: TaskId,
    children: Vec<TaskId>,
    live: usize,
    closing: Option<WaitKey>,
    report: ScopeReport<R>,
}

#[derive(Debug)]
struct Submission<R> {
    value: R,
    reply_to: Option<WaitKey>,
}

#[derive(Debug)]
struct Mailbox<R> {
    open: bool,
    submissions: Vec<Submission<R>>,
    /// Decisions waiting to receive, with their branches.
    receivers: Vec<(WaitKey, u32)>,
}

/// The tasks, scopes, mailboxes and ready queue of one run. See the module docs.
#[derive(Debug)]
pub struct Scheduler<F, R> {
    tasks: Vec<Option<Task<F, R>>>,
    scopes: Vec<Option<Scope<R>>>,
    mailboxes: Vec<Mailbox<R>>,
    ready: VecDeque<TaskId>,
    current: Option<TaskId>,
    /// Tasks woken by the event being processed, appended in creation order by
    /// `flush`.
    woken: Vec<TaskId>,
    inbox: VecDeque<(u64, HostEvent<R>)>,
    next_seq: u64,
    refused: Vec<Refused>,
}

impl<F, R> Default for Scheduler<F, R> {
    fn default() -> Self {
        Self {
            tasks: Vec::new(),
            scopes: Vec::new(),
            mailboxes: Vec::new(),
            ready: VecDeque::new(),
            current: None,
            woken: Vec::new(),
            inbox: VecDeque::new(),
            next_seq: 0,
            refused: Vec::new(),
        }
    }
}

fn index(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl<F, R: Clone> Scheduler<F, R> {
    /// An empty scheduler.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    // ----- tasks and turns -------------------------------------------------------

    /// Create the root task (path `0`) and append it to the ready queue.
    ///
    /// # Errors
    ///
    /// [`Misuse::RootExists`] if called twice.
    pub fn spawn_root(&mut self, fiber: F) -> Result<TaskId, Misuse> {
        if !self.tasks.is_empty() {
            return Err(Misuse::RootExists);
        }
        Ok(self.spawn(TaskPath::root(), None, fiber))
    }

    fn spawn(&mut self, path: TaskPath, scope: Option<ScopeId>, fiber: F) -> TaskId {
        let id = TaskId(index(self.tasks.len()));
        self.tasks.push(Some(Task {
            path,
            scope,
            fiber: Some(fiber),
            state: TaskState::Ready,
            generation: 0,
            forks: 0,
            scopes: Vec::new(),
            cancel: Cancel::None,
            resume: None,
            exit: None,
            joiners: Vec::new(),
        }));
        self.ready.push_back(id);
        id
    }

    fn task(&self, id: TaskId) -> Result<&Task<F, R>, Misuse> {
        self.tasks.get(id.0 as usize).and_then(Option::as_ref).ok_or(Misuse::Unknown)
    }

    fn task_mut(&mut self, id: TaskId) -> Result<&mut Task<F, R>, Misuse> {
        self.tasks.get_mut(id.0 as usize).and_then(Option::as_mut).ok_or(Misuse::Unknown)
    }

    fn current_id(&self) -> Result<TaskId, Misuse> {
        self.current.ok_or(Misuse::NoCurrentTask)
    }

    /// The current task, if a turn is in progress.
    #[must_use]
    pub const fn current(&self) -> Option<TaskId> {
        self.current
    }

    /// A task's stable path; `None` once reclaimed.
    #[must_use]
    pub fn path(&self, id: TaskId) -> Option<&TaskPath> {
        self.task(id).ok().map(|t| &t.path)
    }

    /// A task's state; `None` once reclaimed.
    #[must_use]
    pub fn state(&self, id: TaskId) -> Option<TaskState> {
        self.task(id).ok().map(|t| t.state)
    }

    /// A task's exit, once it has exited and until its scope closes.
    #[must_use]
    pub fn exit(&self, id: TaskId) -> Option<&Exit<R>> {
        self.task(id).ok().and_then(|t| t.exit.as_ref())
    }

    /// A live task's fiber.
    #[must_use]
    pub fn fiber(&self, id: TaskId) -> Option<&F> {
        self.task(id).ok().and_then(|t| t.fiber.as_ref())
    }

    /// A live task's fiber, mutably.
    pub fn fiber_mut(&mut self, id: TaskId) -> Option<&mut F> {
        self.task_mut(id).ok().and_then(|t| t.fiber.as_mut())
    }

    /// The ready queue, front first.
    pub fn ready(&self) -> impl Iterator<Item = TaskId> + '_ {
        self.ready.iter().copied()
    }

    /// The turn boundary: deliver posted host events in posting order, then make the
    /// front of the ready queue current. `None` when nothing is runnable: every live
    /// task is parked (waiting for the host, or deadlocked if nothing is outstanding).
    ///
    /// # Errors
    ///
    /// [`Misuse::TurnInProgress`] while a task is current.
    pub fn next_turn(&mut self) -> Result<Option<TaskId>, Misuse> {
        if self.current.is_some() {
            return Err(Misuse::TurnInProgress);
        }
        while let Some((seq, event)) = self.inbox.pop_front() {
            match event {
                HostEvent::Complete { key, branch, value } => {
                    if self.settle(key, Resume::Value { branch, value }).is_err() {
                        self.refused.push(Refused { seq, key });
                    }
                }
                HostEvent::Cancel(task) => self.request_cancel(task),
            }
            self.flush();
        }
        let Some(id) = self.ready.pop_front() else { return Ok(None) };
        self.task_mut(id)?.state = TaskState::Running;
        self.current = Some(id);
        Ok(Some(id))
    }

    /// Take what the current task resumes with after parking, once.
    pub fn take_resume(&mut self, id: TaskId) -> Option<Resume<R>> {
        self.task_mut(id).ok()?.resume.take()
    }

    /// Append the current task to the ready queue and end its turn.
    ///
    /// # Errors
    ///
    /// [`Misuse::NoCurrentTask`].
    pub fn yield_current(&mut self) -> Result<(), Misuse> {
        let id = self.current_id()?;
        self.task_mut(id)?.state = TaskState::Ready;
        self.current = None;
        self.ready.push_back(id);
        Ok(())
    }

    /// Park the current task on a fresh decision with no registrations: a host request
    /// (the key goes in the request; the answer comes back through [`Self::post`]) or
    /// an empty choice, which only cancellation ends.
    ///
    /// # Errors
    ///
    /// [`Misuse::NoCurrentTask`].
    pub fn park_current(&mut self) -> Result<Coordinated<R>, Misuse> {
        Ok(self.coordinate()?.commit())
    }

    /// Queue a host event for the next turn boundary and return its sequence number.
    pub fn post(&mut self, event: HostEvent<R>) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.inbox.push_back((seq, event));
        seq
    }

    /// Posted completions refused at delivery since the last call.
    pub fn take_refused(&mut self) -> Vec<Refused> {
        std::mem::take(&mut self.refused)
    }

    /// Whether `key`'s decision is still pending.
    #[must_use]
    pub fn is_pending(&self, key: WaitKey) -> bool {
        self.task(key.task)
            .is_ok_and(|t| t.state == TaskState::Parked && t.generation == key.generation)
    }

    /// Settle a parked decision now and append its task in this event's wake order.
    fn settle(&mut self, key: WaitKey, resume: Resume<R>) -> Result<(), Stale> {
        if !self.is_pending(key) {
            return Err(Stale(key));
        }
        let task = self.task_mut(key.task).map_err(|_| Stale(key))?;
        task.state = TaskState::Ready;
        task.resume = Some(resume);
        self.woken.push(key.task);
        Ok(())
    }

    /// Append the tasks woken by one event in creation order (§9.3 tie rule).
    fn flush(&mut self) {
        let mut woken = std::mem::take(&mut self.woken);
        woken.sort_unstable();
        woken.dedup();
        self.ready.extend(woken);
    }

    /// Answer an accepted submission ([`Resume::Received::reply_to`]) in one
    /// nonblocking transition.
    ///
    /// # Errors
    ///
    /// [`Stale`] if the submitter's decision is no longer pending (it was cancelled
    /// after acceptance): the reply is abandoned, never retried (§9.4.2).
    pub fn reply(&mut self, to: WaitKey, value: R) -> Result<(), Stale> {
        self.settle(to, Resume::Value { branch: 0, value })?;
        self.flush();
        Ok(())
    }

    // ----- cancellation ----------------------------------------------------------

    /// Request cancellation of `task` and its descendants now (not at a turn
    /// boundary: use [`HostEvent::Cancel`] for external requests). A parked task's
    /// decision is withdrawn and it resumes with [`Resume::Cancelled`]; a ready or
    /// running task observes it through [`Self::take_cancellation`] or at its next
    /// wait. Wakeups follow creation order.
    pub fn cancel(&mut self, task: TaskId) {
        self.request_cancel(task);
        self.flush();
    }

    /// Cancel every live child of `scope` (the owner failed or was cancelled).
    ///
    /// # Errors
    ///
    /// [`Misuse::Unknown`] for a closed scope.
    pub fn cancel_scope(&mut self, scope: ScopeId) -> Result<(), Misuse> {
        let children = self.scope(scope)?.children.clone();
        for child in children {
            self.request_cancel(child);
        }
        self.flush();
        Ok(())
    }

    fn request_cancel(&mut self, root: TaskId) {
        let mut work = vec![root];
        while let Some(id) = work.pop() {
            let Ok(task) = self.task_mut(id) else { continue };
            if task.state == TaskState::Done || task.cancel != Cancel::None {
                continue;
            }
            task.cancel = Cancel::Requested;
            let parked = task.state == TaskState::Parked;
            if parked {
                task.cancel = Cancel::Delivered;
                task.generation = task.generation.wrapping_add(1);
                task.state = TaskState::Ready;
                task.resume = Some(Resume::Cancelled);
            }
            let scopes = task.scopes.clone();
            if parked {
                self.woken.push(id);
            }
            for scope in scopes {
                if let Ok(s) = self.scope(scope) {
                    work.extend(s.children.iter().rev());
                }
            }
        }
    }

    /// Deliver a pending cancellation request to a running task at a logical
    /// preemption point, once: `true` means unwind now.
    pub fn take_cancellation(&mut self, task: TaskId) -> bool {
        match self.task_mut(task) {
            Ok(t) if t.cancel == Cancel::Requested => {
                t.cancel = Cancel::Delivered;
                true
            }
            _ => false,
        }
    }

    // ----- scopes ----------------------------------------------------------------

    fn scope(&self, id: ScopeId) -> Result<&Scope<R>, Misuse> {
        self.scopes.get(id.0 as usize).and_then(Option::as_ref).ok_or(Misuse::Unknown)
    }

    fn scope_mut(&mut self, id: ScopeId) -> Result<&mut Scope<R>, Misuse> {
        self.scopes.get_mut(id.0 as usize).and_then(Option::as_mut).ok_or(Misuse::Unknown)
    }

    /// Open a task scope owned by the current task.
    ///
    /// # Errors
    ///
    /// [`Misuse::NoCurrentTask`].
    pub fn open_scope(&mut self) -> Result<ScopeId, Misuse> {
        let owner = self.current_id()?;
        let id = ScopeId(index(self.scopes.len()));
        self.scopes.push(Some(Scope {
            owner,
            children: Vec::new(),
            live: 0,
            closing: None,
            report: ScopeReport::default(),
        }));
        self.task_mut(owner)?.scopes.push(id);
        Ok(id)
    }

    /// Fork a child into `scope` and append it to the ready queue; the current task
    /// (the scope's owner) keeps running. The child's path is the owner's path
    /// extended by the owner's fork count.
    ///
    /// # Errors
    ///
    /// [`Misuse::NoCurrentTask`], [`Misuse::Unknown`], [`Misuse::NotScopeOwner`].
    pub fn fork(&mut self, scope: ScopeId, fiber: F) -> Result<TaskId, Misuse> {
        let owner = self.current_id()?;
        if self.scope(scope)?.owner != owner {
            return Err(Misuse::NotScopeOwner);
        }
        let parent = self.task_mut(owner)?;
        let path = parent.path.child(parent.forks);
        parent.forks += 1;
        let id = self.spawn(path, Some(scope), fiber);
        let s = self.scope_mut(scope)?;
        s.children.push(id);
        s.live += 1;
        Ok(id)
    }

    /// Close the current task's innermost scope. With children still live the owner
    /// parks until the last one exits (normal exit waits for unjoined children, §9
    /// rule 3); afterwards the scope is gone and its exited children are reclaimed.
    ///
    /// # Errors
    ///
    /// [`Misuse::NoCurrentTask`], [`Misuse::NotScopeOwner`],
    /// [`Misuse::NotInnermostScope`].
    pub fn close_scope(&mut self, scope: ScopeId) -> Result<Close<R>, Misuse> {
        let owner = self.current_id()?;
        if self.scope(scope)?.owner != owner {
            return Err(Misuse::NotScopeOwner);
        }
        if self.task(owner)?.scopes.last() != Some(&scope) {
            return Err(Misuse::NotInnermostScope);
        }
        if self.scope(scope)?.live > 0 {
            let key = self.park(owner)?;
            self.scope_mut(scope)?.closing = Some(key);
            return Ok(Close::Waiting(key));
        }
        let s =
            self.scopes.get_mut(scope.0 as usize).and_then(Option::take).ok_or(Misuse::Unknown)?;
        for child in s.children {
            if let Some(slot) = self.tasks.get_mut(child.0 as usize) {
                *slot = None;
            }
        }
        self.task_mut(owner)?.scopes.pop();
        Ok(Close::Done(s.report))
    }

    fn park(&mut self, id: TaskId) -> Result<WaitKey, Misuse> {
        let task = self.task_mut(id)?;
        task.generation = task.generation.wrapping_add(1);
        task.state = TaskState::Parked;
        let key = WaitKey { task: id, generation: task.generation };
        self.current = None;
        Ok(key)
    }

    /// End the current task with `exit` and return its fiber. Wakes its observers and,
    /// in its scope, records a failure or cancellation, cancels live siblings on
    /// failure (§9 rule 4) and wakes a closing owner once no child is live — all as one
    /// event.
    ///
    /// # Errors
    ///
    /// [`Misuse::NoCurrentTask`], [`Misuse::ScopeStillOpen`].
    pub fn exit_current(&mut self, exit: Exit<R>) -> Result<F, Misuse> {
        let id = self.current_id()?;
        let task = self.task_mut(id)?;
        if !task.scopes.is_empty() {
            return Err(Misuse::ScopeStillOpen);
        }
        task.state = TaskState::Done;
        let fiber = task.fiber.take().ok_or(Misuse::Unknown)?;
        let joiners = std::mem::take(&mut task.joiners);
        let (path, scope) = (task.path.clone(), task.scope);
        task.exit = Some(exit.clone());
        self.current = None;
        for (key, branch) in joiners {
            // A joiner that moved on (another branch won, or it was cancelled) is stale.
            let _ = self.settle(key, Resume::Joined { branch, exit: exit.clone() });
        }
        if let Some(scope) = scope {
            let s = self.scope_mut(scope)?;
            s.live -= 1;
            let siblings = match exit {
                Exit::Failure(error) => {
                    s.report.failures.push((path, error));
                    s.children.clone()
                }
                Exit::Cancelled => {
                    s.report.cancelled.push(path);
                    Vec::new()
                }
                Exit::Success(_) => Vec::new(),
            };
            let closing = if s.live == 0 { s.closing.take() } else { None };
            for sibling in siblings {
                self.request_cancel(sibling);
            }
            if let Some(key) = closing {
                let _ = self.settle(key, Resume::ScopeSettled);
            }
        }
        self.flush();
        Ok(fiber)
    }

    // ----- mailboxes -------------------------------------------------------------

    /// Create an open mailbox.
    pub fn open_mailbox(&mut self) -> MailboxId {
        let id = MailboxId(index(self.mailboxes.len()));
        self.mailboxes.push(Mailbox { open: true, submissions: Vec::new(), receivers: Vec::new() });
        id
    }

    fn mailbox(&self, id: MailboxId) -> Result<&Mailbox<R>, Misuse> {
        self.mailboxes.get(id.0 as usize).ok_or(Misuse::Unknown)
    }

    /// Stop admission (actor shutdown): later submissions fail with
    /// [`Misuse::MailboxClosed`]. Returns the reply addresses of queued submissions,
    /// which are dropped unaccepted, so that the caller can release their waiters.
    ///
    /// # Errors
    ///
    /// [`Misuse::Unknown`].
    pub fn close_mailbox(&mut self, id: MailboxId) -> Result<Vec<WaitKey>, Misuse> {
        let mailbox = self.mailboxes.get_mut(id.0 as usize).ok_or(Misuse::Unknown)?;
        mailbox.open = false;
        let queued = std::mem::take(&mut mailbox.submissions);
        Ok(queued.into_iter().filter_map(|s| s.reply_to).filter(|k| self.is_pending(*k)).collect())
    }

    /// Submissions still eligible for acceptance (withdrawn ones excluded).
    ///
    /// # Errors
    ///
    /// [`Misuse::Unknown`].
    pub fn queued(&self, id: MailboxId) -> Result<usize, Misuse> {
        let mailbox = self.mailbox(id)?;
        Ok(mailbox
            .submissions
            .iter()
            .filter(|s| s.reply_to.is_none_or(|k| self.is_pending(k)))
            .count())
    }

    // ----- coordinate --------------------------------------------------------------

    /// Begin one serialized transition for the current task's fresh decision (§9.5.3).
    /// Nothing changes until [`Transition::commit`]; dropping the transition aborts it.
    ///
    /// # Errors
    ///
    /// [`Misuse::NoCurrentTask`].
    pub fn coordinate(&mut self) -> Result<Transition<'_, F, R>, Misuse> {
        let id = self.current_id()?;
        let generation = self.task(id)?.generation.wrapping_add(1);
        Ok(Transition {
            me: WaitKey { task: id, generation },
            sched: self,
            own: None,
            settlements: Vec::new(),
            taken: Vec::new(),
            taken_receivers: Vec::new(),
            submissions: Vec::new(),
            receivers: Vec::new(),
            joins: Vec::new(),
        })
    }

    /// Visit every value the scheduler keeps alive, for the heap's collector: live
    /// fibers (parked ones included) and retained values.
    pub fn for_each_root(&self, mut visit: impl FnMut(Root<'_, F, R>)) {
        fn resume_values<R>(r: &Resume<R>, visit: &mut impl FnMut(&R)) {
            match r {
                Resume::Value { value, .. } | Resume::Received { value, .. } => visit(value),
                Resume::Joined { exit, .. } => exit_values(exit, visit),
                Resume::ScopeSettled | Resume::Cancelled => {}
            }
        }
        fn exit_values<R>(e: &Exit<R>, visit: &mut impl FnMut(&R)) {
            if let Exit::Success(v) | Exit::Failure(v) = e {
                visit(v);
            }
        }
        for task in self.tasks.iter().flatten() {
            if let Some(f) = &task.fiber {
                visit(Root::Fiber(f));
            }
            let mut value = |v: &R| visit(Root::Value(v));
            if let Some(r) = &task.resume {
                resume_values(r, &mut value);
            }
            if let Some(e) = &task.exit {
                exit_values(e, &mut value);
            }
        }
        for scope in self.scopes.iter().flatten() {
            for (_, v) in &scope.report.failures {
                visit(Root::Value(v));
            }
        }
        for mailbox in &self.mailboxes {
            for s in &mailbox.submissions {
                visit(Root::Value(&s.value));
            }
        }
        for (_, event) in &self.inbox {
            if let HostEvent::Complete { value, .. } = event {
                visit(Root::Value(value));
            }
        }
    }
}

/// One serialized transition of the current task (§9.5.3): it can read the
/// synchronization state, stage settlements and register the task's fresh decision.
/// Reads see staged changes. [`Self::commit`] publishes everything at once; dropping
/// the transition publishes nothing (a failed preparation discards staged wakeups,
/// and every registration stays as it was). Offer a choice's leaves in depth-first
/// list order: once a leaf settles the decision, later leaves do nothing.
///
/// The borrow of the scheduler is the "coordination authority": it ends with the
/// transition, and nothing in it runs user code or suspends.
#[derive(Debug)]
pub struct Transition<'s, F, R> {
    sched: &'s mut Scheduler<F, R>,
    me: WaitKey,
    own: Option<Resume<R>>,
    settlements: Vec<(WaitKey, Resume<R>)>,
    /// Indices into committed submission queues consumed by this transition.
    taken: Vec<(MailboxId, usize)>,
    /// Indices into committed receiver queues paired by this transition.
    taken_receivers: Vec<(MailboxId, usize)>,
    submissions: Vec<(MailboxId, Submission<R>)>,
    receivers: Vec<(MailboxId, u32)>,
    joins: Vec<(TaskId, u32)>,
}

impl<F, R: Clone> Transition<'_, F, R> {
    /// The current task's decision for this transition.
    #[must_use]
    pub const fn decision(&self) -> WaitKey {
        self.me
    }

    /// Whether `key` is still pending, counting settlements staged so far.
    #[must_use]
    pub fn is_pending(&self, key: WaitKey) -> bool {
        if key == self.me {
            return self.own.is_none();
        }
        self.sched.is_pending(key) && !self.settlements.iter().any(|(k, _)| *k == key)
    }

    /// Whether the current decision has settled in this transition.
    #[must_use]
    pub const fn settled(&self) -> bool {
        self.own.is_some()
    }

    /// Stage settling `key` (the current decision or a parked one).
    ///
    /// # Errors
    ///
    /// [`Stale`] if it is no longer pending.
    pub fn settle(&mut self, key: WaitKey, resume: Resume<R>) -> Result<(), Stale> {
        if !self.is_pending(key) {
            return Err(Stale(key));
        }
        if key == self.me {
            self.own = Some(resume);
        } else {
            self.settlements.push((key, resume));
        }
        Ok(())
    }

    /// Offer a receive from `mailbox` as alternative `branch`. Takes the oldest
    /// eligible submission (skipping withdrawn ones and the decision's own) and settles
    /// the decision with it; otherwise registers the decision as a receiver. Does
    /// nothing once the decision settled. Returns whether this leaf won.
    ///
    /// # Errors
    ///
    /// [`Misuse::Unknown`].
    pub fn receive(&mut self, mailbox: MailboxId, branch: u32) -> Result<bool, Misuse> {
        if self.settled() {
            return Ok(false);
        }
        let queue = &self.sched.mailbox(mailbox)?.submissions;
        let found = queue.iter().enumerate().find(|(i, s)| {
            !self.taken.contains(&(mailbox, *i))
                && s.reply_to.is_none_or(|k| k != self.me && self.is_pending(k))
        });
        if let Some((i, s)) = found {
            let resume = Resume::Received { branch, value: s.value.clone(), reply_to: s.reply_to };
            self.taken.push((mailbox, i));
            self.own = Some(resume);
            return Ok(true);
        }
        self.receivers.push((mailbox, branch));
        Ok(false)
    }

    /// Submit `value` to `mailbox`: hand it to the oldest pending receiver (settling
    /// that receiver here), or queue it. With `reply`, the current decision is its
    /// reply address: commit to park until [`Scheduler::reply`]. A queued submission
    /// with a reply address is withdrawn if that decision goes stale before
    /// acceptance. Submitting is not a choice leaf and never settles the current
    /// decision.
    ///
    /// # Errors
    ///
    /// [`Misuse::Unknown`], [`Misuse::MailboxClosed`].
    pub fn submit(&mut self, mailbox: MailboxId, value: R, reply: bool) -> Result<(), Misuse> {
        let reply_to = reply.then_some(self.me);
        let mb = self.sched.mailbox(mailbox)?;
        if !mb.open {
            return Err(Misuse::MailboxClosed);
        }
        let found = mb.receivers.iter().enumerate().find(|(i, (k, _))| {
            !self.taken_receivers.contains(&(mailbox, *i)) && *k != self.me && self.is_pending(*k)
        });
        if let Some((i, &(key, branch))) = found {
            self.taken_receivers.push((mailbox, i));
            self.settlements.push((key, Resume::Received { branch, value, reply_to }));
        } else {
            self.submissions.push((mailbox, Submission { value, reply_to }));
        }
        Ok(())
    }

    /// Offer observation of `task`'s exit as alternative `branch` (§9.5.1 primitive
    /// offer). Observing neither starts nor cancels the task, and does not discharge
    /// its scope's accounting of a failure (§9.5.2). Returns whether this leaf won.
    ///
    /// # Errors
    ///
    /// [`Misuse::Unknown`] for a reclaimed task.
    pub fn join(&mut self, task: TaskId, branch: u32) -> Result<bool, Misuse> {
        if self.settled() {
            return Ok(false);
        }
        if let Some(exit) = &self.sched.task(task)?.exit {
            self.own = Some(Resume::Joined { branch, exit: exit.clone() });
            return Ok(true);
        }
        self.joins.push((task, branch));
        Ok(false)
    }

    /// Publish the transition. If the decision settled, the task continues its turn
    /// with the answer and is not enqueued. Otherwise its registrations are installed
    /// and it parks — unless a cancellation request is pending and undelivered, in
    /// which case the whole transition is withdrawn (nothing published, nothing
    /// consumed) and the task continues with [`Resume::Cancelled`].
    pub fn commit(self) -> Coordinated<R> {
        let me = self.me;
        if self.own.is_none() && self.sched.take_cancellation(me.task) {
            return Coordinated::Immediate(Resume::Cancelled);
        }
        match self.publish(true) {
            Some(resume) => Coordinated::Immediate(resume),
            None => Coordinated::Parked(me),
        }
    }

    /// Publish the transition without waiting (a reply, an external delivery): staged
    /// settlements and submissions take effect, the task keeps running, and its own
    /// registrations are dropped. Returns the decision's answer if a leaf settled it.
    pub fn publish_nonblocking(self) -> Option<Resume<R>> {
        self.publish(false)
    }

    fn publish(self, wait: bool) -> Option<Resume<R>> {
        let Self {
            sched,
            me,
            own,
            settlements,
            taken,
            taken_receivers,
            submissions,
            receivers,
            joins,
        } = self;
        // Consume taken entries, highest index first so indices stay valid.
        let mut taken = taken;
        taken.sort_unstable_by(|a, b| b.cmp(a));
        for (mb, i) in taken {
            sched.mailboxes[mb.0 as usize].submissions.remove(i);
        }
        let mut taken_receivers = taken_receivers;
        taken_receivers.sort_unstable_by(|a, b| b.cmp(a));
        for (mb, i) in taken_receivers {
            sched.mailboxes[mb.0 as usize].receivers.remove(i);
        }
        for (mb, s) in submissions {
            if s.reply_to.is_none() || wait && own.is_none() {
                sched.mailboxes[mb.0 as usize].submissions.push(s);
            }
        }
        for (key, resume) in settlements {
            // Checked against the same state while staging; cannot be stale here.
            let _ = sched.settle(key, resume);
        }
        let parks = wait && own.is_none();
        if parks {
            for (mb, branch) in receivers {
                sched.mailboxes[mb.0 as usize].receivers.push((me, branch));
            }
            for (task, branch) in joins {
                if let Ok(t) = sched.task_mut(task) {
                    t.joiners.push((me, branch));
                }
            }
        }
        if let Ok(task) = sched.task_mut(me.task) {
            task.generation = me.generation;
            if parks {
                task.state = TaskState::Parked;
                sched.current = None;
            }
        }
        // Drop withdrawn registrations so queues hold only live entries.
        for mb in &mut sched.mailboxes {
            let tasks = &sched.tasks;
            let live = |k: &WaitKey| {
                tasks
                    .get(k.task.0 as usize)
                    .and_then(Option::as_ref)
                    .is_some_and(|t| t.state == TaskState::Parked && t.generation == k.generation)
            };
            mb.receivers.retain(|(k, _)| live(k));
            mb.submissions.retain(|s| s.reply_to.is_none_or(|k| live(&k)));
        }
        sched.flush();
        own
    }
}
