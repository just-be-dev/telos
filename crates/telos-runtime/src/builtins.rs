//! Prelude functions the runtime implements: `List.each`, `List.map` and `boundary`
//! (provisional: audit decision P6), `List.filled`, `List.get` and `List.length`
//! (§5.3.1, in [`lists`](crate::lists)), and the traversal views `Range.by`,
//! `reversed` and `String.scalars` (§2.3.8).
//!
//! Each runs its callbacks through ordinary frames, so a long list or a deep
//! `boundary` takes no native stack. `boundary(f)` calls `f` with an exit function;
//! calling it unwinds to that `boundary`'s frame, which completes with the exit's
//! argument (§7.1). An exit called after its `boundary` completed is a defect.
//!
//! `bracket(acquire, release, use)` (provisional: audit decision P4) is the cleanup
//! primitive: after a successful acquire, release runs exactly once on every exit of
//! `use` (a value, a failure, a transfer such as a `boundary` exit, a discarded
//! continuation or cancellation), innermost first (§7, §7.1, §9.1). A release is
//! masked: cancellation requested while one runs waits until it completes. A failing
//! release is the result when `use` succeeded; otherwise it is kept as a secondary
//! cause of the run's exit report (§9.1, §13.4).

use std::rc::Rc;

use telos_core::{Diagnostic, Span};
use telos_ir::{FixedInt, FixedOp};

use crate::codes;
use crate::handlers::{self, Ctx};
use crate::heap::Tracer;
use crate::ir::NodeId;
use crate::machine::{Env, Frame, Machine, Transfer, defect};
use crate::scheduler::{ScopeId, TaskId};
use crate::value::{Tuple, Value, format_value};

/// A prelude function value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Builtin {
    /// `List.each(list, f)`.
    ListEach,
    /// `List.map(list, f)`.
    ListMap,
    /// `List.filled(count, value)` (§5.3.1).
    ListFilled,
    /// `List.get(list, index)` (§5.3.1).
    ListGet,
    /// `List.length(list)` (§5.3.1).
    ListLength,
    /// `Range.by(range, step)` (§2.3.8).
    RangeBy,
    /// `String.scalars(text)` (§2.3.8).
    StringScalars,
    /// The start of a standard traversal (`std/iterate`, iteration design D.9).
    TraversalStart,
    /// The step of a standard traversal.
    TraversalStep,
    /// The start of a standard reverse traversal (`Reverse`, §2.3.8).
    ReverseStart,
    /// The step of a standard reverse traversal.
    ReverseStep,
    /// `boundary(f)`.
    Boundary,
    /// `Effect.perform(request)` (spec §5.9).
    EffectPerform,
    /// Invoke through an abstract interface parameter.
    Perform,
    /// `bracket(acquire, release, use)` (provisional: audit decision P4).
    Bracket,
    /// The exit function of the `boundary` frame with this id.
    Exit(u64),
    /// `error caused_by cause` (§8.5): yields `error`; the cause is diagnostic only.
    /// Produced by lowering, never named by a program.
    CausedBy,
    /// `Task.scope(f)` (§9.1, provisional API).
    TaskScope,
    /// `Task.Fork(f)` (`None`: the current task's innermost scope) or `tasks.Fork(f)`.
    TaskFork(Option<ScopeId>),
    /// A task handle, `Task<T>`; `handle.Join` waits for it.
    TaskHandle(TaskId),
    /// The scope value a one-parameter `Task.scope` callback receives.
    TaskScopeValue(ScopeId),
    /// A function of an integer type (§2.3.9), as `UInt8.wrapping_add`; `None`: of `Int`.
    Fixed(Option<FixedInt>, FixedOp),
    /// `actor(implementation, f)` (§9.4, provisional API).
    Actor,
    /// `seconds(n)` (§9.5, provisional): a duration of `n` seconds of the host's time,
    /// represented by `n` itself.
    Seconds,
}

