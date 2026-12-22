//! The explicit-frame evaluator: the port of `evalBlock`, `evalExpr`, `evalBinary`,
//! `apply` and `callClosure` from `src/interpreter.ts`.
//!
//! The reference recurses through JS generators. Here a run is data: a [`Control`]
//! register saying what happens next and a stack of [`Frame`]s saying what to do with
//! the value it produces. [`Machine::run`] takes one transition at a time in a flat
//! loop. Tail calls replace the caller, and [`Limits::max_frames`] bounds pending
//! work independently of Rust stack depth. A step budget lets the host regain
//! control from a long computation with nothing left on the native or Wasm stack.
//!
//! An expected error (a bare `error` value, `!` on `Err`) is [`Control::Fail`]: it
//! unwinds frames to the nearest completion boundary, the [`Frame::Return`] of the
//! function body, which completes with `Err(e)`. A defect (a type mismatch, an unknown
//! name) is a [`Diagnostic`] returned as `Err` from the transition; it ends the run.

use std::rc::Rc;

use telos_core::{Code as DiagCode, Diagnostic, Phase, Span};
use telos_ir::ast::{BinaryOp, TRAVERSAL_SOURCE, TRAVERSAL_STATE};

use crate::Int;
use crate::builtins::{self, BuiltinFrame, Next};
use crate::codes;
use crate::completion::{Apply as _, ROW_PARAM, Wrap};
use crate::data::{self, DataFrame};
use crate::handlers::{self, HandlerFrame};
use crate::heap::{Binding, EnvPtr, Heap, Location, Tracer};
use crate::ir::{Code, InterpNode, LoopNode, Node, NodeId, PlaceStep, Stmt, StmtKind};
use crate::lists;
use crate::lower::{Global, Globals};
use crate::patterns::{self, Pat, PatternFrame};
use crate::stack::Stack;
use crate::value::{
    Closure, Family, IntRange, Partial, Tuple, Value, Variant, View, format_float, format_value,
    is_comparable, values_equal,
};

/// The environment of an evaluation: a view of a scope in the heap, or `None` for
/// the globals alone.
pub(crate) type Env = Option<EnvPtr>;

/// Resource limits of a run. Exceeding one ends the run with a diagnostic
/// ([`codes::FRAME_LIMIT`], [`codes::HEAP_LIMIT`]); neither is an expected error a
/// program can observe (spec §2.5, "Budgets").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most frames the run's stack may hold. A non-tail call of a simple
    /// recursive function takes about two frames per level in the tree walker and
    /// one between compiled functions, so the depth a limit admits depends on the
    /// engine; the limit bounds the stack's size either way.
    pub max_frames: usize,
    /// The most scopes the run's heap may hold after a collection.
    pub max_scopes: usize,
    /// The most items `List.filled` may build in one list ([`codes::LIST_LIMIT`]).
    pub max_list_items: usize,
    /// When the collector runs. Not observable by the program (spec 12.2): a host
    /// test can run the same source under each policy and compare.
    pub collection: Collection,
}

/// When a run's heap is collected. Every policy gives the same requests and result;
/// only memory use and the heap's statistics differ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Collection {
    /// When enough was allocated since the last collection, or the heap is over
    /// [`Limits::max_scopes`].
    #[default]
    Adaptive,
    /// At every safe point: after each machine step and before each suspension. For
    /// deterministic tests of collection independence; slow.
    EverySafePoint,
    /// Never. A heap over [`Limits::max_scopes`] still ends the run.
    Never,
}

impl Default for Limits {
    /// 2^21 frames (about a million levels of simple recursion; frames are at most
    /// 72 bytes, so under 150 MiB), 2^22 scopes and lists of 2^24 items (at most 24
    /// bytes each, so under 400 MiB).
    fn default() -> Self {
        Self {
            max_frames: 1 << 21,
            max_scopes: 1 << 22,
            max_list_items: 1 << 24,
            collection: Collection::Adaptive,
        }
    }
}

/// What the machine does next.
#[derive(Debug)]
pub(crate) enum Control {
    /// Evaluate `node` in `env`. `capture` is the reference's flag: an `error` value
    /// produced directly by this node is a value (the argument of `Err(...)`, a host
    /// call) instead of a failure.
    Eval { node: NodeId, env: Env, capture: bool },
    /// Deliver a value to the top frame.
    Return(Value),
    /// Unwind an expected error to the nearest completion boundary.
    Fail(Value),
    /// Unwind to the target of a control transfer.
    Transfer(Transfer),
}

/// A control transfer (§2.2, §7.1): unwinds frames to its target.
#[derive(Debug)]
pub(crate) enum Transfer {
    /// `break`: the innermost running loop completes with the value.
    Break(Value),
    /// `continue`: the innermost running loop starts its next iteration.
    Continue,
    /// `return`: the innermost function completes with the value.
    Return(Value),
    /// An exit function: the `boundary` frame with this id completes with the value.
    Exit { id: u64, value: Value },
    /// A discarded continuation put back on the stack unwinds to its
    /// [`BuiltinFrame::Unwound`] marker, running its cleanup (§7).
    Discard,
    /// Cancellation (§10, "Cancel"): unwind the whole run, running cleanup.
    Cancel,
    /// A defect or a host execution limit (§2.5 Budgets, §10): unwind the whole run,
    /// running cleanup, then end it with this diagnostic.
    Defect(Box<Diagnostic>),
}

/// Report the values a control register keeps alive.
pub(crate) fn trace_control(control: Option<&Control>, t: &mut Tracer) {
    match control {
        Some(Control::Eval { env, .. }) => t.env(*env),
        Some(Control::Return(v) | Control::Fail(v)) => t.value(v),
        Some(Control::Transfer(tr)) => trace_transfer(tr, t),
        None => {}
    }
}

/// Report the values `t` keeps alive.
pub(crate) fn trace_transfer(t: &Transfer, tr: &mut Tracer) {
    match t {
        Transfer::Break(v) | Transfer::Return(v) | Transfer::Exit { value: v, .. } => tr.value(v),
        Transfer::Continue | Transfer::Discard | Transfer::Cancel | Transfer::Defect(_) => {}
    }
}

/// Where [`Frame::Loop`] is.
#[derive(Debug)]
pub(crate) enum LoopPhase {
    /// Evaluating a `while` condition.
    Cond,
    /// Evaluating a `for` list.
    Items,
    /// Running the body of a `loop` or `while`.
    Body,
    /// Running the body of a `for` on the item before `next`.
    Iter { list: Rc<Tuple>, next: u32 },
    /// Running the body of a `for` over a range or an `Int` view, on the integer
    /// before `next`; the loop ends once `next` passes `bound`: above it for a positive
    /// `step`, below it for a negative one (spec §2.3.7, §2.3.8).
    Count { next: Int, bound: Int, step: Int },
    /// Running the body of a `for` over `String.scalars(text)`, on the scalar value
    /// before byte offset `next` (spec §2.3.8).
    Scalars { text: Rc<str>, next: usize },
    /// Evaluating the `Iterate.Start` request of a `for` over evidence; the frame's
    /// environment binds the evaluated source (spec §2.2).
    Start,
    /// Evaluating its `Iterate.Next` request.
    Next,
    /// Running the body of a `for` over evidence; `state` is the next `Next`'s.
    Step { state: Value },
}

impl LoopPhase {
    /// Whether a `break` or `continue` here targets this loop: not from its
    /// condition or list, which belong to the enclosing loop.
    fn in_body(&self) -> bool {
        matches!(
            self,
            Self::Body
                | Self::Iter { .. }
                | Self::Count { .. }
                | Self::Scalars { .. }
                | Self::Step { .. }
        )
    }
}

/// Where a raw error value goes after normal function completion.
#[derive(Debug)]
pub(crate) enum ReturnMode {
    Capture,
    Propagate,
    /// The eliminated caller would have caught the failure as an Err.
    Forward,
}

