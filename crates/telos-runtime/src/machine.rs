//! The explicit-frame evaluator: the port of `evalBlock`, `evalExpr`, `evalBinary`,
//! `apply` and `callClosure` from `src/interpreter.ts`.
//!
//! The reference recurses through JS generators. Here a run is data: a [`Control`]
//! register saying what happens next and a stack of [`Frame`]s saying what to do with
//! the value it produces. [`Machine::run`] takes one transition at a time in a flat
//! loop, so recursion depth in Telos never becomes recursion depth in Rust; it is
//! bounded by [`Limits::max_frames`] instead, and a step budget lets the host regain
//! control from a long computation with nothing left on the native or Wasm stack.
//!
//! An expected error (a bare `error` value, `!` on `Err`) is [`Control::Fail`]: it
//! unwinds frames to the nearest completion boundary, the [`Frame::Return`] of the
//! function body, which completes with `Err(e)`. A defect (a type mismatch, an unknown
//! name) is a [`Diagnostic`] returned as `Err` from the transition; it ends the run.

use std::rc::Rc;

use telos_core::{Code as DiagCode, Diagnostic, Phase, Span};
use telos_syntax::ast::BinaryOp;

use crate::codes;
use crate::completion::Insertion;
use crate::data::{self, DataFrame};
use crate::handlers::{self, HandlerFrame};
use crate::heap::{Binding, EnvPtr, Heap, Location, Tracer};
use crate::ir::{Code, Node, NodeId, StmtKind};
use crate::lower::{Global, Globals};
use crate::patterns::{self, PatternFrame};
use crate::value::{
    Closure, Family, Partial, Tuple, Value, Variant, format_value, is_comparable, values_equal,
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
    /// recursive function takes about two frames per level.
    pub max_frames: usize,
    /// The most scopes the run's heap may hold after a collection.
    pub max_scopes: usize,
}

impl Default for Limits {
    /// 2^21 frames (about a million levels of simple recursion; frames are at most
    /// 72 bytes, so under 150 MiB) and 2^22 scopes.
    fn default() -> Self {
        Self { max_frames: 1 << 21, max_scopes: 1 << 22 }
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
    /// Left operand of a binary operator.
    BinaryLeft { node: NodeId, env: Env },
    /// Right operand of a binary operator.
    BinaryRight { node: NodeId, left: Value },
    /// Operand of `!`.
    Propagate { node: NodeId },
    /// The callee of call `node`.
    Callee { node: NodeId, env: Env, capture: bool },
    /// The arguments of call `node`; `args` are those evaluated, `None` for holes.
    Args { node: NodeId, env: Env, capture: bool, callee: Value, args: Vec<Option<Value>> },
    /// The body of `closure`: the completion boundary of a call.
    Return { closure: Rc<Closure>, capture: bool },
    /// Owned by [`handlers`].
    #[allow(dead_code, reason = "constructed once handlers are implemented")]
    Handler(HandlerFrame),
    /// Owned by [`patterns`].
    #[allow(dead_code, reason = "constructed once patterns are implemented")]
    Pattern(PatternFrame),
    /// Owned by [`data`].
    Data(DataFrame),
    /// A completed tail waiting for its value (§8.3.2).
    Complete { node: NodeId },
}

/// The state of one run.
#[derive(Debug)]
pub struct Machine {
    pub(crate) code: Rc<Code>,
    pub(crate) globals: Rc<Globals>,
    pub(crate) heap: Heap,
    pub(crate) frames: Vec<Frame>,
    /// `None` once the run has finished.
    pub(crate) control: Option<Control>,
    pub(crate) limits: Limits,
}

/// The outcome of [`Machine::run`].
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The entry returned.
    Done(Value),
    /// The budget ran out; the run can continue.
    Paused,
}

/// A runtime defect at `span`.
pub(crate) fn defect(code: DiagCode, message: impl Into<String>, span: Option<Span>) -> Diagnostic {
    let d = Diagnostic::error(Phase::Runtime, code, message);
    match span {
        Some(span) => d.with_span(span),
        None => d,
    }
}