impl Builtin {
    /// The `List.<name>` function, if the prelude has one.
    pub(crate) fn list_function(name: &str) -> Option<Self> {
        match name {
            "each" => Some(Self::ListEach),
            "map" => Some(Self::ListMap),
            "filled" => Some(Self::ListFilled),
            "get" => Some(Self::ListGet),
            "length" => Some(Self::ListLength),
            _ => None,
        }
    }

    /// The `Range.<name>` function, if the prelude has one.
    pub(crate) fn range_function(name: &str) -> Option<Self> {
        (name == "by").then_some(Self::RangeBy)
    }

    /// The `String.<name>` function, if the prelude has one.
    pub(crate) fn string_function(name: &str) -> Option<Self> {
        (name == "scalars").then_some(Self::StringScalars)
    }

    /// The function `name` of the integer type `owner`, if they name one (§2.3.9).
    pub(crate) fn integer_function(owner: &str, name: &str) -> Option<Self> {
        let op = FixedOp::named(name)?;
        if matches!(owner, "Int" | "BigInt") {
            return (op == FixedOp::From).then_some(Self::Fixed(None, op));
        }
        FixedInt::named(owner).map(|t| Self::Fixed(Some(t), op))
    }

    /// How the value prints: `<fn List.each>`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::ListEach => "List.each",
            Self::ListMap => "List.map",
            Self::ListFilled => "List.filled",
            Self::ListGet => "List.get",
            Self::ListLength => "List.length",
            Self::RangeBy => "Range.by",
            Self::StringScalars => "String.scalars",
            Self::Fixed(_, op) => op.name(),
            Self::TraversalStart => "iterate_start",
            Self::TraversalStep => "iterate_step",
            Self::ReverseStart => "reverse_start",
            Self::ReverseStep => "reverse_step",
            Self::Boundary => "boundary",
            Self::EffectPerform | Self::Perform => "Effect.perform",
            Self::Bracket => "bracket",
            Self::Exit(_) => "exit",
            Self::CausedBy => "caused_by",
            Self::TaskScope => "Task.scope",
            Self::TaskFork(_) => "Task.Fork",
            Self::TaskHandle(_) => "task",
            Self::TaskScopeValue(_) => "task scope",
            Self::Actor => "actor",
            Self::Seconds => "seconds",
        }
    }

    /// The number of arguments.
    pub(crate) fn arity(&self) -> usize {
        match self {
            Self::ListEach | Self::ListMap | Self::ListFilled | Self::ListGet => 2,
            Self::RangeBy => 2,
            Self::ListLength | Self::StringScalars => 1,
            Self::Fixed(_, op) => op.arity(),
            Self::TraversalStart | Self::ReverseStart => 1,
            Self::TraversalStep | Self::ReverseStep => 2,
            Self::Boundary
            | Self::Exit(_)
            | Self::EffectPerform
            | Self::Perform
            | Self::Seconds => 1,
            Self::TaskScope | Self::TaskFork(_) => 1,
            Self::TaskHandle(_) | Self::TaskScopeValue(_) => 0,
            Self::CausedBy | Self::Actor => 2,
            Self::Bracket => 3,
        }
    }
}