/// A continuation frame: what to do with the value of the expression in [`Control`].
#[derive(Debug)]
pub(crate) enum Frame {
    /// Statement `index` of block `node` is running. `owned` says whether this block
    /// created `env`'s scope (so a `let` appends to it rather than allocating one).
    /// `assign` is the target of a running assignment.
    Block { node: NodeId, index: u32, env: Env, owned: bool, assign: Option<Location> },
    /// Tuple `node` has evaluated `items`.
    Tuple { node: NodeId, env: Env, items: Vec<Value> },
    /// Condition of `if` `node`.
    If { node: NodeId, env: Env },
    /// Operand of `-`.
    Negate { node: NodeId },
    /// The operator inside `Fit` node.
    Fit { node: NodeId },
    /// Left operand of a binary operator.
    BinaryLeft { node: NodeId, env: Env },
    /// Right operand of a binary operator.
    BinaryRight { node: NodeId, left: Value },
    /// The list of index read `node`.
    IndexObject { node: NodeId, env: Env },
    /// The index of index read `node`.
    IndexOperand { node: NodeId, object: Value },
    /// Place statement `index` of block `node` targeting the binding at `at`
    /// (§5.3.1): `values` holds its index operands so far, then its value.
    Place { node: NodeId, index: u32, env: Env, owned: bool, at: Location, values: Vec<Value> },
    /// Operand of `!`.
    Propagate { node: NodeId },
    /// Operand of `*`, with the enclosing function's row evidence (§5.8.2).
    Forward { node: NodeId, wrap: Option<Wrap> },
    /// A tail of a full-row function, with its row evidence (§5.8.1).
    RowComplete { wrap: Option<Wrap> },
    /// The callee of call `node`.
    Callee { node: NodeId, env: Env, capture: bool },
    /// The arguments of call `node`; `args` are those evaluated, `None` for holes.
    Args { node: NodeId, env: Env, capture: bool, callee: Value, args: Vec<Option<Value>> },
    /// The body of `closure`: the completion boundary of a call.
    Return { closure: Rc<Closure>, mode: ReturnMode },
    /// Owned by [`handlers`].
    Handler(HandlerFrame),
    /// Owned by [`patterns`].
    Pattern(PatternFrame),
    /// The block of a [`Node::Capture`]: a failure in it stops here (§8.4). `infer` when
    /// no checker completed its tails.
    Capture { infer: bool },
    /// Owned by [`data`].
    Data(DataFrame),
    /// A completed tail waiting for its value (§8.3.2).
    Complete { node: NodeId },
    /// Interpolated string `node` has displayed its parts before `index` into `text`.
    Interp { node: NodeId, env: Env, index: u32, text: String },
    /// Loop `node`.
    Loop { node: NodeId, env: Env, phase: LoopPhase },
    /// The value of a `break` (`is_break`) or `return`.
    Leave { is_break: bool },
    /// Owned by [`builtins`].
    Builtin(Box<BuiltinFrame>),
    /// A compiled function running on the fast path ([`crate::fast`]): a completion
    /// boundary like [`Frame::Return`].
    Fast(crate::fast::FastFrame),
}

/// The state of one run.
#[derive(Debug)]
pub struct Machine {
    pub(crate) code: Rc<Code>,
    pub(crate) globals: Rc<Globals>,
    pub(crate) heap: Heap,
    pub(crate) frames: Stack,
    /// `None` once the run has finished.
    pub(crate) control: Option<Control>,
    pub(crate) limits: Limits,
    /// The id of the next `boundary` frame.
    pub(crate) boundaries: u64,
    /// The registers of [`handlers`]: the handler context, prompts, a host request.
    pub(crate) handlers: handlers::State,
    /// Cancellation was requested while a release ran; it starts when the release
    /// completes (masking).
    pub(crate) cancel_requested: bool,
    /// A cancellation has unwound the whole run.
    pub(crate) cancelled: bool,
    /// A defect left a forked task (or the host failed one's request): the run is
    /// cancelled from the root so every task's cleanup runs, then fails with it.
    pub(crate) failing: Option<Box<Diagnostic>>,
    /// Secondary causes for the exit report: failures of releases whose scope was
    /// already failing or being left another way (§9.1).
    pub(crate) causes: Vec<Value>,
    /// The run's tasks, once it forked (§9); the registers above are the current
    /// task's.
    pub(crate) tasks: Option<Box<crate::tasks::Tasks>>,
    /// The program's compiled functions ([`crate::fast`]); empty for the reference
    /// engine alone.
    pub(crate) fast: Rc<crate::fast::Table>,
    /// Steps left in the current [`Machine::run`]; the fast path spends them too.
    pub(crate) fuel: u64,
    /// Register vectors of finished fast frames, for reuse.
    pub(crate) fast_pool: Vec<Vec<Value>>,
    /// An empty vector the fast path matches patterns into, kept for its capacity.
    pub(crate) fast_bindings: Vec<Binding>,
}

/// The outcome of [`Machine::run`].
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The entry returned.
    Done(Value),
    /// The budget ran out; the run can continue.
    Paused,
    /// An operation reached the host; answer it with [`handlers::answer`].
    Suspended,
    /// A cancellation unwound the run and its cleanup completed.
    Cancelled,
}

/// A runtime defect at `span`.
pub(crate) fn defect(code: DiagCode, message: impl Into<String>, span: Option<Span>) -> Diagnostic {
    let d = Diagnostic::error(Phase::Runtime, code, message);
    match span {
        Some(span) => d.with_span(span),
        None => d,
    }
}

/// A defect as a secondary cause of the exit report: `"code: message"`.
pub(crate) fn defect_cause(d: &Diagnostic) -> Value {
    Value::Str(format!("{}: {}", d.code, d.message).into())
}

pub(crate) fn internal(message: &str) -> Diagnostic {
    defect(codes::INTERNAL, format!("Internal error: {message}"), None)
}

impl Machine {
    pub(crate) fn new(
        code: Rc<Code>,
        globals: Rc<Globals>,
        fast: Rc<crate::fast::Table>,
        limits: Limits,
    ) -> Self {
        Self {
            code,
            globals,
            heap: Heap::default(),
            frames: Stack::default(),
            control: None,
            limits,
            handlers: handlers::State::default(),
            boundaries: 0,
            cancel_requested: false,
            cancelled: false,
            failing: None,
            causes: Vec::new(),
            tasks: None,
            fast,
            fuel: 0,
            fast_pool: Vec::new(),
            fast_bindings: Vec::new(),
        }
    }

    /// A fresh `boundary` id.
    pub(crate) fn next_boundary(&mut self) -> u64 {
        self.boundaries += 1;
        self.boundaries
    }

    /// Continue by unwinding the control transfer `t`.
    pub(crate) fn transfer(&mut self, t: Transfer) {
        self.control = Some(Control::Transfer(t));
    }

    /// The run's heap, for inspection.
    #[must_use]
    pub fn heap(&self) -> &Heap {
        &self.heap
    }