fn internal(message: &str) -> Diagnostic {
    defect(codes::INTERNAL, format!("Internal error: {message}"), None)
}

impl Machine {
    pub(crate) fn new(code: Rc<Code>, globals: Rc<Globals>, limits: Limits) -> Self {
        Self { code, globals, heap: Heap::default(), frames: Vec::new(), control: None, limits }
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

    /// Take up to `budget` transitions. A defect ends the run (`control` becomes
    /// `None`) and is returned as `Err`.
    pub(crate) fn run(&mut self, budget: u64) -> Result<Outcome, Diagnostic> {
        let result = self.run_inner(budget);
        if !matches!(result, Ok(Outcome::Paused)) {
            self.control = None;
            self.frames.clear();
        }
        result
    }

    fn run_inner(&mut self, budget: u64) -> Result<Outcome, Diagnostic> {
        for _ in 0..budget {
            match self.control.take() {
                None => return Err(internal("the run has ended")),
                Some(Control::Eval { node, env, capture }) => self.eval(node, env, capture)?,
                Some(Control::Return(value)) => match self.frames.pop() {
                    None => return Ok(Outcome::Done(value)),
                    Some(frame) => self.resume(frame, value)?,
                },
                Some(Control::Fail(error)) => self.unwind(error)?,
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
            if self.heap.wants_collection() || self.heap.live() > self.limits.max_scopes {
                self.collect();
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
        }
        Ok(Outcome::Paused)
    }

    /// Collect the heap. Roots: the control register, every frame and the globals.
    pub(crate) fn collect(&mut self) {
        let Self { heap, frames, control, globals, .. } = self;
        heap.collect(|t| {
            match control {
                Some(Control::Eval { env, .. }) => t.env(*env),
                Some(Control::Return(v) | Control::Fail(v)) => t.value(v),
                None => {}
            }
            for frame in frames.iter() {
                trace_frame(frame, t);
            }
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
            Node::Negate(operand) => {
                self.push(Frame::Negate { node: id });
                self.eval_next(*operand, env, false);
            }
            Node::Binary { left, .. } => {
                self.push(Frame::BinaryLeft { node: id, env });
                self.eval_next(*left, env, false);
            }
            Node::Propagate(operand) => {
                self.push(Frame::Propagate { node: id });
                self.eval_next(*operand, env, false);
            }
            Node::Call { callee, .. } => {
                self.push(Frame::Callee { node: id, env, capture });
                self.eval_next(*callee, env, false);
            }
            Node::Handler(h) => handlers::eval(self, h, env, capture)?,
            Node::Pattern(p) => patterns::eval(self, id, p, env, capture)?,
            Node::Data(d) => data::eval(self, id, d, env)?,
            Node::Complete { inner, .. } => {
                self.push(Frame::Complete { node: id });
                self.eval_next(*inner, env, false);
            }
            Node::Unsupported(feature) => {
                return Err(defect(
                    codes::UNSUPPORTED,
                    format!("{feature} is not supported by this runtime yet"),
                    span,
                ));
            }
        }
        Ok(())
    }

    fn unknown(&self, name: &str, what: &str, span: Option<Span>) -> Diagnostic {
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
            StmtKind::Assign { name, value } | StmtKind::SetField { root: name, value, .. } => {
                let span = Some(stmt.span);
                let at = match self
                    .heap
                    .lookup(env, name)
                    .map_err(|()| internal("stale environment"))?
                {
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
                self.push(Frame::Block { node, index, env, owned, assign: Some(at) });
                self.eval_next(*value, env, false);
            }
        }
        Ok(())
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
                    StmtKind::SetField { path, .. } => {
                        let at = assign.ok_or_else(|| internal("assignment without target"))?;
                        let root = self
                            .heap
                            .binding(at)
                            .map(|b| b.value.clone())
                            .ok_or_else(|| internal("stale environment"))?;
                        let updated = data::set_path(&root, path, value, Some(stmt.span))?;
                        if !self.heap.set(at, updated) {
                            return Err(internal("stale environment"));
                        }
                    }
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
                let Node::Tuple(nodes) = code.node(node) else {
                    return Err(internal("not a tuple"));
                };
                match nodes.get(items.len()) {
                    Some(&next) => {
                        self.push(Frame::Tuple { node, env, items });
                        self.eval_next(next, env, false);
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
                            format!("if condition must be a Bool, got {}", format_value(&other)),
                            Some(code.span(node)),
                        ));
                    }
                }
            }
            Frame::Negate { node } => match value {
                Value::Int(n) => self.give(Value::Int(n.neg())),
                other => {
                    return Err(defect(
                        codes::TYPE_MISMATCH,
                        format!("Cannot negate {}", format_value(&other)),
                        Some(code.span(node)),
                    ));
                }
            },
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
            Frame::Callee { node, env, capture } => {
                let args = Vec::new();
                self.call_args(node, env, capture, value, args)?;
            }
            Frame::Args { node, env, capture, callee, mut args } => {
                args.push(Some(value));
                self.call_args(node, env, capture, callee, args)?;
            }
            Frame::Return { closure, capture } => {
                let value = if !value.is_result() && self.fallible(&closure)? {
                    Value::ok(value)
                } else {
                    value
                };
                self.give_checked(value, capture);
            }
            Frame::Handler(frame) => handlers::resume(self, frame, value)?,
            Frame::Pattern(frame) => patterns::resume(self, frame, value)?,
            Frame::Data(frame) => data::resume(self, frame, value)?,
            Frame::Complete { node } => {
                let Node::Complete { wrap, target, .. } = code.node(node) else {
                    return Err(internal("not a completion"));
                };
                let value = Insertion::complete(*wrap, *target, value).map_err(|other| {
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
        }
        Err(internal("? exited outside a function"))
    }

    /// Unwind an expected error to the nearest completion boundary.
    fn unwind(&mut self, error: Value) -> Result<(), Diagnostic> {
        while let Some(frame) = self.frames.pop() {
            match frame {
                Frame::Return { .. } => {
                    self.give(Value::err(error));
                    return Ok(());
                }
                Frame::Handler(frame) => {
                    if handlers::unwind(self, frame, &error)? {
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        Err(internal("an expected error escaped its function"))
    }

    /// Whether `closure` wraps a normal completion in `Ok` (`usesFailure`).
    fn fallible(&self, closure: &Closure) -> Result<bool, Diagnostic> {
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
                    let arg_capture = callee.is_err_constructor();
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

    fn call_closure(
        &mut self,
        closure: Rc<Closure>,
        args: Vec<Value>,
        site: Option<Span>,
        capture: bool,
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
        self.push(Frame::Return { closure, capture });
        if matches!(code.node(fun.body), Node::Block(_)) {
            self.start_block(fun.body, env, owned)
        } else {
            // A completed body ending in `let` or empty (§8.3.2): its own node.
            self.eval_next(fun.body, env, false);
            Ok(())
        }
    }
}

fn bool_operands(op: BinaryOp, span: Span) -> Diagnostic {
    defect(codes::TYPE_MISMATCH, format!("{} expects Bool operands", op.as_str()), Some(span))
}

/// `evalBinary` once both operands are known.
fn binary(op: BinaryOp, left: Value, right: Value, span: Span) -> Result<Value, Diagnostic> {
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
                BinaryOp::Lt => Value::Bool(a < b),
                BinaryOp::LtEq => Value::Bool(a <= b),
                BinaryOp::Gt => Value::Bool(a > b),
                _ => Value::Bool(a >= b),
            })
        }
    }
}

fn trace_frame(frame: &Frame, t: &mut Tracer) {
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
        Frame::Return { closure, .. } => t.env(closure.env),
        Frame::Negate { .. } | Frame::Propagate { .. } | Frame::Complete { .. } => {}
        Frame::Handler(f) => handlers::trace_frame(f, t),
        Frame::Pattern(f) => patterns::trace_frame(f, t),
        Frame::Data(f) => data::trace_frame(f, t),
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