/// A running prelude function.
#[derive(Debug)]
pub(crate) enum BuiltinFrame {
    /// `List.each` or `List.map` has called `f` on the item before `next`; `out` holds
    /// `List.map`'s results so far.
    Each { f: Value, list: Rc<Tuple>, next: usize, out: Option<Vec<Value>> },
    /// The body of `boundary` whose exit has this id.
    Boundary { id: u64 },
    /// `bracket`'s acquire is running.
    Acquire { release: Value, body: Value },
    /// `bracket`'s use is running on `resource`: whatever leaves this frame runs
    /// `release(resource)` first. `wrap`: the acquire could fail, so the result is a
    /// `Result`.
    Bracket { release: Value, resource: Value, wrap: bool },
    /// A release is running (masked from cancellation); `next` continues after it.
    Release { next: Next, wrap: bool },
    /// The callback of `Task.scope` is running; `closing`: it finished with this and
    /// the scope waits for its children (§9 rule 3).
    TaskScope { scope: ScopeId, closing: Option<Next> },
    /// The bottom of a forked task's stack: its callback's value is its exit.
    TaskBase,
    /// A forked task that has not started: calls `f` when first resumed.
    TaskStart { f: Value },
    /// The bottom of a discarded continuation put back on the stack to unwind its
    /// cleanup ([`Transfer::Discard`] stops here); `next` continues after it.
    Unwound { next: Next },
    /// `actor(implementation, f)` (§9.4): the owner task runs in the private `scope`.
    Actor(crate::actors::Wrapper),
    /// An actor's owner that has not started: installs `config` when first resumed.
    ActorStart { config: Value, service: crate::actors::Service },
    /// An actor's service loop waits for the next call or the stop signal.
    ActorServe { service: crate::actors::Service },
    /// An actor's operation is running; its answer goes to `to`.
    ActorReply { to: Option<crate::scheduler::WaitKey>, service: crate::actors::Service },
    /// A caller waits for an actor's reply.
    ActorCall { capture: bool },
    /// A task waits on a `Wait` decision (§9.5): per alternative its primitive
    /// request and its transforms, innermost first ([`crate::wait`]).
    Wait { leaves: Vec<Value>, transforms: Vec<Vec<Value>> },
    /// A won alternative's transform `f` applies to the value it receives.
    WaitMap { f: Value },
}

/// How a run continues once a release or a discard has finished.
#[derive(Debug)]
pub(crate) enum Next {
    /// `use` returned this value: it is the bracket's result.
    Value(Value),
    /// Deliver this value in handler context `ctx` (a clause that discarded its
    /// continuation).
    Give { value: Value, capture: bool, ctx: Ctx },
    /// Evaluate a clause after its wildcard continuation has been discarded.
    Eval { node: NodeId, env: Env, ctx: Ctx },
    /// Continue this control transfer.
    Transfer(Transfer),
    /// Continue unwinding this expected error.
    Fail(Value),
}

impl Next {
    pub(crate) fn trace(&self, t: &mut Tracer) {
        match self {
            Self::Value(v) | Self::Fail(v) | Self::Give { value: v, .. } => t.value(v),
            Self::Transfer(tr) => crate::machine::trace_transfer(tr, t),
            Self::Eval { env, ctx, .. } => {
                t.env(*env);
                handlers::trace_ctx(ctx, t);
            }
        }
        if let Self::Give { ctx, .. } = self {
            handlers::trace_ctx(ctx, t);
        }
    }

    /// Continue with it.
    pub(crate) fn proceed(self, m: &mut Machine) {
        match self {
            Self::Value(v) => m.give(v),
            Self::Give { value, capture, ctx } => {
                m.handlers.ctx = ctx;
                m.give_checked(value, capture);
            }
            Self::Eval { node, env, ctx } => {
                m.handlers.ctx = ctx;
                m.eval_next(node, env, false);
            }
            Self::Transfer(t) => m.transfer(t),
            Self::Fail(e) => m.fail(e),
        }
    }
}

/// The payload of `Err(e)`, if `v` is one.
pub(crate) fn err_payload(v: &Value) -> Option<&Value> {
    match v {
        Value::Variant(var) if v.is_result() && var.tag() == "Err" => var.fields().first(),
        _ => None,
    }
}

/// The payload of `Ok(x)`, if `v` is one.
fn ok_payload(v: &Value) -> Option<&Value> {
    match v {
        Value::Variant(var) if v.is_result() && var.tag() == "Ok" => var.fields().first(),
        _ => None,
    }
}

/// Leave the `Bracket` frame of `resource` with `next`: run the release first.
pub(crate) fn release(
    m: &mut Machine,
    release: Value,
    resource: Value,
    wrap: bool,
    next: Next,
) -> Result<(), Diagnostic> {
    m.push(Frame::Builtin(Box::new(BuiltinFrame::Release { next, wrap })));
    m.apply(release, vec![resource], None, true)
}