    /// The number of frames on the stack.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.frames.len()
    }

    // --- primitives for this module, handlers and patterns -------------------------

    /// The row evidence of the full-row function running in `env` (§5.8.1).
    fn row_evidence(&self, env: Env, node: NodeId) -> Result<Option<Wrap>, Diagnostic> {
        self.lookup(env, ROW_PARAM)?
            .as_ref()
            .and_then(crate::completion::decode)
            .ok_or_else(|| internal(&format!("no row evidence at node {node}")))
    }

    /// Continue by evaluating `node` in `env`.
    pub(crate) fn eval_next(&mut self, node: NodeId, env: Env, capture: bool) {
        self.control = Some(Control::Eval { node, env, capture });
    }

    /// Continue by delivering `value` to the top frame.
    pub(crate) fn give(&mut self, value: Value) {
        self.control = Some(Control::Return(value));
    }

    /// Continue by unwinding the expected error `error`.
    pub(crate) fn fail(&mut self, error: Value) {
        self.control = Some(Control::Fail(error));
    }

    /// Deliver `value`, unless it is an `error` value outside a capture position, which
    /// fails instead (the reference's `if (!capture && isError(value)) throw Failure`).
    pub(crate) fn give_checked(&mut self, value: Value, capture: bool) {
        if !capture && value.is_error() { self.fail(value) } else { self.give(value) }
    }

    pub(crate) fn push(&mut self, frame: Frame) {
        self.frames.push(frame);
    }

    /// The value `name` has in `env`, or in the globals.
    pub(crate) fn lookup(&self, env: Env, name: &str) -> Result<Option<Value>, Diagnostic> {
        match self.heap.lookup(env, name).map_err(|()| internal("stale environment"))? {
            Some(at) => Ok(self.heap.binding(at).map(|b| b.value.clone())),
            None => Ok(match self.globals.get(name) {
                Some(Global::Value(v)) => Some(v.clone()),
                Some(Global::Unsupported { .. }) | None => None,
            }),
        }
    }

    /// Bind `name` in a block's environment: append to the block's own scope, or
    /// create it at the first binding.
    pub(crate) fn bind(
        &mut self,
        env: &mut Env,
        owned: &mut bool,
        binding: Binding,
    ) -> Result<(), Diagnostic> {
        match env {
            Some(ptr) if *owned => {
                if !self.heap.push(ptr, binding) {
                    return Err(internal("stale environment"));
                }
            }
            _ => {
                *env = Some(self.heap.alloc(*env, vec![binding]));
                *owned = true;
            }
        }
        Ok(())
    }

    // --- the loop -----------------------------------------------------------------------

    /// End the run: drop its frames (deactivating the installations they own) and
    /// its handler registers.
    pub(crate) fn stop(&mut self) {
        self.control = None;
        // Frames go top first, so inner installations end before outer ones.
        while self.frames.pop().is_some() {}
        handlers::reset(self);
        self.tasks = None;
    }

    /// Take up to `budget` transitions. The caller stops the machine
    /// ([`Machine::stop`]) once this returns anything but `Paused` or `Suspended` (a
    /// defect is returned as `Err`).
    pub(crate) fn run(&mut self, budget: u64) -> Result<Outcome, Diagnostic> {
        self.fuel = budget;
        while self.fuel > 0 {
            self.fuel -= 1;
            match self.transition() {
                Ok(None) => {}
                Ok(Some(outcome)) => return Ok(outcome),
                // A defect or limit inside cleanup scopes unwinds them first.
                Err(d) if self.unwinds_defect(&d) => {
                    self.transfer(Transfer::Defect(Box::new(d)));
                }
                Err(d) => return Err(self.primary(d)),
            }
        }
        Ok(Outcome::Paused)
    }

    /// The defect the run fails with when it ends with `d`: an earlier defect of a
    /// forked task stays primary and `d` becomes a secondary cause.
    fn primary(&mut self, d: Diagnostic) -> Diagnostic {
        match self.failing.take() {
            Some(first) => {
                self.causes.push(defect_cause(&d));
                *first
            }
            None => d,
        }
    }

    /// Whether the defect `d` unwinds the run to run its cleanup (§2.5: a release
    /// runs on every exit but a lost worker): it is not an internal error, and a
    /// `bracket` scope, a release or an installation (whose running clause may hold
    /// a continuation with scopes) is on the stack.
    fn unwinds_defect(&self, d: &Diagnostic) -> bool {
        d.code != codes::INTERNAL
            && self.frames.iter().any(|f| match f {
                Frame::Builtin(b) => {
                    matches!(
                        **b,
                        BuiltinFrame::Bracket { .. }
                            | BuiltinFrame::Release { .. }
                            | BuiltinFrame::TaskScope { .. }
                            | BuiltinFrame::TaskBase
                    )
                }
                Frame::Handler(_) => true,
                _ => false,
            })
    }

    /// One transition: `Some` when the run stops with an outcome.
    fn transition(&mut self) -> Result<Option<Outcome>, Diagnostic> {
        {
            if crate::tasks::between_turns(self) && !crate::tasks::switch(self)? {
                return self.no_task_runs().map(Some);
            }
            match self.control.take() {
                None => return Err(internal("the run has ended")),
                Some(Control::Eval { node, env, capture }) => self.eval(node, env, capture)?,
                Some(Control::Return(value)) => match self.frames.pop() {
                    None if self.failing.is_some() => {
                        return Err(self
                            .failing
                            .take()
                            .map_or_else(|| internal("lost the failing defect"), |d| *d));
                    }
                    None if self.cancelled => return Ok(Some(Outcome::Cancelled)),
                    None => return Ok(Some(Outcome::Done(value))),
                    Some(frame) => self.resume(frame, value)?,
                },
                Some(Control::Fail(error)) => self.unwind(error)?,
                Some(Control::Transfer(t)) => self.leave(t)?,
            }
            if self.control.is_none() && handlers::is_suspended(self) && self.tasks.is_some() {
                // A task waits on the host; the others run meanwhile.
                crate::tasks::suspend(self)?;
            } else if self.control.is_none() && handlers::is_suspended(self) {
                if self.limits.collection == Collection::EverySafePoint {
                    self.collect();
                }
                return Ok(Some(Outcome::Suspended));
            }
            if self.frames.len() > self.limits.max_frames {
                return Err(defect(
                    codes::FRAME_LIMIT,
                    format!(
                        "Recursion too deep: the run exceeded its limit of {} frames",
                        self.limits.max_frames
                    ),
                    None,
                ));
            }
            let over = self.heap.live() > self.limits.max_scopes;
            let collect = match self.limits.collection {
                Collection::Adaptive => over || self.heap.wants_collection(),
                Collection::EverySafePoint => true,
                Collection::Never => false,
            };
            if collect {
                self.collect();
            }
            if self.heap.live() > self.limits.max_scopes {
                return Err(defect(
                    codes::HEAP_LIMIT,
                    format!(
                        "Out of memory: the run exceeded its limit of {} scopes",
                        self.limits.max_scopes
                    ),
                    None,
                ));
            }
        }
        Ok(None)
    }

    /// No task can run: the tasks wait on the host, or are deadlocked.
    fn no_task_runs(&mut self) -> Result<Outcome, Diagnostic> {
        if !crate::tasks::requests(self).is_empty() {
            if self.limits.collection == Collection::EverySafePoint {
                self.collect();
            }
            return Ok(Outcome::Suspended);
        }
        Err(defect(codes::CONTROL, "Deadlock: every task waits, and none waits on the host", None))
    }

    /// Collect the heap. Roots: the control register, every frame, the parked tasks
    /// and the globals.
    pub(crate) fn collect(&mut self) {
        let Self { heap, frames, control, globals, handlers: state, causes, tasks, fast, .. } =
            self;
        // Dead registers of parked fast frames are no roots; clear them first.
        for frame in frames.iter_mut() {
            if let Frame::Fast(f) = frame {
                crate::fast::prune(fast, f);
            }
        }
        heap.collect(|t| {
            t.fast = Some(Rc::clone(fast));
            if let Some(tasks) = tasks {
                crate::tasks::trace(tasks, t);
            }
            trace_control(control.as_ref(), t);
            for v in causes.iter() {
                t.value(v);
            }
            for frame in frames.iter() {
                trace_frame(frame, t);
            }
            handlers::trace_state(state, t);
            for global in globals.values() {
                if let Global::Value(v) = global {
                    t.value(v);
                }
            }
        });
    }

    // --- evaluation ---------------------------------------------------------------------

    fn eval(&mut self, id: NodeId, env: Env, capture: bool) -> Result<(), Diagnostic> {
        let code = Rc::clone(&self.code);
        let span = Some(code.span(id));
        match code.node(id) {
            Node::Const(v) => self.give(v.clone()),
            Node::Tuple(items) => {
                let Some(&first) = items.first() else {
                    self.give(Value::Unit);
                    return Ok(());
                };
                self.push(Frame::Tuple { node: id, env, items: Vec::with_capacity(items.len()) });
                self.eval_next(first, env, false);
            }
            Node::Var(name) => {
                let value = match self.lookup(env, name)? {
                    Some(v) => v,
                    None => return Err(self.unknown(name, "name", span)),
                };
                let value = match &value {
                    Value::Constructor(c) if c.family == Family::Error && c.arity == 0 => {
                        Value::Variant(Rc::new(Variant::new(Family::Error, c.tag.clone(), vec![])))
                    }
                    _ => value,
                };
                self.give_checked(value, capture);
            }
            Node::Block(_) => self.start_block(id, env, false)?,
            Node::Lambda(fun) => {
                let f = code.fun(*fun);
                self.give(Value::Closure(Rc::new(Closure {
                    fun: *fun,
                    name: None,
                    arity: f.params.len(),
                    env,
                    fallible: std::cell::Cell::new(None),
                })));
            }
            Node::If { cond, .. } => {
                self.push(Frame::If { node: id, env });
                self.eval_next(*cond, env, false);
            }
            Node::Fit { inner, .. } => {
                self.push(Frame::Fit { node: id });
                self.eval_next(*inner, env, false);
            }
            Node::Negate(operand) => {
                self.push(Frame::Negate { node: id });
                self.eval_next(*operand, env, false);
            }
            Node::Binary { left, .. } => {
                self.push(Frame::BinaryLeft { node: id, env });
                self.eval_next(*left, env, false);
            }
            Node::Index { object, .. } => {
                self.push(Frame::IndexObject { node: id, env });
                self.eval_next(*object, env, false);
            }
            Node::Propagate(operand) => {
                self.push(Frame::Propagate { node: id });
                self.eval_next(*operand, env, false);
            }
            Node::Forward(operand) => {
                let wrap = self.row_evidence(env, id)?;
                self.push(Frame::Forward { node: id, wrap });
                self.eval_next(*operand, env, false);
            }
            Node::RowComplete(inner) => {
                let wrap = self.row_evidence(env, id)?;
                self.push(Frame::RowComplete { wrap });
                self.eval_next(*inner, env, false);
            }
            Node::Call { callee, .. } => {
                self.push(Frame::Callee { node: id, env, capture });
                self.eval_next(*callee, env, false);
            }
            Node::Handler(h) => handlers::eval(self, h, id, env)?,
            Node::Capture { body, infer } => {
                self.push(Frame::Capture { infer: *infer });
                self.eval_next(*body, env, false);
            }
            Node::Pattern(p) => patterns::eval(self, id, p, env)?,
            Node::Data(d) => data::eval(self, id, d, env)?,
            Node::Complete { inner, .. } => {
                self.push(Frame::Complete { node: id });
                self.eval_next(*inner, env, false);
            }
            Node::List(items) => match items.first() {
                None => self.give(Value::list(Vec::new())),
                Some(&first) => {
                    self.push(Frame::Tuple {
                        node: id,
                        env,
                        items: Vec::with_capacity(items.len()),
                    });
                    self.eval_next(first, env, false);
                }
            },
            Node::Interp(_) => self.interp(id, env, 0, String::new())?,
            Node::Loop { kind, body } => match kind {
                LoopNode::Loop => {
                    self.push(Frame::Loop { node: id, env, phase: LoopPhase::Body });
                    self.eval_next(*body, env, false);
                }
                LoopNode::While(cond) => {
                    self.push(Frame::Loop { node: id, env, phase: LoopPhase::Cond });
                    self.eval_next(*cond, env, false);
                }
                LoopNode::For { items, .. } => {
                    self.push(Frame::Loop { node: id, env, phase: LoopPhase::Items });
                    self.eval_next(*items, env, false);
                }
            },
            Node::Break(None) => self.transfer(Transfer::Break(Value::Unit)),
            Node::Return(None) => self.transfer(Transfer::Return(Value::Unit)),
            Node::Break(Some(value)) | Node::Return(Some(value)) => {
                let is_break = matches!(code.node(id), Node::Break(_));
                self.push(Frame::Leave { is_break });
                self.eval_next(*value, env, false);
            }
            Node::Continue => self.transfer(Transfer::Continue),
        }
        Ok(())
    }

    /// Display the parts of interpolated string `node` from `index` on, appending to
    /// `text`, until one needs evaluating.
    fn interp(
        &mut self,
        node: NodeId,
        env: Env,
        index: u32,
        mut text: String,
    ) -> Result<(), Diagnostic> {
        let code = Rc::clone(&self.code);
        let Node::Interp(parts) = code.node(node) else { return Err(internal("not a string")) };
        for (i, part) in parts.iter().enumerate().skip(index as usize) {
            match part {
                InterpNode::Text(t) => text.push_str(t),
                InterpNode::Expr(e) => {
                    let index = u32::try_from(i + 1).unwrap_or(u32::MAX);
                    self.push(Frame::Interp { node, env, index, text });
                    self.eval_next(*e, env, false);
                    return Ok(());
                }
            }
        }
        self.give(Value::str(&text));
        Ok(())
    }

    /// Run the next iteration of `for` loop `node` over `list` from item `next`, or
    /// complete it with `()`.
    fn iterate(
        &mut self,
        node: NodeId,
        env: Env,
        list: Rc<Tuple>,
        next: u32,
    ) -> Result<(), Diagnostic> {
        let Some(item) = list.items().get(next as usize).cloned() else {
            self.give(Value::Unit);
            return Ok(());
        };
        self.push(Frame::Loop { node, env, phase: LoopPhase::Iter { list, next: next + 1 } });
        self.for_body(node, env, item)
    }

    /// Run the next iteration of `for` loop `node` over a range or an `Int` view on
    /// `next`, or complete it with `()` once `next` is past `bound` in the direction of
    /// `step`. Counts without building the items; `Int`s are exact, so stepping past
    /// any machine width cannot wrap.
    fn count(
        &mut self,
        node: NodeId,
        env: Env,
        next: Int,
        bound: Int,
        step: Int,
    ) -> Result<(), Diagnostic> {
        let past = if step.is_negative() { next < bound } else { next > bound };
        if past {
            self.give(Value::Unit);
            return Ok(());
        }
        let after = next.add(&step);
        self.push(Frame::Loop { node, env, phase: LoopPhase::Count { next: after, bound, step } });
        self.for_body(node, env, Value::Int(next))
    }

    /// Run the next iteration of `for` loop `node` over the scalar values of `text`
    /// from byte offset `next`, or complete it with `()` at its end. Each item is a
    /// `String` of one Unicode scalar value: not a byte, not a grapheme cluster.
    fn scalars(
        &mut self,
        node: NodeId,
        env: Env,
        text: Rc<str>,
        next: usize,
    ) -> Result<(), Diagnostic> {
        let Some(ch) = text.get(next..).and_then(|rest| rest.chars().next()) else {
            self.give(Value::Unit);
            return Ok(());
        };
        let end = next + ch.len_utf8();
        let item = Value::str(&text[next..end]);
        self.push(Frame::Loop { node, env, phase: LoopPhase::Scalars { text, next: end } });
        self.for_body(node, env, item)
    }

    /// Start the body of `for` loop `node` with its binder bound to `item`. The loop's
    /// frame for the following iteration is already pushed.
    fn for_body(&mut self, node: NodeId, env: Env, item: Value) -> Result<(), Diagnostic> {
        let code = Rc::clone(&self.code);
        let Node::Loop { kind: LoopNode::For { binder, .. }, body } = code.node(node) else {
            return Err(internal("not a for loop"));
        };
        let bindings = match binder {
            Pat::Wild => {
                self.eval_next(*body, env, false);
                return Ok(());
            }
            Pat::Bind(name) => vec![Binding { name: name.clone(), value: item, mutable: false }],
            pattern => {
                let mut bindings = Vec::new();
                if !patterns::match_pattern(pattern, &item, &mut bindings) {
                    return Err(defect(
                        codes::NON_EXHAUSTIVE,
                        format!("Defect: the for pattern does not match {}", format_value(&item)),
                        Some(code.span(node)),
                    ));
                }
                bindings
            }
        };
        let scope = Some(self.heap.alloc(env, bindings));
        self.start_block(*body, scope, true)
    }

    /// Request the next item of `for` loop `node` over evidence with `state`; `env`
    /// binds the source (spec §2.2, step 3).
    fn advance(&mut self, node: NodeId, env: Env, state: Value) -> Result<(), Diagnostic> {
        let code = Rc::clone(&self.code);
        let Node::Loop { kind: LoopNode::For { traversal: Some((_, next)), .. }, .. } =
            code.node(node)
        else {
            return Err(internal("not a for loop over evidence"));
        };
        let binding = Binding { name: TRAVERSAL_STATE.into(), value: state, mutable: false };
        let scope = Some(self.heap.alloc(env, vec![binding]));
        self.push(Frame::Loop { node, env, phase: LoopPhase::Next });
        self.eval_next(*next, scope, false);
        Ok(())
    }

    /// The answer of a `for` loop's `Next` request: `None` completes the loop, and
    /// `Some((item, state))` runs the body on `item` (spec §2.2).
    fn stepped(&mut self, node: NodeId, env: Env, answer: Value) -> Result<(), Diagnostic> {
        let step = match &answer {
            Value::Variant(v) if v.tag() == "None" => None,
            Value::Variant(v) if v.tag() == "Some" => match v.fields().first() {
                Some(Value::Tuple(pair)) if pair.items().len() == 2 => {
                    Some((pair.items()[0].clone(), pair.items()[1].clone()))
                }
                _ => return Err(self.bad_step(node, &answer)),
            },
            _ => return Err(self.bad_step(node, &answer)),
        };
        let Some((item, state)) = step else {
            self.give(Value::Unit);
            return Ok(());
        };
        self.push(Frame::Loop { node, env, phase: LoopPhase::Step { state } });
        self.for_body(node, env, item)
    }

    fn bad_step(&self, node: NodeId, answer: &Value) -> Diagnostic {
        defect(
            codes::TYPE_MISMATCH,
            format!(
                "Iterate.Next must answer (item, state)? but answered {}",
                format_value(answer)
            ),
            Some(self.code.span(node)),
        )
    }

    /// Unwind the control transfer `t` to its target, ending the installations it
    /// leaves (§7.1: cleanup in nesting order). The checker rejects transfers without
    /// one, so not finding it is an internal error, except for an exit whose
    /// `boundary` is not on the stack: completed, or captured in a continuation (a
    /// transfer never re-enters a suspended computation; provisional).
    fn leave(&mut self, mut t: Transfer) -> Result<(), Diagnostic> {
        while let Some(frame) = self.frames.pop() {
            match (&t, frame) {
                (Transfer::Discard, Frame::Builtin(b))
                    if matches!(*b, BuiltinFrame::Unwound { .. }) =>
                {
                    let BuiltinFrame::Unwound { next } = *b else { unreachable!() };
                    next.proceed(self);
                    return Ok(());
                }
                (_, Frame::Builtin(b)) if matches!(*b, BuiltinFrame::Bracket { .. }) => {
                    let BuiltinFrame::Bracket { release, resource, wrap } = *b else {
                        unreachable!()
                    };
                    return builtins::release(self, release, resource, wrap, Next::Transfer(t));
                }
                // Leaving a task scope cancels its children and waits for them; a
                // cancellation supersedes where a closing scope was going.
                (_, Frame::Builtin(b)) if matches!(*b, BuiltinFrame::TaskScope { .. }) => {
                    let BuiltinFrame::TaskScope { scope, .. } = *b else { unreachable!() };
                    return crate::tasks::close(self, scope, Next::Transfer(t));
                }
                (_, Frame::Builtin(b)) if matches!(*b, BuiltinFrame::Actor(_)) => {
                    let BuiltinFrame::Actor(w) = *b else { unreachable!() };
                    return crate::actors::leave(self, w, t);
                }
                (Transfer::Cancel, Frame::Builtin(b)) if matches!(*b, BuiltinFrame::TaskBase) => {
                    return crate::tasks::exit(self, Err(()));
                }
                // A defect ends its task, then fails the whole run: every other task
                // is cancelled (running its cleanup) first.
                (Transfer::Defect(_), Frame::Builtin(b))
                    if matches!(*b, BuiltinFrame::TaskBase) =>
                {
                    let Transfer::Defect(d) = t else { unreachable!() };
                    crate::tasks::fail_run(self, *d)?;
                    return crate::tasks::exit(self, Err(()));
                }
                (_, Frame::Builtin(b)) if matches!(*b, BuiltinFrame::TaskBase) => {
                    return Err(defect(
                        codes::CONTROL,
                        "A control transfer left a forked task: its target is in another task",
                        None,
                    ));
                }
                // A transfer out of a release supersedes where the release was going,
                // except a cancellation, which still happens.
                // A defect supersedes everything, and the first defect stays primary:
                // a later one is a secondary cause.
                (_, Frame::Builtin(b)) if matches!(*b, BuiltinFrame::Release { .. }) => {
                    let BuiltinFrame::Release { next, .. } = *b else { unreachable!() };
                    match (next, &t) {
                        (Next::Transfer(outer @ Transfer::Defect(_)), _) => {
                            if let Transfer::Defect(later) = &t {
                                self.causes.push(defect_cause(later));
                            }
                            t = outer;
                        }
                        (Next::Transfer(Transfer::Cancel), Transfer::Defect(_)) => {}
                        (Next::Transfer(Transfer::Cancel), _) => t = Transfer::Cancel,
                        _ => {}
                    }
                }
                (Transfer::Break(_) | Transfer::Continue, Frame::Return { .. }) => break,
                (Transfer::Break(_) | Transfer::Continue, Frame::Fast(f)) if f.boundary => break,
                (Transfer::Return(_), Frame::Fast(mut f)) if f.boundary => {
                    let Transfer::Return(value) = t else { unreachable!() };
                    f.then = crate::fast::Then::Return;
                    return crate::fast::resume(self, f, value);
                }
                (Transfer::Break(_), Frame::Loop { phase, .. }) if phase.in_body() => {
                    let Transfer::Break(value) = t else { unreachable!() };
                    self.give(value);
                    return Ok(());
                }
                (Transfer::Continue, frame @ Frame::Loop { .. }) => {
                    let Frame::Loop { phase, .. } = &frame else { unreachable!() };
                    if phase.in_body() {
                        return self.resume(frame, Value::Unit);
                    }
                }
                (Transfer::Return(_), frame @ Frame::Return { .. }) => {
                    let Transfer::Return(value) = t else { unreachable!() };
                    return self.resume(frame, value);
                }
                (Transfer::Exit { id, .. }, Frame::Builtin(b)) if matches!(*b, BuiltinFrame::Boundary { id: target } if target == *id) =>
                {
                    let Transfer::Exit { value, .. } = t else { unreachable!() };
                    self.give(value);
                    return Ok(());
                }
                // Leaving an installation's frames ends it, and restores the handler
                // context they changed; a clause left this way abandons its request.
                (_, Frame::Handler(frame)) => {
                    if let Some(k) = handlers::abandon(self, frame) {
                        handlers::discard(self, k, Next::Transfer(t));
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        Err(match t {
            Transfer::Defect(d) => *d,
            Transfer::Cancel => {
                self.cancelled = true;
                self.give(Value::Unit);
                return Ok(());
            }
            Transfer::Exit { .. } => defect(
                codes::CONTROL,
                "exit was called outside its boundary: the boundary has completed, or is \
                 suspended in a continuation the exit cannot reach",
                None,
            ),
            _ => internal("a control transfer has no target"),
        })
    }

    pub(crate) fn unknown(&self, name: &str, what: &str, span: Option<Span>) -> Diagnostic {
        if let Some(Global::Unsupported { feature }) = self.globals.get(name) {
            return defect(
                codes::UNSUPPORTED,
                format!("{name} uses {feature}, which this runtime does not support yet"),
                span,
            );
        }
        defect(codes::UNKNOWN_NAME, format!("Unknown {what} {name}"), span)
    }

    /// Start block `node` in `env`; `owned` if the block owns `env`'s scope (a function
    /// body binding its parameters).
    pub(crate) fn start_block(
        &mut self,
        node: NodeId,
        env: Env,
        owned: bool,
    ) -> Result<(), Diagnostic> {
        self.block_stmt(node, 0, env, owned)
    }

    /// Run statement `index` of block `node`, or finish the block with `()` past its end.
    /// A final expression statement runs in tail position, without a frame.
    fn block_stmt(
        &mut self,
        node: NodeId,
        index: u32,
        env: Env,
        owned: bool,
    ) -> Result<(), Diagnostic> {
        let code = Rc::clone(&self.code);
        let Node::Block(block) = code.node(node) else { return Err(internal("not a block")) };
        let Some(stmt) = block.stmts.get(index as usize) else {
            self.give(Value::Unit);
            return Ok(());
        };
        let last = index as usize + 1 == block.stmts.len();
        match &stmt.kind {
            StmtKind::Expr(e) if last => self.eval_next(*e, env, false),
            StmtKind::Expr(e)
            | StmtKind::Let { init: e, .. }
            | StmtKind::LetPattern { init: e, .. } => {
                self.push(Frame::Block { node, index, env, owned, assign: None });
                self.eval_next(*e, env, false);
            }
            StmtKind::SetField { path, .. } => {
                let at = self.assign_target(env, stmt)?;
                // Index operands run left to right, then the value (§5.3.1).
                let first = path.iter().find_map(PlaceStep::index);
                let next = match (first, &stmt.kind) {
                    (Some(i), _) => i,
                    (None, StmtKind::SetField { value, .. }) => *value,
                    _ => return Err(internal("not a place")),
                };
                self.push(Frame::Place { node, index, env, owned, at, values: Vec::new() });
                self.eval_next(next, env, false);
            }
            StmtKind::Assign { value, .. } => {
                let at = self.assign_target(env, stmt)?;
                self.push(Frame::Block { node, index, env, owned, assign: Some(at) });
                self.eval_next(*value, env, false);
            }
        }
        Ok(())
    }

    /// The location of the `mut` binding an assignment or place statement targets.
    fn assign_target(&mut self, env: Env, stmt: &Stmt) -> Result<Location, Diagnostic> {
        let (StmtKind::Assign { name, .. } | StmtKind::SetField { root: name, .. }) = &stmt.kind
        else {
            return Err(internal("not an assignment"));
        };
        {
            let span = Some(stmt.span);
            let at =
                match self.heap.lookup(env, name).map_err(|()| internal("stale environment"))? {
                    Some(at) => at,
                    None if self.globals.contains_key(name) => {
                        return Err(defect(
                            codes::IMMUTABLE_ASSIGN,
                            format!("Cannot assign to immutable binding {name}"),
                            span,
                        ));
                    }
                    None => return Err(self.unknown(name, "variable", span)),
                };
            if !self.heap.binding(at).is_some_and(|b| b.mutable) {
                return Err(defect(
                    codes::IMMUTABLE_ASSIGN,
                    format!("Cannot assign to immutable binding {name}"),
                    span,
                ));
            }
            Ok(at)
        }
    }

    // --- continuations ------------------------------------------------------------------

    fn resume(&mut self, frame: Frame, value: Value) -> Result<(), Diagnostic> {
        let code = Rc::clone(&self.code);
        match frame {
            Frame::Block { node, index, mut env, mut owned, assign } => {
                let Node::Block(block) = code.node(node) else {
                    return Err(internal("not a block"));
                };
                let stmt = &block.stmts[index as usize];
                match &stmt.kind {
                    StmtKind::Let { name: Some(name), mutable, .. } => {
                        let binding = Binding { name: name.clone(), value, mutable: *mutable };
                        self.bind(&mut env, &mut owned, binding)?;
                    }
                    StmtKind::Assign { .. } => {
                        let at = assign.ok_or_else(|| internal("assignment without target"))?;
                        if !self.heap.set(at, value) {
                            return Err(internal("stale environment"));
                        }
                    }
                    StmtKind::SetField { .. } => return Err(internal("a place in a block frame")),
                    StmtKind::LetPattern { pattern, .. } => {
                        let mut bindings = Vec::new();
                        if !patterns::match_pattern(pattern, &value, &mut bindings) {
                            return Err(defect(
                                codes::NON_EXHAUSTIVE,
                                format!(
                                    "Defect: the let pattern does not match {}",
                                    format_value(&value)
                                ),
                                Some(stmt.span),
                            ));
                        }
                        for binding in bindings {
                            self.bind(&mut env, &mut owned, binding)?;
                        }
                    }
                    StmtKind::Let { name: None, .. } | StmtKind::Expr(_) => {}
                }
                self.block_stmt(node, index + 1, env, owned)?;
            }
            Frame::Tuple { node, env, mut items } => {
                items.push(value);
                let (Node::Tuple(nodes) | Node::List(nodes)) = code.node(node) else {
                    return Err(internal("not a tuple"));
                };
                match nodes.get(items.len()) {
                    Some(&next) => {
                        self.push(Frame::Tuple { node, env, items });
                        self.eval_next(next, env, false);
                    }
                    None if matches!(code.node(node), Node::List(_)) => {
                        self.give(Value::list(items));
                    }
                    None => self.give(Value::Tuple(Rc::new(Tuple::new(items)))),
                }
            }
            Frame::If { node, env } => {
                let Node::If { then, otherwise, .. } = code.node(node) else {
                    return Err(internal("not an if"));
                };
                match value {
                    Value::Bool(true) => self.eval_next(*then, env, false),
                    Value::Bool(false) => match otherwise {
                        Some(e) => self.eval_next(*e, env, false),
                        None => self.give(Value::Unit),
                    },
                    other => {
                        return Err(defect(
                            codes::TYPE_MISMATCH,
                            format!(
                                "conditional predicate must be a Bool, got {}",
                                format_value(&other)
                            ),
                            Some(code.span(node)),
                        ));
                    }
                }
            }
            Frame::Negate { node } => match value {
                Value::Int(n) => self.give(Value::Int(n.neg())),
                Value::Float(x) => self.give(Value::Float(-x)),
                other => {
                    return Err(defect(
                        codes::TYPE_MISMATCH,
                        format!("Cannot negate {}", format_value(&other)),
                        Some(code.span(node)),
                    ));
                }
            },
            Frame::Fit { node } => {
                let Node::Fit { ty, .. } = code.node(node) else {
                    return Err(internal("not a fixed-width operator"));
                };
                crate::fixed::fit(*ty, &value, code.span(node))?;
                self.give(value);
            }
            Frame::BinaryLeft { node, env } => {
                let Node::Binary { op, right, .. } = code.node(node) else {
                    return Err(internal("not a binary"));
                };
                if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    let Value::Bool(b) = value else {
                        return Err(bool_operands(*op, code.span(node)));
                    };
                    if b == (*op == BinaryOp::Or) {
                        self.give(Value::Bool(b));
                        return Ok(());
                    }
                }
                self.push(Frame::BinaryRight { node, left: value });
                self.eval_next(*right, env, false);
            }
            Frame::BinaryRight { node, left } => {
                let Node::Binary { op, .. } = code.node(node) else {
                    return Err(internal("not a binary"));
                };
                self.give(binary(*op, left, value, code.span(node))?);
            }
            Frame::IndexObject { node, env } => {
                let Node::Index { index, .. } = code.node(node) else {
                    return Err(internal("not an index"));
                };
                self.push(Frame::IndexOperand { node, object: value });
                self.eval_next(*index, env, false);
            }
            Frame::IndexOperand { node, object } => {
                self.give(lists::read(&object, &value, code.span(node))?);
            }
            Frame::Place { node, index, env, owned, at, mut values } => {
                let Node::Block(block) = code.node(node) else {
                    return Err(internal("not a block"));
                };
                let stmt = &block.stmts[index as usize];
                let StmtKind::SetField { path, value: rhs, .. } = &stmt.kind else {
                    return Err(internal("not a place"));
                };
                values.push(value);
                let indices = path.iter().filter_map(PlaceStep::index);
                if let Some(next) = indices.clone().nth(values.len()) {
                    self.push(Frame::Place { node, index, env, owned, at, values });
                    self.eval_next(next, env, false);
                    return Ok(());
                }
                if values.len() == indices.count() {
                    self.push(Frame::Place { node, index, env, owned, at, values });
                    self.eval_next(*rhs, env, false);
                    return Ok(());
                }
                // The commit (§5.3.1): read the root now, so the value's own effects
                // on it are kept or replaced as the path says; check every selector
                // before storing anything.
                let value = values.pop().unwrap_or(Value::Unit);
                let root = self
                    .heap
                    .binding(at)
                    .map(|b| b.value.clone())
                    .ok_or_else(|| internal("stale environment"))?;
                let positions = data::check_place(&root, path, &values, Some(stmt.span))?;
                drop(values);
                // Release the binding's reference so an unshared path is updated in place.
                if !self.heap.set(at, Value::Unit) {
                    return Err(internal("stale environment"));
                }
                let updated = data::build_place(root, path, &positions, value);
                if !self.heap.set(at, updated) {
                    return Err(internal("stale environment"));
                }
                self.block_stmt(node, index + 1, env, owned)?;
            }
            Frame::Propagate { node } => match value {
                Value::Variant(v) if v.family() == &Family::Result => {
                    let inner = v.fields().first().cloned().unwrap_or(Value::Unit);
                    if v.tag() == "Err" { self.fail(inner) } else { self.give(inner) }
                }
                other => {
                    return Err(defect(
                        codes::PROPAGATE_NON_RESULT,
                        format!("! expects a Result, got {}", format_value(&other)),
                        Some(code.span(node)),
                    ));
                }
            },
            Frame::Forward { node, wrap } => match forward(wrap, value) {
                Ok(Ok(payload)) => self.give(payload),
                Ok(Err(early)) => self.transfer(Transfer::Return(early)),
                Err(other) => {
                    return Err(defect(
                        codes::PROPAGATE_NON_RESULT,
                        format!("* expects the shape of its row, got {}", format_value(&other)),
                        Some(code.span(node)),
                    ));
                }
            },
            Frame::RowComplete { wrap } => {
                self.give(match wrap {
                    Some(wrap) => wrap.apply(value),
                    None => value,
                });
            }
            Frame::Callee { node, env, capture } => {
                let args = Vec::new();
                self.call_args(node, env, capture, value, args)?;
            }
            Frame::Args { node, env, capture, callee, mut args } => {
                args.push(Some(value));
                self.call_args(node, env, capture, callee, args)?;
            }
            Frame::Return { closure, mode } => {
                let value = if !value.is_result() && self.fallible(&closure)? {
                    Value::ok(value)
                } else {
                    value
                };
                match mode {
                    ReturnMode::Forward if value.is_error() => self.give(Value::err(value)),
                    ReturnMode::Propagate => self.give_checked(value, false),
                    _ => self.give(value),
                }
            }
            Frame::Handler(frame) => handlers::resume(self, frame, value)?,
            Frame::Pattern(frame) => patterns::resume(self, frame, value)?,
            Frame::Capture { infer } => {
                self.give(if infer && !value.is_result() { Value::ok(value) } else { value });
            }
            Frame::Data(frame) => data::resume(self, frame, value)?,
            Frame::Builtin(frame) => builtins::resume(self, *frame, value)?,
            Frame::Fast(frame) => crate::fast::resume(self, frame, value)?,
            Frame::Interp { node, env, index, mut text } => {
                display(&mut text, &value);
                self.interp(node, env, index, text)?;
            }
            Frame::Leave { is_break } => {
                self.transfer(if is_break {
                    Transfer::Break(value)
                } else {
                    Transfer::Return(value)
                });
            }
            Frame::Loop { node, env, phase } => {
                let Node::Loop { kind, body } = code.node(node) else {
                    return Err(internal("not a loop"));
                };
                match (kind, phase) {
                    (LoopNode::Loop, _) => {
                        self.push(Frame::Loop { node, env, phase: LoopPhase::Body });
                        self.eval_next(*body, env, false);
                    }
                    (LoopNode::While(cond), LoopPhase::Body) => {
                        self.push(Frame::Loop { node, env, phase: LoopPhase::Cond });
                        self.eval_next(*cond, env, false);
                    }
                    (LoopNode::While(_), _) => match value {
                        Value::Bool(true) => {
                            self.push(Frame::Loop { node, env, phase: LoopPhase::Body });
                            self.eval_next(*body, env, false);
                        }
                        Value::Bool(false) => self.give(Value::Unit),
                        other => {
                            return Err(defect(
                                codes::TYPE_MISMATCH,
                                format!(
                                    "while condition must be a Bool, got {}",
                                    format_value(&other)
                                ),
                                Some(code.span(node)),
                            ));
                        }
                    },
                    (LoopNode::For { .. }, LoopPhase::Iter { list, next }) => {
                        self.iterate(node, env, list, next)?;
                    }
                    (LoopNode::For { .. }, LoopPhase::Count { next, bound, step }) => {
                        self.count(node, env, next, bound, step)?;
                    }
                    (LoopNode::For { .. }, LoopPhase::Scalars { text, next }) => {
                        self.scalars(node, env, text, next)?;
                    }
                    // The body completed, or `continue`d: request the next item.
                    (LoopNode::For { .. }, LoopPhase::Step { state }) => {
                        self.advance(node, env, state)?;
                    }
                    // `Start` answered the first state.
                    (LoopNode::For { .. }, LoopPhase::Start) => self.advance(node, env, value)?,
                    (LoopNode::For { .. }, LoopPhase::Next) => self.stepped(node, env, value)?,
                    (LoopNode::For { traversal: Some((start, _)), .. }, LoopPhase::Items) => {
                        let binding =
                            Binding { name: TRAVERSAL_SOURCE.into(), value, mutable: false };
                        let scope = Some(self.heap.alloc(env, vec![binding]));
                        self.push(Frame::Loop { node, env: scope, phase: LoopPhase::Start });
                        self.eval_next(*start, scope, false);
                    }
                    (LoopNode::For { .. }, _) => match value {
                        Value::List(list) => self.iterate(node, env, list, 0)?,
                        Value::Range(r) => {
                            let (first, last) = (r.first.clone(), r.last.clone());
                            self.count(node, env, first, last, Int::from(1))?;
                        }
                        Value::Variant(v) if v.tag() == telos_ir::library::REVERSED_VIEW => {
                            let Some((start, bound, step)) =
                                v.fields().first().and_then(crate::views::descending)
                            else {
                                return Err(internal("a reversed view of an unknown source"));
                            };
                            self.count(node, env, start, bound, step)?;
                        }
                        Value::View(view) => match view.progression() {
                            Some((start, bound, step)) => {
                                self.count(node, env, start, bound, step)?;
                            }
                            None => {
                                let View::Scalars(text) = &*view else {
                                    return Err(internal("a view without a progression"));
                                };
                                self.scalars(node, env, Rc::clone(text), 0)?;
                            }
                        },
                        other => {
                            return Err(defect(
                                codes::TYPE_MISMATCH,
                                for_operand_message(&other),
                                Some(code.span(node)),
                            ));
                        }
                    },
                }
            }
            Frame::Complete { node } => {
                let Node::Complete { wrap, target, .. } = code.node(node) else {
                    return Err(internal("not a completion"));
                };
                let value =
                    crate::completion::complete(*wrap, *target, value).map_err(|other| {
                        defect(
                            codes::TYPE_MISMATCH,
                            format!(
                                "A transition must return (next state, reply), got {}",
                                format_value(&other)
                            ),
                            Some(code.span(node)),
                        )
                    })?;
                self.give(value);
            }
        }
        Ok(())
    }

    /// Leave the innermost running function with `value` as its result, as a return
    /// would (`expr?` on absence, §2.3.1).
    pub(crate) fn exit(&mut self, value: Value) -> Result<(), Diagnostic> {
        while let Some(frame) = self.frames.pop() {
            if let Frame::Return { .. } = frame {
                return self.resume(frame, value);
            }
            if let Frame::Fast(mut f) = frame
                && f.boundary
            {
                f.then = crate::fast::Then::Return;
                return crate::fast::resume(self, f, value);
            }
        }
        Err(internal("? exited outside a function"))
    }

    /// Unwind an expected error to the nearest completion boundary.
    fn unwind(&mut self, error: Value) -> Result<(), Diagnostic> {
        // A completion boundary always lies between a task scope or a task's base and
        // the failing code (the callback's own frame), so neither is reached here.
        while let Some(frame) = self.frames.pop() {
            match frame {
                // A compiled clause body is no boundary: it is left.
                Frame::Fast(f) if !f.boundary => {}
                Frame::Return { .. } | Frame::Fast(_) => {
                    self.give(Value::err(error));
                    return Ok(());
                }
                Frame::Handler(frame) => {
                    if handlers::unwind(self, frame, &error)? {
                        return Ok(());
                    }
                }
                Frame::Capture { .. } => {
                    self.give(Value::err(error));
                    return Ok(());
                }
                Frame::Builtin(b) if matches!(*b, BuiltinFrame::Bracket { .. }) => {
                    let BuiltinFrame::Bracket { release, resource, wrap } = *b else {
                        unreachable!()
                    };
                    return builtins::release(self, release, resource, wrap, Next::Fail(error));
                }
                // An actor's setup failed on its owner task: the owner's exit.
                Frame::Builtin(b) if matches!(*b, BuiltinFrame::TaskBase) => {
                    return crate::tasks::exit(self, Ok(Value::err(error)));
                }
                _ => {}
            }
        }
        Err(internal("an expected error escaped its function"))
    }

    /// Whether `closure` wraps a normal completion in `Ok` (`usesFailure`).
    pub(crate) fn fallible(&self, closure: &Closure) -> Result<bool, Diagnostic> {
        if let Some(known) = closure.fallible.get() {
            return Ok(known);
        }
        let mut stale = false;
        let mut lookup = |name: &str| match self.lookup(closure.env, name) {
            Ok(v) => v,
            Err(_) => {
                stale = true;
                None
            }
        };
        let result = self.code.fun(closure.fun).fallible.holds(&mut lookup);
        if stale {
            return Err(internal("stale environment"));
        }
        closure.fallible.set(Some(result));
        Ok(result)
    }

    // --- calls ----------------------------------------------------------------------------

    /// Evaluate the next argument of call `node` (skipping holes), or apply the callee
    /// once all are in.
    fn call_args(
        &mut self,
        node: NodeId,
        env: Env,
        capture: bool,
        callee: Value,
        mut args: Vec<Option<Value>>,
    ) -> Result<(), Diagnostic> {
        let code = Rc::clone(&self.code);
        let Node::Call { args: nodes, .. } = code.node(node) else {
            return Err(internal("not a call"));
        };
        while let Some(slot) = nodes.get(args.len()) {
            match slot {
                None => args.push(None),
                Some(arg) => {
                    // `Err(e)` and `e caused_by cause` take error values as data.
                    let arg_capture = callee.is_err_constructor()
                        || matches!(callee, Value::Builtin(builtins::Builtin::CausedBy));
                    self.push(Frame::Args { node, env, capture, callee, args });
                    self.eval_next(*arg, env, arg_capture);
                    return Ok(());
                }
            }
        }
        let site = Some(code.span(node));
        if args.iter().all(Option::is_some) {
            let args = args.into_iter().flatten().collect();
            return self.apply(callee, args, site, capture);
        }
        // Partial application: the callee must take exactly this many arguments.
        let arity = match &callee {
            Value::Closure(c) => Some(c.arity),
            Value::Partial(p) => Some(p.holes()),
            Value::Constructor(c) => Some(c.arity),
            Value::Handler(h) => handlers::arity(h),
            Value::Builtin(b) => Some(b.arity()),
            _ => None,
        };
        if arity != Some(args.len()) {
            return Err(defect(
                codes::ARITY_MISMATCH,
                "Invalid partial application: account for every parameter",
                site,
            ));
        }
        self.give(Value::Partial(Rc::new(Partial::new(callee, args))));
        Ok(())
    }

    /// Call `callee` with `args` (`apply`). `site` is the call's `(`, `None` for a host
    /// call. `capture` as in [`Control::Eval`].
    pub(crate) fn apply(
        &mut self,
        mut callee: Value,
        mut args: Vec<Value>,
        site: Option<Span>,
        capture: bool,
    ) -> Result<(), Diagnostic> {
        loop {
            match callee {
                Value::Closure(closure) => return self.call_closure(closure, args, site, capture),
                Value::Partial(partial) => {
                    if args.len() != partial.holes {
                        return Err(defect(
                            codes::ARITY_MISMATCH,
                            format!(
                                "partial expects {} argument(s), got {}",
                                partial.holes,
                                args.len()
                            ),
                            site,
                        ));
                    }
                    let mut rest = args.into_iter();
                    args = partial
                        .args
                        .iter()
                        .map(|slot| slot.clone().or_else(|| rest.next()).unwrap_or(Value::Unit))
                        .collect();
                    callee = partial.callee.clone();
                }
                Value::Constructor(ctor) => {
                    if args.len() != ctor.arity {
                        return Err(defect(
                            codes::ARITY_MISMATCH,
                            format!(
                                "{} expects {} field(s), got {}",
                                ctor.tag,
                                ctor.arity,
                                args.len()
                            ),
                            site,
                        ));
                    }
                    let callee = Value::Constructor(Rc::clone(&ctor));
                    if callee.is_err_constructor() && !args.first().is_some_and(Value::is_error) {
                        return Err(defect(
                            codes::ERR_OPERAND,
                            "Err expects a declared error",
                            site,
                        ));
                    }
                    let value = Value::Variant(Rc::new(Variant::new(
                        ctor.family.clone(),
                        ctor.tag.clone(),
                        args,
                    )));
                    self.give_checked(value, capture);
                    return Ok(());
                }
                Value::Handler(h) => return handlers::apply(self, &h, args, site, capture),
                Value::Builtin(b) => return builtins::apply(self, &b, args, site, capture),
                other => {
                    return Err(defect(
                        codes::NOT_CALLABLE,
                        format!("{} is not callable", format_value(&other)),
                        site,
                    ));
                }
            }
        }
    }

    /// Remove a caller whose only remaining work is forwarding the result.
    /// Inspect the continuation after argument evaluation. Tail blocks, selected
    /// branches and match arms already leave no frame of their own.
    fn forward_tail_call(&mut self, callee: &Rc<Closure>) -> Result<bool, Diagnostic> {
        let mut at = self.frames.len();
        let mut returning = false;
        while let Some(index) = at.checked_sub(1) {
            match self.frames.get(index) {
                Some(Frame::RowComplete { wrap: None }) => {}
                Some(Frame::Leave { is_break: false }) => returning = true,
                // An explicit return skips the remaining statements and loops.
                Some(Frame::Block { .. } | Frame::Loop { .. } | Frame::Complete { .. })
                    if returning => {}
                Some(Frame::Return { closure, .. }) => {
                    // Checked programs express wrapping with separate frames. In
                    // unchecked programs a caller may still owe an implicit Ok.
                    // Never resolve a captured mutable binding before completion.
                    if !Rc::ptr_eq(closure, callee)
                        && !matches!(
                            self.code.fun(closure.fun).fallible,
                            crate::fallible::Fallible::No
                        )
                        && (closure.env.is_some() || self.fallible(closure)?)
                    {
                        return Ok(false);
                    }
                    while self.frames.len() > index {
                        self.frames.pop();
                    }
                    return Ok(true);
                }
                // A compiled caller whose delegated tail is running.
                Some(Frame::Fast(f)) if f.in_tail() => {
                    while self.frames.len() > index {
                        self.frames.pop();
                    }
                    return Ok(true);
                }
                // Includes prompts, cleanup, wrapping and ordinary non-tail work.
                _ => break,
            }
            at = index;
        }
        Ok(false)
    }

    fn call_closure(
        &mut self,
        closure: Rc<Closure>,
        args: Vec<Value>,
        site: Option<Span>,
        capture: bool,
    ) -> Result<(), Diagnostic> {
        self.check_arity(&closure, &args, site)?;
        let mode = if capture {
            ReturnMode::Capture
        } else if self.forward_tail_call(&closure)? {
            ReturnMode::Forward
        } else {
            ReturnMode::Propagate
        };
        self.enter(closure, args, mode)
    }

    /// Call `closure` in place of a compiled caller that already left the stack (its
    /// tail call): an `error` result is forwarded as `Err`.
    pub(crate) fn call_closure_tail(
        &mut self,
        closure: Rc<Closure>,
        args: Vec<Value>,
        site: Option<Span>,
    ) -> Result<(), Diagnostic> {
        self.check_arity(&closure, &args, site)?;
        self.enter(closure, args, ReturnMode::Forward)
    }

    fn check_arity(
        &self,
        closure: &Closure,
        args: &[Value],
        site: Option<Span>,
    ) -> Result<(), Diagnostic> {
        if args.len() != closure.arity {
            return Err(defect(
                codes::ARITY_MISMATCH,
                format!(
                    "{} expects {} argument(s), got {}",
                    closure.name().unwrap_or("closure"),
                    closure.arity,
                    args.len()
                ),
                site,
            ));
        }
        Ok(())
    }

    /// Start `closure`'s body on `args`: on the fast path when it is compiled,
    /// otherwise in a scope binding its parameters.
    fn enter(
        &mut self,
        closure: Rc<Closure>,
        args: Vec<Value>,
        mode: ReturnMode,
    ) -> Result<(), Diagnostic> {
        let (args, mode) = match crate::fast::frame(self, &closure, args, mode) {
            Ok(frame) => {
                self.push(Frame::Fast(frame));
                self.give(Value::Unit);
                return Ok(());
            }
            Err(back) => back,
        };
        let code = Rc::clone(&self.code);
        let fun = code.fun(closure.fun);
        let (env, owned) = if args.is_empty() {
            (closure.env, false)
        } else {
            let bindings = fun
                .params
                .iter()
                .zip(args)
                .map(|(name, value)| Binding { name: name.clone(), value, mutable: false })
                .collect();
            (Some(self.heap.alloc(closure.env, bindings)), true)
        };
        self.push(Frame::Return { closure, mode });
        if matches!(code.node(fun.body), Node::Block(_)) {
            self.start_block(fun.body, env, owned)
        } else {
            // A completed body ending in `let` or empty (§8.3.2): its own node.
            self.eval_next(fun.body, env, false);
            Ok(())
        }
    }
}

pub(crate) fn bool_operands(op: BinaryOp, span: Span) -> Diagnostic {
    defect(codes::TYPE_MISMATCH, format!("{} expects Bool operands", op.as_str()), Some(span))
}

/// `evalBinary` once both operands are known.
pub(crate) fn binary(
    op: BinaryOp,
    left: Value,
    right: Value,
    span: Span,
) -> Result<Value, Diagnostic> {
    match op {
        BinaryOp::And | BinaryOp::Or => match right {
            Value::Bool(_) => Ok(right),
            _ => Err(bool_operands(op, span)),
        },
        BinaryOp::Eq | BinaryOp::NotEq => {
            if !is_comparable(&left) || !is_comparable(&right) {
                return Err(defect(
                    codes::NOT_COMPARABLE,
                    format!(
                        "Cannot compare {} and {} with {}",
                        format_value(&left),
                        format_value(&right),
                        op.as_str()
                    ),
                    Some(span),
                ));
            }
            Ok(Value::Bool(values_equal(&left, &right) == (op == BinaryOp::Eq)))
        }
        _ => {
            if let (Value::Float(a), Value::Float(b)) = (&left, &right) {
                return float_binary(op, *a, *b, span);
            }
            let (Value::Int(a), Value::Int(b)) = (&left, &right) else {
                return Err(defect(
                    codes::TYPE_MISMATCH,
                    format!(
                        "{} expects Int operands, got {} and {}",
                        op.as_str(),
                        format_value(&left),
                        format_value(&right)
                    ),
                    Some(span),
                ));
            };
            Ok(match op {
                BinaryOp::Add => Value::Int(a.add(b)),
                BinaryOp::Sub => Value::Int(a.sub(b)),
                BinaryOp::Mul => Value::Int(a.mul(b)),
                BinaryOp::Div => Value::Int(a.div(b).ok_or_else(|| division_by_zero(op, span))?),
                BinaryOp::Rem => Value::Int(a.rem(b).ok_or_else(|| division_by_zero(op, span))?),
                BinaryOp::Lt => Value::Bool(a < b),
                BinaryOp::LtEq => Value::Bool(a <= b),
                BinaryOp::Gt => Value::Bool(a > b),
                // Not materialized: the bounds only (spec §2.3.7).
                BinaryOp::Range => {
                    Value::Range(Rc::new(IntRange { first: a.clone(), last: b.clone() }))
                }
                _ => Value::Bool(a >= b),
            })
        }
    }
}

/// Division by zero is a defect (provisional: audit decision P9 leaves open whether
/// it is a typed failure instead).
fn division_by_zero(op: BinaryOp, span: Span) -> Diagnostic {
    defect(codes::DIVISION_BY_ZERO, format!("Division by zero in {}", op.as_str()), Some(span))
}

/// A binary operator on two floats (IEEE 754 binary64; provisional: audit decision
/// P9). A result that is not finite is a defect; `%` takes Int operands only.
fn float_binary(op: BinaryOp, a: f64, b: f64, span: Span) -> Result<Value, Diagnostic> {
    let value = match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        BinaryOp::Div if b == 0.0 => return Err(division_by_zero(op, span)),
        BinaryOp::Div => a / b,
        BinaryOp::Lt => return Ok(Value::Bool(a < b)),
        BinaryOp::LtEq => return Ok(Value::Bool(a <= b)),
        BinaryOp::Gt => return Ok(Value::Bool(a > b)),
        BinaryOp::GtEq => return Ok(Value::Bool(a >= b)),
        _ => {
            return Err(defect(
                codes::TYPE_MISMATCH,
                format!("{} expects Int operands", op.as_str()),
                Some(span),
            ));
        }
    };
    if !value.is_finite() {
        return Err(defect(
            codes::FLOAT_OVERFLOW,
            format!("{} overflowed the Float range", op.as_str()),
            Some(span),
        ));
    }
    Ok(Value::Float(value))
}

/// How an interpolated value displays (provisional: audit decision P7): a string as
/// its text, a number or `Bool` as written; anything else as it prints.
pub(crate) fn display(out: &mut String, value: &Value) {
    match value {
        Value::Str(s) => out.push_str(s),
        Value::Float(x) => out.push_str(&format_float(*x)),
        other => out.push_str(&format_value(other)),
    }
}

/// Report the scopes and values `frame` keeps alive.
pub(crate) fn trace_frame(frame: &Frame, t: &mut Tracer) {
    match frame {
        Frame::Block { env, .. } | Frame::If { env, .. } | Frame::BinaryLeft { env, .. } => {
            t.env(*env)
        }
        Frame::Callee { env, .. } => t.env(*env),
        Frame::Tuple { env, items, .. } => {
            t.env(*env);
            items.iter().for_each(|v| t.value(v));
        }
        Frame::Args { env, callee, args, .. } => {
            t.env(*env);
            t.value(callee);
            args.iter().flatten().for_each(|v| t.value(v));
        }
        Frame::BinaryRight { left, .. } => t.value(left),
        Frame::IndexObject { env, .. } => t.env(*env),
        Frame::IndexOperand { object, .. } => t.value(object),
        Frame::Place { env, values, .. } => {
            t.env(*env);
            values.iter().for_each(|v| t.value(v));
        }
        Frame::Return { closure, .. } => t.env(closure.env),
        Frame::Fast(f) => crate::fast::trace(f, t),
        Frame::Negate { .. }
        | Frame::Fit { .. }
        | Frame::Propagate { .. }
        | Frame::Forward { .. }
        | Frame::RowComplete { .. }
        | Frame::Complete { .. }
        | Frame::Capture { .. }
        | Frame::Leave { .. } => {}
        Frame::Interp { env, .. } => t.env(*env),
        Frame::Loop { env, phase, .. } => {
            t.env(*env);
            // Traced as one value, not item by item: a list that holds no environment is
            // skipped in constant time and a shared one is traced once per collection.
            // Visiting every item here made each collection during a `for` cost the
            // list's length, and a long loop quadratic.
            if let LoopPhase::Iter { list, .. } = phase {
                t.value(&Value::List(Rc::clone(list)));
            }
        }
        Frame::Builtin(f) => builtins::trace_frame(f, t),
        Frame::Handler(f) => handlers::trace_frame(f, t),
        Frame::Pattern(f) => patterns::trace_frame(f, t),
        Frame::Data(f) => data::trace_frame(f, t),
    }
}

/// `*` on `value` under the row projection `wrap` (§5.8.2): `Ok(Ok(payload))` to
/// continue, `Ok(Err(value))` to return a failure or absence unchanged, `Err(value)`
/// when the value does not have the shape.
pub(crate) fn forward(wrap: Option<Wrap>, value: Value) -> Result<Result<Value, Value>, Value> {
    fn layer(value: Value, family: &Family, good: &str) -> Result<Result<Value, Value>, Value> {
        match &value {
            Value::Variant(v) if v.family() == family => {
                if v.tag() == good {
                    Ok(Ok(v.fields().first().cloned().unwrap_or(Value::Unit)))
                } else {
                    Ok(Err(value))
                }
            }
            _ => Err(value),
        }
    }
    match wrap {
        None => Ok(Ok(value)),
        Some(Wrap::Discard) => Err(value),
        Some(Wrap::Ok) => layer(value, &Family::Result, "Ok"),
        Some(Wrap::Some) => layer(value, &Family::Option, "Some"),
        Some(Wrap::OkSome) => match layer(value.clone(), &Family::Result, "Ok")? {
            Ok(inner) => match layer(inner, &Family::Option, "Some")? {
                Ok(payload) => Ok(Ok(payload)),
                Err(_) => Ok(Err(value)),
            },
            Err(early) => Ok(Err(early)),
        },
    }
}

/// The defect message for a `for` operand that cannot be traversed (spec §2.2,
/// §2.3.8). A `String` has no default traversal: the message names the view.
pub(crate) fn for_operand_message(value: &Value) -> String {
    match value {
        Value::Str(_) => format!(
            "for cannot traverse the String {}: it could mean bytes, Unicode scalar values or grapheme clusters. Write String.scalars(text) for its scalar values",
            format_value(value)
        ),
        other => format!(
            "for expects a List, a Range, a Range.by or reversed view, or String.scalars(text), got {}",
            format_value(other)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_values_stay_small() {
        // The default frame limit assumes frames of at most 72 bytes.
        assert!(size_of::<Frame>() <= 72, "Frame is {} bytes", size_of::<Frame>());
        assert!(size_of::<Value>() <= 24, "Value is {} bytes", size_of::<Value>());
    }
}
