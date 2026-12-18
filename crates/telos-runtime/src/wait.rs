//! Selective waiting (spec §9.5; provisional host provider).
//!
//! `Effect.perform` of a prelude `Wait.Choose` or `Wait.Map` description interprets the
//! request tree as one decision of the invoking task:
//!
//! - The tree is flattened depth-first, in list order, into branches: a primitive
//!   leaf (`Wait.Sleep(seconds)`, `Wait.Receive(source)`) with the `Map` transforms
//!   above it, innermost first. Nothing is registered while the description is built.
//! - The task parks on one fresh scheduler decision and every leaf becomes an
//!   outstanding host request, in branch order, with the task's path. The host owns
//!   time and message sources: it answers a `Sleep` to fire its timer and a
//!   `Receive` with the next message.
//! - The first answer the host delivers settles the decision (§9.3 orders host
//!   deliveries; leaves enabled in the same check would win in branch order, which a
//!   host-only provider never sees). Its siblings are withdrawn at once and a later
//!   answer to one of them is refused, so a losing `Receive` consumes nothing.
//! - The winner's transforms run in the waiting task afterwards, innermost first; a
//!   losing transform never runs.
//! - Cancelling the task withdraws every leaf. The empty choice issues no request and
//!   waits until cancelled (a run with nothing else to do is then deadlocked).
//!
//! Only the host provides these choices: invoking one under an installed `Wait`
//! implementation is a defect (§9.5.2 restricts installation to trusted providers).

use telos_core::{Diagnostic, Span};

use crate::builtins::BuiltinFrame;
use crate::codes;
use crate::handlers::{self, WaitNode};
use crate::machine::{Frame, Machine, defect};
use crate::scheduler::Coordinated;
use crate::tasks::{self, HostWait, TaskRequest};
use crate::value::Value;

/// One alternative of a decision.
struct Branch {
    /// The primitive request (a description).
    leaf: Value,
    request: handlers::HostRequest,
    /// The transforms above it, innermost first.
    transforms: Vec<Value>,
}

fn flatten(root: Value, site: Option<Span>) -> Result<Vec<Branch>, Diagnostic> {
    let bad = |what: String| defect(codes::TYPE_MISMATCH, what, site);
    let mut out = Vec::new();
    // (node, transforms outermost first)
    let mut work = vec![(root, Vec::new())];
    while let Some((node, above)) = work.pop() {
        match handlers::wait_node(&node) {
            Some(WaitNode::Choose(list)) => {
                let Value::List(items) = &list else {
                    return Err(bad("Wait.Choose expects a list of Wait requests".into()));
                };
                for item in items.items().iter().rev() {
                    work.push((item.clone(), above.clone()));
                }
            }
            Some(WaitNode::Map(request, transform)) => {
                let mut inner = above;
                inner.push(transform);
                work.push((request, inner));
            }
            Some(WaitNode::Leaf(request)) => {
                if &*request.op == "Sleep"
                    && !matches!(request.args.first(), Some(Value::Int(n)) if !n.is_negative())
                {
                    return Err(bad("Wait.Sleep expects a non-negative number of seconds".into()));
                }
                let mut transforms = above;
                transforms.reverse();
                out.push(Branch { leaf: node, request, transforms });
            }
            None => {
                return Err(bad(format!(
                    "A Wait choice holds {}, which is not a Wait request",
                    crate::value::format_value(&node)
                )));
            }
        }
    }
    Ok(out)
}

/// `Effect.perform(request)` of a `Wait.Choose` or `Wait.Map` description.
pub(crate) fn invoke(
    m: &mut Machine,
    request: Value,
    site: Option<Span>,
    _capture: bool,
) -> Result<(), Diagnostic> {
    if handlers::wait_installed(m) {
        return Err(defect(
            codes::CONTROL,
            "Wait.Choose and Wait.Map are served by the host's provider; an installed Wait implementation cannot serve them (provisional, §9.5.2)",
            site,
        ));
    }
    let branches = flatten(request, site)?;
    tasks::ensure(m)?;
    let t = tasks::tasks(m)?;
    let task = t.current.ok_or_else(|| tasks::misuse("no current task"))?;
    let key = match t.sched.park_current().map_err(tasks::misuse)? {
        Coordinated::Parked(key) => key,
        Coordinated::Immediate(_) => {
            // Cancelled before it could wait: nothing is registered.
            tasks::start_cancel(m);
            return Ok(());
        }
    };
    let path = t.sched.path(task).cloned().ok_or_else(|| tasks::misuse("task without a path"))?;
    let mut leaves = Vec::with_capacity(branches.len());
    let mut transforms = Vec::with_capacity(branches.len());
    for (i, b) in branches.into_iter().enumerate() {
        let id = t.next_request;
        t.next_request += 1;
        let branch = u32::try_from(i).map_err(|_| tasks::misuse("too many alternatives"))?;
        t.host.push(HostWait { id, key, task, branch, leaf: Some(b.leaf.clone()) });
        t.issued.push(TaskRequest { id, path: path.clone(), request: b.request });
        leaves.push(b.leaf);
        transforms.push(b.transforms);
    }
    m.push(Frame::Builtin(Box::new(BuiltinFrame::Wait { leaves, transforms })));
    tasks::park_registers(m)
}

/// Whether the current task is waiting on a decision.
pub(crate) fn waiting(m: &Machine) -> bool {
    matches!(
        m.frames.len().checked_sub(1).and_then(|top| m.frames.get(top)),
        Some(Frame::Builtin(b)) if matches!(&**b, BuiltinFrame::Wait { .. })
    )
}

/// Alternative `branch` won with `value`: run its transforms, innermost first.
pub(crate) fn wake(m: &mut Machine, branch: u32, value: Value) -> Result<(), Diagnostic> {
    let Some(Frame::Builtin(b)) = m.frames.pop() else {
        return Err(tasks::misuse("no decision to wake"));
    };
    let BuiltinFrame::Wait { mut transforms, .. } = *b else {
        return Err(tasks::misuse("no decision to wake"));
    };
    let i = usize::try_from(branch).map_err(|_| tasks::misuse("bad branch"))?;
    if i >= transforms.len() {
        return Err(tasks::misuse("bad branch"));
    }
    let chain = transforms.swap_remove(i);
    for f in chain.into_iter().rev() {
        m.push(Frame::Builtin(Box::new(BuiltinFrame::WaitMap { f })));
    }
    m.give(value);
    Ok(())
}