/// Call `b` with `args`.
pub(crate) fn apply(
    m: &mut Machine,
    b: &Builtin,
    args: Vec<Value>,
    site: Option<Span>,
    capture: bool,
) -> Result<(), Diagnostic> {
    if args.len() != b.arity() {
        return Err(defect(
            codes::ARITY_MISMATCH,
            format!("{} expects {} argument(s), got {}", b.name(), b.arity(), args.len()),
            site,
        ));
    }
    let mut args = args.into_iter();
    let mut arg = || args.next().unwrap_or(Value::Unit);
    match b {
        Builtin::ListEach | Builtin::ListMap => {
            let list = match arg() {
                Value::List(list) => list,
                other => {
                    return Err(defect(
                        codes::TYPE_MISMATCH,
                        format!("{} expects a List, got {}", b.name(), format_value(&other)),
                        site,
                    ));
                }
            };
            let out = (*b == Builtin::ListMap).then(Vec::new);
            each(m, arg(), list, 0, out)
        }
        Builtin::ListFilled => {
            let (count, value) = (arg(), arg());
            let list = crate::lists::filled(&count, value, m.limits.max_list_items, site)?;
            m.give(list);
            Ok(())
        }
        Builtin::ListGet => {
            let (list, index) = (arg(), arg());
            let item = crate::lists::get(&list, &index, site)?;
            m.give(item);
            Ok(())
        }
        Builtin::ListLength => {
            let list = arg();
            let length = crate::lists::length(&list, site)?;
            m.give(length);
            Ok(())
        }
        Builtin::RangeBy => {
            let (range, step) = (arg(), arg());
            m.give(crate::views::range_by(&range, &step, site)?);
            Ok(())
        }
        Builtin::StringScalars => {
            let text = arg();
            m.give(crate::views::scalars(&text, site)?);
            Ok(())
        }
        Builtin::Fixed(t, op) => {
            let args: Vec<Value> = args.collect();
            m.give(crate::fixed::call(*t, *op, &args, site)?);
            Ok(())
        }
        Builtin::TraversalStart => {
            let source = arg();
            m.give(crate::views::traversal_start(&source, site)?);
            Ok(())
        }
        Builtin::TraversalStep => {
            let (source, state) = (arg(), arg());
            m.give(crate::views::traversal_step(&source, &state, site)?);
            Ok(())
        }
        Builtin::ReverseStart => {
            let source = arg();
            m.give(crate::views::reverse_start(&source, site)?);
            Ok(())
        }
        Builtin::ReverseStep => {
            let (source, state) = (arg(), arg());
            m.give(crate::views::reverse_step(&source, &state, site)?);
            Ok(())
        }
        Builtin::Boundary => {
            let id = m.next_boundary();
            m.push(Frame::Builtin(Box::new(BuiltinFrame::Boundary { id })));
            m.apply(arg(), vec![Value::Builtin(Builtin::Exit(id))], site, false)
        }
        Builtin::EffectPerform => crate::handlers::perform(m, arg(), site, capture),
        Builtin::Perform => crate::handlers::invoke_at(
            m,
            arg(),
            site,
            capture,
            Some(telos_ir::prelude::PERFORM_SLOT),
        ),
        Builtin::Bracket => {
            let (acquire, release, body) = (arg(), arg(), arg());
            m.push(Frame::Builtin(Box::new(BuiltinFrame::Acquire { release, body })));
            m.apply(acquire, vec![], site, true)
        }
        Builtin::Exit(id) => {
            m.transfer(Transfer::Exit { id: *id, value: arg() });
            Ok(())
        }
        Builtin::CausedBy => {
            m.give_checked(arg(), capture);
            Ok(())
        }
        Builtin::TaskScope => crate::tasks::scope(m, arg(), site),
        Builtin::Actor => {
            let (config, f) = (arg(), arg());
            crate::actors::start(m, config, f, site)
        }
        Builtin::TaskFork(scope) => crate::tasks::fork(m, *scope, arg(), site),
        Builtin::Seconds => match arg() {
            v @ Value::Int(_) => {
                m.give(v);
                Ok(())
            }
            other => Err(defect(
                codes::TYPE_MISMATCH,
                format!("seconds expects an Int, got {}", format_value(&other)),
                site,
            )),
        },
        Builtin::TaskHandle(_) | Builtin::TaskScopeValue(_) => {
            Err(defect(codes::NOT_CALLABLE, format!("{} is not callable", b.name()), site))
        }
    }
}

/// The value of a call of built-in `b` that runs no code and touches no machine
/// state, made without a machine transition (the register VM's calls); `None` for
/// any other built-in or a wrong number of arguments, which [`apply`] reports. Each
/// case is [`apply`]'s.
pub(crate) fn pure(
    b: &Builtin,
    args: &[Value],
    max_list_items: usize,
    site: Option<Span>,
) -> Option<Result<Value, Diagnostic>> {
    if args.len() != b.arity() {
        return None;
    }
    Some(match (b, args) {
        (Builtin::ListFilled, [count, value]) => {
            crate::lists::filled(count, value.clone(), max_list_items, site)
        }
        (Builtin::ListGet, [list, index]) => crate::lists::get(list, index, site),
        (Builtin::ListLength, [list]) => crate::lists::length(list, site),
        (Builtin::RangeBy, [range, step]) => crate::views::range_by(range, step, site),
        (Builtin::Fixed(t, op), args) => crate::fixed::call(*t, *op, args, site),
        (Builtin::StringScalars, [text]) => crate::views::scalars(text, site),
        (Builtin::TraversalStart, [source]) => crate::views::traversal_start(source, site),
        (Builtin::TraversalStep, [source, state]) => {
            crate::views::traversal_step(source, state, site)
        }
        (Builtin::ReverseStart, [source]) => crate::views::reverse_start(source, site),
        (Builtin::ReverseStep, [source, state]) => crate::views::reverse_step(source, state, site),
        _ => return None,
    })
}

/// Call `f` on item `next` of `list`, or complete.
fn each(
    m: &mut Machine,
    f: Value,
    list: Rc<Tuple>,
    next: usize,
    out: Option<Vec<Value>>,
) -> Result<(), Diagnostic> {
    let Some(item) = list.items().get(next).cloned() else {
        m.give(out.map_or(Value::Unit, Value::list));
        return Ok(());
    };
    let callee = f.clone();
    m.push(Frame::Builtin(Box::new(BuiltinFrame::Each { f, list, next: next + 1, out })));
    m.apply(callee, vec![item], None, false)
}

/// Continue `frame` with the value its callback produced.
pub(crate) fn resume(m: &mut Machine, frame: BuiltinFrame, value: Value) -> Result<(), Diagnostic> {
    match frame {
        BuiltinFrame::Each { f, list, next, mut out } => {
            if let Some(out) = &mut out {
                out.push(value);
            }
            each(m, f, list, next, out)
        }
        BuiltinFrame::Boundary { .. } => {
            m.give(value);
            Ok(())
        }
        BuiltinFrame::Acquire { release, body } => {
            // A failed acquire runs neither use nor release.
            if err_payload(&value).is_some() {
                m.give(value);
                return Ok(());
            }
            let (resource, wrap) = match ok_payload(&value) {
                Some(r) => (r.clone(), true),
                None => (value, false),
            };
            m.push(Frame::Builtin(Box::new(BuiltinFrame::Bracket {
                release,
                resource: resource.clone(),
                wrap,
            })));
            m.apply(body, vec![resource], None, true)
        }
        BuiltinFrame::Bracket { release: r, resource, wrap } => {
            release(m, r, resource, wrap, Next::Value(value))
        }
        BuiltinFrame::Release { next, wrap } => {
            let failed = err_payload(&value).cloned();
            let next = match next {
                Next::Value(used) => {
                    let wrap = wrap || value.is_result();
                    match failed {
                        // The use's failure stays primary; the release's is secondary.
                        Some(e) if err_payload(&used).is_some() => {
                            m.causes.push(e);
                            Next::Value(used)
                        }
                        Some(_) => Next::Value(value),
                        None if wrap && !used.is_result() => Next::Value(Value::ok(used)),
                        None => Next::Value(used),
                    }
                }
                other => {
                    if let Some(e) = failed {
                        m.causes.push(e);
                    }
                    other
                }
            };
            // A cancellation that waited for this release starts now (masking),
            // unless the run is unwinding for a defect, which stays its outcome.
            let defect = matches!(next, Next::Transfer(Transfer::Defect(_)));
            if m.cancel_requested && !defect && !handlers::releasing(m) {
                m.cancel_requested = false;
                m.transfer(Transfer::Cancel);
                return Ok(());
            }
            next.proceed(m);
            Ok(())
        }
        BuiltinFrame::Unwound { next } => {
            next.proceed(m);
            Ok(())
        }
        BuiltinFrame::TaskScope { scope, closing } => {
            crate::tasks::close(m, scope, closing.unwrap_or(Next::Value(value)))
        }
        BuiltinFrame::TaskBase => crate::tasks::exit(m, Ok(value)),
        BuiltinFrame::TaskStart { f } => m.apply(f, vec![], None, true),
        BuiltinFrame::Actor(w) => crate::actors::finished(m, w, Next::Value(value)),
        BuiltinFrame::ActorStart { config, service } => handlers::install_actor(m, service, config),
        BuiltinFrame::ActorServe { .. } => Err(defect(
            codes::INTERNAL,
            "Internal error: an actor's service loop received a value",
            None,
        )),
        BuiltinFrame::ActorReply { to, service } => crate::actors::replied(m, to, service, value),
        BuiltinFrame::ActorCall { capture } => {
            m.give_checked(value, capture);
            Ok(())
        }
        BuiltinFrame::Wait { .. } => {
            Err(defect(codes::INTERNAL, "Internal error: a Wait decision received a value", None))
        }
        BuiltinFrame::WaitMap { f } => m.apply(f, vec![value], None, true),
    }
}

/// Report the values `frame` keeps alive.
pub(crate) fn trace_frame(frame: &BuiltinFrame, t: &mut Tracer) {
    match frame {
        BuiltinFrame::Each { f, list, out, .. } => {
            t.value(f);
            list.items().iter().for_each(|v| t.value(v));
            out.iter().flatten().for_each(|v| t.value(v));
        }
        BuiltinFrame::Boundary { .. } => {}
        BuiltinFrame::Acquire { release, body } => {
            t.value(release);
            t.value(body);
        }
        BuiltinFrame::Bracket { release, resource, .. } => {
            t.value(release);
            t.value(resource);
        }
        BuiltinFrame::Release { next, .. } | BuiltinFrame::Unwound { next } => next.trace(t),
        BuiltinFrame::TaskScope { closing, .. } => closing.iter().for_each(|n| n.trace(t)),
        BuiltinFrame::TaskBase => {}
        BuiltinFrame::TaskStart { f } => t.value(f),
        BuiltinFrame::Actor(w) => w.trace(t),
        BuiltinFrame::ActorStart { config, .. } => t.value(config),
        BuiltinFrame::ActorServe { .. }
        | BuiltinFrame::ActorReply { .. }
        | BuiltinFrame::ActorCall { .. } => {}
        BuiltinFrame::Wait { leaves, transforms } => {
            leaves.iter().chain(transforms.iter().flatten()).for_each(|v| t.value(v));
        }
        BuiltinFrame::WaitMap { f } => t.value(f),
    }
}
