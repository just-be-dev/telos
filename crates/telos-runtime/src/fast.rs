//! The fast path: functions compiled from [`Code`] to register bytecode, run by a
//! flat dispatch loop inside the explicit-frame machine.
//!
//! A function body the compiler accepts runs as one [`Frame::Fast`]: its locals live
//! in a register vector instead of heap scopes, names are resolved at load time
//! (locals to registers, globals to constants), control flow is jumps, and calls
//! between compiled functions push and pop frames without going through the
//! machine's transition loop. Everything else stays with the tree walker:
//!
//! - A function the compiler rejects runs as before (the tree walker is the
//!   reference and the fallback).
//! - Inside a compiled function, a sub-expression the compiler does not handle
//!   natively (records, `match`, effect operations, lambdas, ...) is *delegated*: the
//!   fast frame parks on the stack and the tree walker evaluates the node in a scope
//!   binding the locals the node names. Its value comes back as a return to the fast
//!   frame. Delegation is only allowed where a snapshot of the locals is
//!   indistinguishable from the live bindings: the node may not assign a local, a
//!   lambda in it may not see a `mut` local or a name bound again later, and
//!   `break`/`continue` may not leave it.
//!
//! The fast frame keeps the tree walker's protocol: it is a completion boundary like
//! [`Frame::Return`] (with the same [`ReturnMode`]), an expected error completes it
//! with `Err(e)`, a `return` transfer completes it, tail calls replace it, and its
//! state (registers, pc) lives in the frame, so a step budget can pause it, a
//! continuation capture moves it and the collector traces it. One bytecode
//! instruction is one step of the budget.
//!
//! The clause bodies of top-level implementations (`impl ... for E`) are compiled
//! the same way. A compiled body is *not* a completion boundary (`boundary` is
//! false): it runs where the tree walker would evaluate the body, an expected error
//! unwinds past it to the clause's function, `return`/`break` transfers pass it, and
//! a call in tail position hands over to the machine without leaving a frame, so
//! `k(x)` in a clause's tail is still a proper tail call. `!` unwinds from it as an
//! error does, as in the tree walker; bodies with `return` or the row forms (`*`,
//! row completion), which leave through the enclosing function, are rejected.

use std::collections::HashMap;
use std::rc::Rc;

use telos_core::{Diagnostic, Span};
use telos_ir::ast::{BinaryOp, TRAVERSAL_SOURCE, TRAVERSAL_STATE};

use crate::builtins::Builtin;
use crate::codes;
use crate::completion::{Apply as _, ROW_PARAM};
use crate::data::{DataNode, Entry};
use crate::heap::{Binding, EnvPtr, Location, Tracer};
use crate::int::Int;
use crate::ir::{Code, FnId, InterpNode, LoopNode, Node, NodeId, PlaceStep, StmtKind};
use crate::lower::{Global, Globals};
use crate::machine::{self, Frame, Machine, ReturnMode, defect, internal};
use crate::patterns::Pat;
use crate::value::{Closure, Family, Name, Partial, Record, Tuple, Value, Variant, format_value};

mod opt;

/// Counters of what leaves the fast path, for measurement (`telos-bench
/// --fallbacks`). Off unless [`stats::begin`] turned them on for this thread; the
/// counted places are already slow paths, so the check costs nothing measurable.
pub mod stats {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    thread_local! {
        static ON: Cell<bool> = const { Cell::new(false) };
        static COUNTS: RefCell<BTreeMap<String, u64>> = const { RefCell::new(BTreeMap::new()) };
    }

    /// Start counting on this thread, from zero.
    pub fn begin() {
        COUNTS.with(|c| c.borrow_mut().clear());
        ON.with(|on| on.set(true));
    }

    /// Stop counting and return the counts, by kind.
    #[must_use]
    pub fn end() -> Vec<(String, u64)> {
        ON.with(|on| on.set(false));
        COUNTS.with(|c| std::mem::take(&mut *c.borrow_mut())).into_iter().collect()
    }

    #[inline]
    pub(crate) fn on() -> bool {
        ON.with(Cell::get)
    }

    /// Count one event of the kind `key` gives, when counting.
    #[inline]
    pub(crate) fn count(key: impl FnOnce() -> String) {
        if on() {
            let key = key();
            COUNTS.with(|c| *c.borrow_mut().entry(key).or_default() += 1);
        }
    }
}

/// A short name of a node's kind, for [`stats`].
pub(crate) fn kind(code: &Code, node: NodeId) -> String {
    use crate::data::DataNode;
    use crate::handlers::HandlerNode;
    match code.node(node) {
        Node::Lambda(_) => "lambda".into(),
        Node::Pattern(p) if p.is_catch() => "catch".into(),
        Node::Pattern(_) => "match".into(),
        Node::Data(DataNode::Record(_)) => "record".into(),
        Node::Data(DataNode::Field { .. }) => "field".into(),
        Node::Data(DataNode::OptionalField { .. }) => "optional field".into(),
        Node::Data(DataNode::Coalesce { .. }) => "??".into(),
        Node::Data(DataNode::Absent { .. }) => "absent ?".into(),
        Node::Handler(HandlerNode::Member { .. }) => "member".into(),
        Node::Handler(HandlerNode::With { .. }) => "given".into(),
        Node::Handler(HandlerNode::Evidence { .. }) => "evidence".into(),
        Node::Handler(HandlerNode::Incoming { .. }) => "incoming".into(),
        Node::Handler(HandlerNode::Installed) => "installed".into(),
        other => format!("{other:?}").split([' ', '(', '{']).next().unwrap_or("?").to_owned(),
    }
}

/// A register index.
type Reg = u16;

/// A capture position (`Control::Eval`'s `capture`): never, always, or when the
/// callee in a register is `Err` or `caused_by`.
type Cap = u16;
const CAP_NO: Cap = u16::MAX;
const CAP_YES: Cap = u16::MAX - 1;

/// The most registers a frame may use.
const MAX_REGS: usize = (u16::MAX - 2) as usize;

/// The compiled functions of a program, by [`FnId`].
#[derive(Debug, Default)]
pub(crate) struct Table {
    /// By [`FnId`], then the clause bodies.
    fns: Vec<Option<FastFn>>,
    /// The index in `fns` of each compiled clause body.
    bodies: HashMap<NodeId, FnId>,
    /// Functions (the rest of `fns` are clause bodies).
    functions: usize,
    /// Why each function was not compiled, for coverage reports.
    rejected: Vec<(FnId, &'static str)>,
    /// Whether the effect runtime takes its shortcuts (see
    /// [`handlers`](crate::handlers)'s `tail_resume`). Off in the reference
    /// ([`Table::default`]), which runs the protocol as specified, so the differential
    /// tests compare the two.
    pub(crate) shortcuts: bool,
}

impl Table {
    fn get(&self, id: FnId) -> Option<&FastFn> {
        self.fns.get(id as usize).and_then(Option::as_ref)
    }

    /// Why function `id` was not compiled.
    fn why(&self, id: FnId) -> Option<&'static str> {
        self.rejected.iter().find(|(f, _)| *f == id).map(|(_, why)| *why)
    }

    /// `(compiled, total)` functions, and the reasons for the rest.
    pub(crate) fn coverage(&self) -> (usize, usize, &[(FnId, &'static str)]) {
        let fns = &self.fns[..self.functions];
        (fns.iter().filter(|f| f.is_some()).count(), fns.len(), &self.rejected)
    }
}

/// One compiled function.
#[derive(Debug)]
struct FastFn {
    ops: Box<[Op]>,
    consts: Box<[Value]>,
    aux: Box<[Aux]>,
    /// Registers per frame.
    regs: usize,
    /// Parameters (registers `0..params`).
    params: usize,
    /// The registers live where a frame parks waiting for a value; see [`Live`].
    live: Live,
}

/// The registers live at each resumption point of a function: the `pc` after an
/// instruction that parks the frame for a value (a call, a delegated node, a
/// selection). The collector traces only these registers of a parked frame and
/// clears the others on the stack, so a dead value (a closure already called)
/// keeps no scope or memory alive while the frame waits, as the tree walker's
/// continuation frames hold only what they still need. A frame paused by the budget
/// elsewhere (only the running frame can be) is traced whole.
#[derive(Debug, Default)]
struct Live {
    /// `u64` words per bit set.
    words: usize,
    /// Resumption `pc`s, ascending, with the index of their bit set in `bits`.
    at: Box<[(u32, u32)]>,
    bits: Box<[u64]>,
}

/// Which registers of a frame are roots.
enum Roots<'a> {
    All,
    None,
    /// The registers set in the bits, except the one the delivery will write.
    Some(&'a [u64], Option<Reg>),
}

impl Roots<'_> {
    fn has(&self, r: usize) -> bool {
        match self {
            Roots::All => true,
            Roots::None => false,
            Roots::Some(bits, skip) => {
                Some(r) != skip.map(usize::from) && bits[r / 64] & (1 << (r % 64)) != 0
            }
        }
    }
}

/// Where a free name was last found, and from which environment: an inline cache for
/// [`resolve`].
type Hint = std::cell::Cell<Option<(EnvPtr, Location)>>;

/// The binding of `name` in view of `env` ([`Heap::lookup`](crate::heap::Heap::lookup)),
/// answered from `hint` when the last lookup started from the same view. What a view
/// sees never changes: an `EnvPtr` names a scope (with its generation), how many of its
/// bindings are in view, and through its parent pointer the rest of the chain, and a
/// binding in view is never removed. So the same view finds the same binding while its
/// scope lives, which the generation check of [`Heap::binding`] confirms.
fn resolve(
    heap: &crate::heap::Heap,
    hint: &Hint,
    env: EnvPtr,
    name: &str,
) -> Result<Option<Location>, ()> {
    if let Some((seen, at)) = hint.get()
        && seen == env
        && heap.binding(at).is_some()
    {
        return Ok(Some(at));
    }
    let found = heap.lookup(Some(env), name)?;
    if let Some(at) = found {
        hint.set(Some((env, at)));
    }
    Ok(found)
}

/// Rarely used operands, out of line so [`Op`] stays small.
#[derive(Debug)]
enum Aux {
    /// The field of [`Op::GetField`], its read `node`, and the position in a
    /// record's (sorted) fields where the read last found it.
    Field { name: Name, node: NodeId, hint: std::cell::Cell<u32> },
    /// A free name: its global (for a closure without environment) and the `Var`.
    Free { name: Name, global: Option<u32>, node: NodeId, hint: Hint },
    /// The locals a delegated node sees.
    Snapshot(Box<[(Name, Reg)]>),
    /// The registers of a pattern's names, and where the pattern is.
    Bind { names: Box<[(Name, Reg)]>, at: PatAt },
    /// A place statement: block `node`, statement `index`, with `indices` operands.
    Place { node: NodeId, index: u32 },
    /// An assignment to a binding outside the function.
    Assign { name: Name, span: Span, hint: Hint },
    /// A defect found while compiling, raised when reached.
    Defect(Diagnostic),
    /// The callee of [`Op::CallGlobal`]: constant `k`, and the call.
    Global { k: u32, node: NodeId },
    /// The member of [`Op::Member`].
    Member { name: Name, construct: bool, node: NodeId },
    /// The function of [`Op::Lambda`] and the locals its closure sees.
    Lambda { fun: FnId, names: Box<[(Name, Reg)]> },
    /// Arm `arm` of `match` `node` ([`Op::Match`]): the registers of its names.
    Arm { node: NodeId, arm: u32, names: Box<[(Name, Reg)]> },
}

/// Where the pattern of [`Aux::Bind`] is.
#[derive(Debug, Clone, Copy)]
enum PatAt {
    /// `let pattern = ...`: statement `index` of block `node`.
    Let { node: NodeId, index: u32 },
    /// The binder of `for` loop `node`.
    For { node: NodeId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cmp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CondKind {
    If,
    While,
    /// A `match` arm's guard.
    Guard,
}

/// One instruction. `node` operands give the spans of defects, as the tree walker
/// reports them.
#[derive(Debug, Clone, Copy)]
enum Op {
    Const {
        dst: Reg,
        k: u32,
    },
    Int {
        dst: Reg,
        n: i32,
    },
    Move {
        dst: Reg,
        src: Reg,
    },
    /// A free name ([`Aux::Free`]); fails on an `error` value unless `cap`.
    Free {
        dst: Reg,
        aux: u32,
        cap: Cap,
    },
    /// Fail on an `error` value unless `cap`.
    CheckErr {
        reg: Reg,
        cap: Cap,
    },
    Arith {
        op: Arith,
        dst: Reg,
        a: Reg,
        b: Reg,
        node: NodeId,
    },
    ArithI {
        op: Arith,
        dst: Reg,
        a: Reg,
        n: i32,
        node: NodeId,
    },
    Cmp {
        op: Cmp,
        dst: Reg,
        a: Reg,
        b: Reg,
        node: NodeId,
    },
    CmpI {
        op: Cmp,
        dst: Reg,
        a: Reg,
        n: i32,
        node: NodeId,
    },
    /// Jump to `to` unless `a op b`.
    BrCmp {
        op: Cmp,
        a: Reg,
        b: Reg,
        to: u32,
        node: NodeId,
    },
    BrCmpI {
        op: Cmp,
        a: Reg,
        n: i32,
        to: u32,
        node: NodeId,
    },
    /// Jump to `to` if `a op b`: the test at the bottom of a rotated `while` loop,
    /// so an iteration ends in one instruction instead of a jump and a test.
    LoopCmp {
        op: Cmp,
        a: Reg,
        b: Reg,
        to: u32,
        node: NodeId,
    },
    LoopCmpI {
        op: Cmp,
        a: Reg,
        n: i32,
        to: u32,
        node: NodeId,
    },
    /// Any other binary operator.
    Binary {
        op: BinaryOp,
        dst: Reg,
        a: Reg,
        b: Reg,
        node: NodeId,
    },
    Negate {
        dst: Reg,
        a: Reg,
        node: NodeId,
    },
    Jump {
        to: u32,
    },
    /// Jump to `to` if `cond` is false; a defect if it is no `Bool`.
    JumpIfNot {
        cond: Reg,
        to: u32,
        node: NodeId,
        kind: CondKind,
    },
    /// The left operand of `&&` (`or` false) or `||`: must be a `Bool`; jump to `to`
    /// (keeping it as the result) if it decides.
    Short {
        reg: Reg,
        or: bool,
        to: u32,
        node: NodeId,
    },
    /// The right operand of `&&` or `||`: must be a `Bool`.
    BoolCheck {
        reg: Reg,
        or: bool,
        node: NodeId,
    },
    Tuple {
        dst: Reg,
        start: Reg,
        n: u16,
    },
    List {
        dst: Reg,
        start: Reg,
        n: u16,
    },
    Index {
        dst: Reg,
        obj: Reg,
        idx: Reg,
        node: NodeId,
    },
    /// `callee(args)`, the arguments in `start..start + n`.
    Call {
        dst: Reg,
        callee: Reg,
        start: Reg,
        n: u16,
        node: NodeId,
        cap: Cap,
        tail: bool,
    },
    /// `callee(args)` in a top-level function, where the callee is a global function
    /// ([`Aux::Global`]): no callee register, no free-name checks.
    CallGlobal {
        dst: Reg,
        aux: u32,
        start: Reg,
        n: u16,
        cap: Cap,
        tail: bool,
    },
    /// [`Op::CallGlobal`] once [`link`] has found that it always takes the fast
    /// path: the callee is compiled function `fun` (with no environment, as a
    /// global's), takes `n` arguments and is statically infallible, so the call
    /// skips the closure and [`direct`]'s checks.
    CallDirect {
        dst: Reg,
        fun: FnId,
        start: Reg,
        n: u16,
        cap: Cap,
        tail: bool,
    },
    /// `obj.name` of an effect, implementation or task ([`Aux::Member`]).
    Member {
        dst: Reg,
        obj: Reg,
        aux: u32,
    },
    /// A call with holes: the present arguments in `start..`.
    Partial {
        dst: Reg,
        callee: Reg,
        start: Reg,
        node: NodeId,
    },
    Ret {
        src: Reg,
    },
    /// Delegate `node` to the tree walker, seeing the locals of [`Aux::Snapshot`].
    Eval {
        dst: Reg,
        node: NodeId,
        cap: Cap,
        aux: u32,
        tail: bool,
    },
    Propagate {
        dst: Reg,
        src: Reg,
        node: NodeId,
    },
    /// `operand*` with the row evidence in `row`.
    Forward {
        dst: Reg,
        src: Reg,
        row: Reg,
        node: NodeId,
    },
    RowComplete {
        dst: Reg,
        src: Reg,
        row: Reg,
        node: NodeId,
    },
    Complete {
        dst: Reg,
        src: Reg,
        node: NodeId,
    },
    Interp {
        dst: Reg,
        start: Reg,
        node: NodeId,
    },
    /// Start a built-in `for` over the value in `src`: three registers from `slot`.
    ForStart {
        slot: Reg,
        src: Reg,
        node: NodeId,
    },
    /// The next item of the `for` in `slot` into `dst`, or jump to `to`.
    ForNext {
        slot: Reg,
        dst: Reg,
        to: u32,
    },
    /// The answer of `Iterate.Next` in `src`: item and state, or jump to `to`.
    Stepped {
        src: Reg,
        item: Reg,
        state: Reg,
        to: u32,
        node: NodeId,
    },
    /// Bind the names of a pattern ([`Aux::Bind`]) to parts of `src`.
    Bind {
        src: Reg,
        aux: u32,
    },
    /// Commit place statement [`Aux::Place`] to `root`, the index operands and then
    /// the value in `start..`.
    Place {
        root: Reg,
        start: Reg,
        aux: u32,
    },
    /// Check, then make, an assignment to an outer binding ([`Aux::Assign`]).
    CheckAssign {
        aux: u32,
    },
    Assign {
        src: Reg,
        aux: u32,
    },
    Defect {
        aux: u32,
    },
    /// A closure of [`Aux::Lambda`], as the tree walker's `Node::Lambda` makes it.
    Lambda {
        dst: Reg,
        aux: u32,
    },
    /// Record `node` from its entries' values in `start..`.
    Record {
        dst: Reg,
        start: Reg,
        node: NodeId,
    },
    /// A defect unless `reg` holds a record: spread entry `node` of a record.
    Spread {
        reg: Reg,
        node: NodeId,
    },
    /// Field read `obj.name` ([`Aux::Field`]): a record's field found at the
    /// position the read found it last (a check of one name), else by search;
    /// anything else (a handler's member, a defect) as [`Op::Field`].
    GetField {
        dst: Reg,
        obj: Reg,
        aux: u32,
    },
    /// Field read (or optional field read) `node` of the object in `obj`.
    Field {
        dst: Reg,
        obj: Reg,
        node: NodeId,
    },
    /// The value of `??` `node` in `src`: its payload into `dst` and jump to `to` if
    /// `Some`; fall through (to the fallback) if `None`.
    Coalesce {
        dst: Reg,
        src: Reg,
        to: u32,
        node: NodeId,
    },
    /// Match `src` against an arm's pattern ([`Aux::Arm`]), binding its names; jump
    /// to `to` if it does not match.
    Match {
        src: Reg,
        aux: u32,
        to: u32,
    },
    /// No arm of `match` `node` covers `src`.
    NoMatch {
        src: Reg,
        node: NodeId,
    },
    /// A function's tail call of itself, from the optimizer ([`opt`]): what
    /// [`Op::CallDirect`] in tail position does when the callee is the running
    /// function (its arguments in `start..` move down, the other registers are
    /// cleared, the frame forwards an `error` result), then it starts over at `pc`
    /// 0, without looking the code up again.
    Restart {
        start: Reg,
        n: u16,
    },
    /// The frame-limit check of a non-tail call whose callee the optimizer inlined
    /// ([`opt`]), so the inlined call fails where the call would have.
    FrameCheck,
}

// --- frames --------------------------------------------------------------------------

/// What a parked fast frame does with the value delivered to it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Then {
    /// Continue at `pc` (it was paused, or not started).
    Ignore,
    /// Store it in a register and continue.
    Store(Reg),
    /// Complete the function with it (a delegated tail).
    Return,
}

/// A running compiled function, a completion boundary like [`Frame::Return`], or a
/// compiled clause body, which is none: an expected error leaves it as the tree
/// walker's evaluation of the body would.
#[derive(Debug)]
pub(crate) struct FastFrame {
    /// The compiled code: a [`FnId`], or a clause body's index after them.
    fun: FnId,
    /// The closure's environment, or the clause body's scope.
    env: machine::Env,
    /// A function (not a clause body).
    pub(crate) boundary: bool,
    regs: Vec<Value>,
    pc: u32,
    pub(crate) then: Then,
    pub(crate) mode: ReturnMode,
}

impl FastFrame {
    fn code(c: Compiler<'_>, params: usize) -> FastFn {
        FastFn {
            // Set by [`compile_with`] once the code is final.
            live: Live::default(),
            ops: c.ops.into_boxed_slice(),
            consts: c.consts.into_boxed_slice(),
            aux: c.aux.into_boxed_slice(),
            regs: c.max.max(1),
            params,
        }
    }

    /// Whether the function's only remaining work is returning the value it waits
    /// for, so a tail call may replace it.
    pub(crate) fn in_tail(&self) -> bool {
        self.boundary && matches!(self.then, Then::Return)
    }
}

/// The registers of `f` that are roots: for a frame parked at a resumption point,
/// those live there.
fn roots<'a>(table: Option<&'a Table>, f: &FastFrame) -> Roots<'a> {
    let skip = match f.then {
        Then::Return => return Roots::None,
        Then::Store(r) => Some(r),
        Then::Ignore => None,
    };
    let Some(live) = table.and_then(|t| t.get(f.fun)).map(|c| &c.live) else {
        return Roots::All;
    };
    match live.at.binary_search_by_key(&f.pc, |&(pc, _)| pc) {
        Ok(i) => {
            let start = live.at[i].1 as usize * live.words;
            Roots::Some(&live.bits[start..start + live.words], skip)
        }
        Err(_) => Roots::All,
    }
}

/// Report the values a fast frame keeps alive.
pub(crate) fn trace(f: &FastFrame, t: &mut Tracer) {
    t.env(f.env);
    let table = t.fast.clone();
    let roots = roots(table.as_deref(), f);
    for (r, v) in f.regs.iter().enumerate() {
        if roots.has(r) {
            t.value(v);
        }
    }
}

/// Drop the values of `f`'s dead registers before a collection, so they hold no
/// memory either.
pub(crate) fn prune(table: &Table, f: &mut FastFrame) {
    let roots = roots(Some(table), f);
    if matches!(roots, Roots::All) {
        return;
    }
    for (r, v) in f.regs.iter_mut().enumerate() {
        if !roots.has(r) && !scalar(v) {
            *v = Value::Unit;
        }
    }
}

/// A few registers, inline (most instructions name at most four), on the heap past
/// that: [`effect`] runs once per instruction per analysis, at load.
#[derive(Default)]
struct Regs {
    len: usize,
    inline: [usize; 4],
    heap: Vec<usize>,
}

impl Regs {
    fn push(&mut self, r: usize) {
        if self.len < self.inline.len() {
            self.inline[self.len] = r;
            self.len += 1;
        } else {
            if self.heap.is_empty() {
                self.heap.extend_from_slice(&self.inline);
            }
            self.heap.push(r);
        }
    }
}

impl Extend<usize> for Regs {
    fn extend<I: IntoIterator<Item = usize>>(&mut self, items: I) {
        for r in items {
            self.push(r);
        }
    }
}

impl std::ops::Deref for Regs {
    type Target = [usize];
    fn deref(&self) -> &[usize] {
        if self.heap.is_empty() { &self.inline[..self.len] } else { &self.heap }
    }
}

/// What one instruction does to registers, for [`liveness`].
#[derive(Default)]
struct Effect {
    uses: Regs,
    /// Written on every edge out.
    kills: Regs,
    /// Written on the fall-through edge only.
    kills_next: Regs,
    falls: bool,
    to: Option<u32>,
    /// Parks the frame for a value delivered at `pc + 1`.
    parks: bool,
}

/// The registers `op` reads and writes. Reads may be over-approximated and writes
/// are listed only where they always happen: a mistake keeps a value alive longer,
/// never shorter.
#[allow(clippy::too_many_lines, reason = "one arm per instruction")]
fn effect(c: &Shape<'_>, op: Op) -> Effect {
    fn cap(e: &mut Effect, cap: Cap) {
        if cap != CAP_NO && cap != CAP_YES {
            e.uses.push(cap as usize);
        }
    }
    fn range(e: &mut Effect, start: Reg, n: usize) {
        e.uses.extend(start as usize..start as usize + n);
    }
    let mut e = Effect { falls: true, ..Effect::default() };
    match op {
        Op::Const { dst, .. } | Op::Int { dst, .. } => e.kills.push(dst as usize),
        Op::Move { dst, src } => {
            e.uses.push(src as usize);
            e.kills.push(dst as usize);
        }
        Op::Free { dst, cap: k, .. } => {
            cap(&mut e, k);
            e.kills.push(dst as usize);
        }
        Op::CheckErr { reg, cap: k } => {
            e.uses.push(reg as usize);
            cap(&mut e, k);
        }
        Op::Arith { dst, a, b, .. } | Op::Cmp { dst, a, b, .. } | Op::Binary { dst, a, b, .. } => {
            e.uses.extend([a as usize, b as usize]);
            e.kills.push(dst as usize);
        }
        Op::Index { dst, obj, idx, .. } => {
            e.uses.extend([obj as usize, idx as usize]);
            e.kills.push(dst as usize);
        }
        Op::ArithI { dst, a, .. } | Op::CmpI { dst, a, .. } | Op::Negate { dst, a, .. } => {
            e.uses.push(a as usize);
            e.kills.push(dst as usize);
        }
        Op::BrCmp { a, b, to, .. } | Op::LoopCmp { a, b, to, .. } => {
            e.uses.extend([a as usize, b as usize]);
            e.to = Some(to);
        }
        Op::BrCmpI { a, to, .. } | Op::LoopCmpI { a, to, .. } => {
            e.uses.push(a as usize);
            e.to = Some(to);
        }
        Op::Jump { to } => {
            e.falls = false;
            e.to = Some(to);
        }
        Op::JumpIfNot { cond: reg, to, .. } | Op::Short { reg, to, .. } => {
            e.uses.push(reg as usize);
            e.to = Some(to);
        }
        Op::BoolCheck { reg, .. } => e.uses.push(reg as usize),
        Op::Tuple { dst, start, n } | Op::List { dst, start, n } => {
            range(&mut e, start, n as usize);
            e.kills.push(dst as usize);
        }
        Op::Call { dst, callee, start, n, cap: k, tail, .. } => {
            e.uses.push(callee as usize);
            range(&mut e, start, n as usize);
            cap(&mut e, k);
            if tail {
                e.falls = false;
            } else {
                e.kills.push(dst as usize);
                e.parks = true;
            }
        }
        Op::CallGlobal { dst, start, n, cap: k, tail, .. }
        | Op::CallDirect { dst, start, n, cap: k, tail, .. } => {
            range(&mut e, start, n as usize);
            cap(&mut e, k);
            if tail {
                e.falls = false;
            } else {
                e.kills.push(dst as usize);
                e.parks = true;
            }
        }
        Op::Member { dst, obj, .. } => {
            e.uses.push(obj as usize);
            e.kills.push(dst as usize);
            e.parks = true;
        }
        Op::Partial { dst, callee, start, node } => {
            e.uses.push(callee as usize);
            let n = match c.code.node(node) {
                Node::Call { args, .. } => args.iter().filter(|a| a.is_some()).count(),
                _ => c.max,
            };
            range(&mut e, start, n);
            e.kills.push(dst as usize);
        }
        Op::Ret { src } => {
            e.uses.push(src as usize);
            e.falls = false;
        }
        Op::Eval { dst, cap: k, aux, tail, .. } => {
            match &c.aux[aux as usize] {
                Aux::Snapshot(names) => e.uses.extend(names.iter().map(|(_, r)| *r as usize)),
                _ => e.uses.extend(0..c.max),
            }
            cap(&mut e, k);
            if tail {
                e.falls = false;
            } else {
                e.kills.push(dst as usize);
                e.parks = true;
            }
        }
        Op::Propagate { dst, src, .. } | Op::Complete { dst, src, .. } => {
            e.uses.push(src as usize);
            e.kills.push(dst as usize);
        }
        Op::Forward { dst, src, row, .. } | Op::RowComplete { dst, src, row, .. } => {
            e.uses.extend([src as usize, row as usize]);
            e.kills.push(dst as usize);
        }
        Op::Interp { dst, start, node } => {
            let n = match c.code.node(node) {
                Node::Interp(parts) => {
                    parts.iter().filter(|p| matches!(p, InterpNode::Expr(_))).count()
                }
                _ => c.max,
            };
            range(&mut e, start, n);
            e.kills.push(dst as usize);
        }
        Op::ForStart { slot, src, .. } => {
            e.uses.push(src as usize);
            e.kills.extend(slot as usize..slot as usize + 3);
        }
        Op::ForNext { slot, dst, to } => {
            range(&mut e, slot, 3);
            e.kills_next.push(dst as usize);
            e.to = Some(to);
        }
        Op::Stepped { src, item, state, to, .. } => {
            e.uses.push(src as usize);
            e.kills_next.extend([item as usize, state as usize]);
            e.to = Some(to);
        }
        // The names it binds are not counted as written (conservative).
        Op::Bind { src, .. } => e.uses.push(src as usize),
        Op::Place { root, start, aux } => {
            e.uses.push(root as usize);
            let n = match &c.aux[aux as usize] {
                Aux::Place { node, index } => match c.code.node(*node) {
                    Node::Block(b) => match &b.stmts[*index as usize].kind {
                        StmtKind::SetField { path, .. } => {
                            path.iter().filter_map(PlaceStep::index).count()
                        }
                        _ => c.max,
                    },
                    _ => c.max,
                },
                _ => c.max,
            };
            range(&mut e, start, n + 1);
        }
        Op::CheckAssign { .. } => {}
        Op::Assign { src, .. } => e.uses.push(src as usize),
        Op::Defect { .. } => e.falls = false,
        Op::Lambda { dst, aux } => {
            match &c.aux[aux as usize] {
                Aux::Lambda { names, .. } => e.uses.extend(names.iter().map(|(_, r)| *r as usize)),
                _ => e.uses.extend(0..c.max),
            }
            e.kills.push(dst as usize);
            // It may yield to the machine for a collection.
            e.parks = true;
        }
        Op::Record { dst, start, node } => {
            let n = match c.code.node(node) {
                Node::Data(DataNode::Record(entries)) => entries.len(),
                _ => c.max,
            };
            range(&mut e, start, n);
            e.kills.push(dst as usize);
        }
        Op::Spread { reg, .. } => e.uses.push(reg as usize),
        Op::Field { dst, obj, .. } | Op::GetField { dst, obj, .. } => {
            e.uses.push(obj as usize);
            e.kills.push(dst as usize);
            // Selecting a handler's member runs something.
            e.parks = true;
        }
        // `dst` is written on the jump only: not counted.
        Op::Coalesce { src, to, .. } => {
            e.uses.push(src as usize);
            e.to = Some(to);
        }
        // The names it binds are not counted as written (conservative).
        Op::Match { src, to, .. } => {
            e.uses.push(src as usize);
            e.to = Some(to);
        }
        Op::NoMatch { src, .. } => {
            e.uses.push(src as usize);
            e.falls = false;
        }
        // Every register is written (the arguments) or cleared: nothing else is live
        // into the restart.
        Op::Restart { start, n } => {
            range(&mut e, start, n as usize);
            e.falls = false;
        }
        Op::FrameCheck => {}
    }
    e
}

/// The live registers of the compiled code at its resumption points, by a backward
/// dataflow over the instructions. Code too large to analyse cheaply gets none
/// (every register is traced).
fn liveness(c: &Shape<'_>, ops: &[Op]) -> Live {
    let effects: Vec<Effect> = ops.iter().map(|op| effect(c, *op)).collect();
    parks(&effects, live_in(c, &effects))
}

/// The [`Live`] sets of the code `effects` describe, from its live-in sets
/// ([`live_in`]; `None`: every register is a root).
fn parks(effects: &[Effect], analysis: Option<(usize, Vec<u64>)>) -> Live {
    let Some((words, live)) = analysis else {
        return Live::default();
    };
    let mut at = Vec::new();
    let mut bits = Vec::new();
    for (pc, e) in effects.iter().enumerate() {
        if e.parks {
            let resume = pc + 1;
            let index = u32::try_from(at.len()).unwrap_or(u32::MAX);
            at.push((u32::try_from(resume).unwrap_or(u32::MAX), index));
            bits.extend_from_slice(&live[resume * words..(resume + 1) * words]);
        }
    }
    Live { words, at: at.into_boxed_slice(), bits: bits.into_boxed_slice() }
}

/// What [`effect`] and [`liveness`] need of a function besides its instructions.
struct Shape<'a> {
    code: &'a Code,
    aux: &'a [Aux],
    /// Registers per frame.
    max: usize,
}

/// The registers live into each instruction of the code `effects` describe (and an
/// empty set past its end), `words` `u64`s per instruction: a backward dataflow.
/// `None` for code too large to analyse cheaply.
fn live_in(c: &Shape<'_>, effects: &[Effect]) -> Option<(usize, Vec<u64>)> {
    let n = effects.len();
    let regs = c.max.max(1);
    let words = regs.div_ceil(64);
    if n.saturating_mul(words) > 1 << 20 {
        return None;
    }
    let bit = |r: usize| (r / 64, 1u64 << (r % 64));
    // Live-in sets, one per instruction, and an empty one past the end.
    let mut live = vec![0u64; (n + 1) * words];
    let mut out = vec![0u64; words];
    let mut changed = true;
    while changed {
        changed = false;
        for pc in (0..n).rev() {
            let e = &effects[pc];
            out.fill(0);
            if e.falls {
                out.copy_from_slice(&live[(pc + 1) * words..(pc + 2) * words]);
                for &r in e.kills_next.iter().filter(|&&r| r < regs) {
                    let (w, b) = bit(r);
                    out[w] &= !b;
                }
            }
            if let Some(to) = e.to {
                let to = (to as usize).min(n);
                for (o, l) in out.iter_mut().zip(&live[to * words..(to + 1) * words]) {
                    *o |= l;
                }
            }
            for &r in e.kills.iter().filter(|&&r| r < regs) {
                let (w, b) = bit(r);
                out[w] &= !b;
            }
            for &r in e.uses.iter().filter(|&&r| r < regs) {
                let (w, b) = bit(r);
                out[w] |= b;
            }
            let at = &mut live[pc * words..(pc + 1) * words];
            if *at != *out {
                at.copy_from_slice(&out);
                changed = true;
            }
        }
    }
    Some((words, live))
}

/// Whether `closure` may run on the fast path: the compiled code assumes it never
/// wraps a completion in `Ok`. Its fallibility is decided without resolving a
/// captured binding early (as the tree walker's `forward_tail_call` avoids too): it
/// is `No` statically, or the closure has no environment, so its free names are
/// immutable globals.
fn eligible(m: &Machine, closure: &crate::value::Closure) -> Result<bool, Diagnostic> {
    if matches!(m.code.fun(closure.fun).fallible, crate::fallible::Fallible::No) {
        return Ok(true);
    }
    Ok(closure.env.is_none() && !m.fallible(closure)?)
}

/// The compiled code of `closure` for a direct call with `n` arguments, if it may
/// take the fast path.
fn direct<'t>(
    m: &Machine,
    table: &'t Table,
    closure: &crate::value::Closure,
    n: usize,
) -> Result<Option<&'t FastFn>, Diagnostic> {
    if closure.arity != n {
        return Ok(None);
    }
    match table.get(closure.fun) {
        Some(f) if f.params == n && eligible(m, closure)? => Ok(Some(f)),
        _ => Ok(None),
    }
}

/// The frame for calling compiled `closure` with `args`, if it is compiled and the
/// call may take the fast path; otherwise the arguments come back.
pub(crate) fn frame(
    m: &mut Machine,
    closure: &Rc<crate::value::Closure>,
    args: Vec<Value>,
    mode: ReturnMode,
) -> Result<FastFrame, (Vec<Value>, ReturnMode)> {
    let Some(f) = m.fast.get(closure.fun) else {
        stats::count(|| {
            let why = m.fast.why(closure.fun).unwrap_or("reference engine");
            format!("tree-walker call: not compiled ({why})")
        });
        return Err((args, mode));
    };
    // Values from a capture position (a host's arguments) may be `error` values,
    // which the compiled code assumes parameters are not.
    if args.len() != f.params
        || args.iter().any(Value::is_error)
        || !eligible(m, closure).unwrap_or(false)
    {
        stats::count(|| {
            let why = if args.len() != f.params {
                "arity"
            } else if args.iter().any(Value::is_error) {
                "an error argument"
            } else {
                "may wrap its completion"
            };
            format!("tree-walker call: compiled but {why}")
        });
        return Err((args, mode));
    }
    let n = f.regs;
    let mut regs = take_regs(m, n);
    for (slot, a) in regs.iter_mut().zip(args) {
        *slot = a;
    }
    Ok(FastFrame {
        fun: closure.fun,
        env: closure.env,
        boundary: true,
        regs,
        pc: 0,
        then: Then::Ignore,
        mode,
    })
}

fn take_regs(m: &mut Machine, n: usize) -> Vec<Value> {
    let mut regs = m.fast_pool.pop().unwrap_or_default();
    fill(&mut regs, n);
    regs
}

/// Grow `regs` to `n` registers of `()`: written out, as `Vec::resize` clones its
/// value through `Value::clone`, a call per register.
#[inline(always)]
fn fill(regs: &mut Vec<Value>, n: usize) {
    regs.extend(std::iter::repeat_with(|| Value::Unit).take(n.saturating_sub(regs.len())));
}

fn recycle(m: &mut Machine, mut regs: Vec<Value>) {
    if m.fast_pool.len() < 256 && regs.capacity() <= 1024 {
        // Popped one by one, so a scalar register costs no call to `Value`'s drop.
        while let Some(v) = regs.pop() {
            if scalar(&v) {
                std::mem::forget(v);
            }
        }
        m.fast_pool.push(regs);
    }
}

/// Deliver `value` to the parked fast frame `f` and run it.
pub(crate) fn resume(m: &mut Machine, mut f: FastFrame, value: Value) -> Result<(), Diagnostic> {
    match f.then {
        Then::Ignore => {}
        Then::Store(r) => f.regs[r as usize] = value,
        Then::Return => match complete(m, f, value) {
            Some(next) => f = next,
            None => return Ok(()),
        },
    }
    let mut fuel = m.fuel.saturating_add(1);
    let result = exec(m, f, &mut fuel);
    m.fuel = fuel;
    result
}

/// Apply `mode` to a normal completion: `Ok` to deliver, `Err` to fail.
fn returned(mode: &ReturnMode, value: Value) -> Result<Value, Value> {
    match mode {
        ReturnMode::Forward if value.is_error() => Ok(Value::err(value)),
        ReturnMode::Propagate if value.is_error() => Err(value),
        _ => Ok(value),
    }
}

/// Complete `f` normally with `value`. Returns the fast frame to continue with, or
/// `None` once the machine's control register holds what happens next.
fn complete(m: &mut Machine, f: FastFrame, value: Value) -> Option<FastFrame> {
    let outcome = returned(&f.mode, value);
    recycle(m, f.regs);
    deliver(m, outcome)
}

/// Deliver a completion (`Ok` a value, `Err` an expected error) to the frame below.
fn deliver(m: &mut Machine, mut outcome: Result<Value, Value>) -> Option<FastFrame> {
    loop {
        match m.frames.pop() {
            Some(Frame::Fast(caller)) if !caller.boundary && outcome.is_err() => {
                // A clause body is no completion boundary: the error goes on.
                recycle(m, caller.regs);
            }
            Some(Frame::Fast(mut caller)) => match outcome {
                // An expected error completes the caller with `Err(e)`.
                Err(e) => {
                    recycle(m, std::mem::take(&mut caller.regs));
                    outcome = Ok(Value::err(e));
                }
                Ok(v) => match caller.then {
                    Then::Store(r) => {
                        set(&mut caller.regs[r as usize], v);
                        return Some(caller);
                    }
                    Then::Ignore => return Some(caller),
                    Then::Return => {
                        outcome = returned(&caller.mode, v);
                        recycle(m, std::mem::take(&mut caller.regs));
                    }
                },
            },
            Some(other) => {
                m.frames.push(other);
                return finish(m, outcome);
            }
            None => return finish(m, outcome),
        }
    }
}

fn finish(m: &mut Machine, outcome: Result<Value, Value>) -> Option<FastFrame> {
    match outcome {
        Ok(v) => m.give(v),
        Err(e) => m.fail(e),
    }
    None
}

fn capturing(regs: &[Value], cap: Cap) -> bool {
    match cap {
        CAP_NO => false,
        CAP_YES => true,
        r => match &regs[r as usize] {
            v @ Value::Constructor(_) => v.is_err_constructor(),
            Value::Builtin(Builtin::CausedBy) => true,
            _ => false,
        },
    }
}

#[inline]
fn small(v: &Value) -> Option<i64> {
    match v {
        Value::Int(x) => x.to_i64(),
        _ => None,
    }
}

#[inline]
fn small_pair(a: &Value, b: &Value) -> Option<(i64, i64)> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Some((x.to_i64()?, y.to_i64()?)),
        _ => None,
    }
}

#[inline]
fn arith_small(op: Arith, a: i64, b: i64) -> Option<i64> {
    match op {
        Arith::Add => a.checked_add(b),
        Arith::Sub => a.checked_sub(b),
        Arith::Mul => a.checked_mul(b),
        Arith::Div if b != 0 => a.checked_div(b),
        Arith::Rem if b != 0 => a.checked_rem(b),
        Arith::Div | Arith::Rem => None,
    }
}

#[inline]
fn cmp_small(op: Cmp, a: i64, b: i64) -> bool {
    match op {
        Cmp::Lt => a < b,
        Cmp::Le => a <= b,
        Cmp::Gt => a > b,
        Cmp::Ge => a >= b,
        Cmp::Eq => a == b,
        Cmp::Ne => a != b,
    }
}

fn arith_op(op: Arith) -> BinaryOp {
    match op {
        Arith::Add => BinaryOp::Add,
        Arith::Sub => BinaryOp::Sub,
        Arith::Mul => BinaryOp::Mul,
        Arith::Div => BinaryOp::Div,
        Arith::Rem => BinaryOp::Rem,
    }
}

fn cmp_op(op: Cmp) -> BinaryOp {
    match op {
        Cmp::Lt => BinaryOp::Lt,
        Cmp::Le => BinaryOp::LtEq,
        Cmp::Gt => BinaryOp::Gt,
        Cmp::Ge => BinaryOp::GtEq,
        Cmp::Eq => BinaryOp::Eq,
        Cmp::Ne => BinaryOp::NotEq,
    }
}

// The arithmetic and comparison instructions are guarded fast paths: two `Int`s
// that fit an `i64` (and a result that does) are computed inline; anything else
// (a big `Int`, an overflow to promote, a `Float`, a type error with its span)
// goes to the tree walker's `machine::binary` out of line, so the dispatch loop
// keeps only the inline case.

/// `a op b` for any operands, as the tree walker computes it.
#[inline(always)]
fn compare(code: &Code, op: Cmp, a: &Value, b: &Value, node: NodeId) -> Result<bool, Diagnostic> {
    match small_pair(a, b) {
        Some((x, y)) => Ok(cmp_small(op, x, y)),
        None => compare_slow(code, op, a, b, node),
    }
}

/// `a op n` for a small `Int` constant `n`.
#[inline(always)]
fn compare_imm(code: &Code, op: Cmp, a: &Value, n: i32, node: NodeId) -> Result<bool, Diagnostic> {
    match small(a) {
        Some(x) => Ok(cmp_small(op, x, i64::from(n))),
        None => compare_slow(code, op, a, &Value::Int(Int::from(i64::from(n))), node),
    }
}

#[cold]
#[inline(never)]
fn compare_slow(
    code: &Code,
    op: Cmp,
    a: &Value,
    b: &Value,
    node: NodeId,
) -> Result<bool, Diagnostic> {
    match machine::binary(cmp_op(op), a.clone(), b.clone(), code.span(node))? {
        Value::Bool(b) => Ok(b),
        _ => Err(internal("a comparison without a Bool")),
    }
}

#[cold]
#[inline(never)]
fn arith_imm_slow(
    code: &Code,
    op: Arith,
    a: &Value,
    n: i32,
    node: NodeId,
) -> Result<Value, Diagnostic> {
    arith_slow(code, op, a, &Value::Int(Int::from(i64::from(n))), node)
}

#[cold]
#[inline(never)]
fn arith_slow(
    code: &Code,
    op: Arith,
    a: &Value,
    b: &Value,
    node: NodeId,
) -> Result<Value, Diagnostic> {
    machine::binary(arith_op(op), a.clone(), b.clone(), code.span(node))
}

/// Write `v` into a register: a scalar it replaces needs no drop.
#[inline(always)]
fn set(slot: &mut Value, v: Value) {
    if scalar(slot) {
        std::mem::forget(std::mem::replace(slot, v));
    } else {
        *slot = v;
    }
}

/// Whether `v` owns nothing (dropping it does nothing).
#[inline(always)]
fn scalar(v: &Value) -> bool {
    match v {
        Value::Unit | Value::Bool(_) | Value::Float(_) => true,
        Value::Int(n) => n.is_small(),
        _ => false,
    }
}

/// A copy of a register's value, without a call for a scalar.
#[inline(always)]
fn dup(v: &Value) -> Value {
    match v {
        Value::Unit => Value::Unit,
        Value::Bool(b) => Value::Bool(*b),
        Value::Float(x) => Value::Float(*x),
        Value::Int(n) if n.is_small() => Value::Int(n.clone()),
        other => other.clone(),
    }
}

fn take(v: &mut Value) -> Value {
    std::mem::replace(v, Value::Unit)
}

/// Whether the machine's next safe point would collect the heap or fail on its scope
/// limit, so code that allocates scopes yields to it.
fn collection_due(m: &Machine) -> bool {
    let over = m.heap.live() > m.limits.max_scopes;
    match m.limits.collection {
        machine::Collection::Adaptive => over || m.heap.wants_collection(),
        machine::Collection::EverySafePoint => true,
        machine::Collection::Never => over,
    }
}

/// The budget left while [`exec`] runs: a copy the dispatch loop keeps in a
/// register, written back to the caller's counter however `exec` returns (a
/// decrement through the `&mut` itself was a load and a store per instruction).
struct Fuel<'a> {
    left: u64,
    out: &'a mut u64,
}

impl std::ops::Deref for Fuel<'_> {
    type Target = u64;
    fn deref(&self) -> &u64 {
        &self.left
    }
}

impl std::ops::DerefMut for Fuel<'_> {
    fn deref_mut(&mut self) -> &mut u64 {
        &mut self.left
    }
}

impl Drop for Fuel<'_> {
    fn drop(&mut self) {
        *self.out = self.left;
    }
}

/// Run `f` until the tree walker takes over, the budget runs out or the run's entry
/// completes.
#[allow(clippy::too_many_lines, reason = "one dispatch loop")]
fn exec(m: &mut Machine, mut f: FastFrame, fuel: &mut u64) -> Result<(), Diagnostic> {
    let mut fuel = Fuel { left: *fuel, out: fuel };
    let table = Rc::clone(&m.fast);
    let code = Rc::clone(&m.code);
    let mut fun = table.get(f.fun).ok_or_else(|| internal("not a compiled function"))?;
    // The running frame's `pc`, kept out of `f` while it runs; written back before
    // `f` is parked.
    let mut pc = f.pc;

    // Complete the running frame with a value or an expected error, continuing with
    // the fast frame below it, if any.
    macro_rules! complete_with {
        ($outcome:expr) => {{
            let outcome = $outcome;
            recycle(m, std::mem::take(&mut f.regs));
            match deliver(m, outcome) {
                Some(next) => {
                    f = next;
                    pc = f.pc;
                    fun = table.get(f.fun).ok_or_else(|| internal("not compiled"))?;
                    continue;
                }
                None => return Ok(()),
            }
        }};
    }
    // An expected error completes the function with `Err(e)`.
    macro_rules! fail {
        ($e:expr) => {{
            let e = $e;
            if !f.boundary {
                // A clause body: the error unwinds the machine.
                recycle(m, std::mem::take(&mut f.regs));
                m.fail(e);
                return Ok(());
            }
            complete_with!(Ok(Value::err(e)))
        }};
    }
    // Enter compiled function `next` of closure `c` with the arguments in registers
    // `s..s + n`, directly: no machine transition.
    macro_rules! enter {
        ($callee:expr, $next:expr, $s:expr, $n:expr, $dst:expr, $cap:expr, $tail:expr) => {{
            let ((callee_fun, callee_env), next, s, n): (
                (FnId, machine::Env),
                &FastFn,
                usize,
                usize,
            ) = ($callee, $next, $s, $n);
            if $tail {
                // The tree walker's `forward_tail_call`: the callee replaces this
                // frame and forwards an `error` result as `Err`. Its registers are
                // this frame's: the arguments move down, the rest are cleared.
                let regs = &mut f.regs;
                for i in 0..n {
                    regs.swap(i, s + i);
                }
                for r in &mut regs[n..] {
                    set(r, Value::Unit);
                }
                if regs.len() < next.regs {
                    fill(regs, next.regs);
                } else {
                    regs.truncate(next.regs);
                }
                f.fun = callee_fun;
                f.env = callee_env;
                f.mode = ReturnMode::Forward;
            } else {
                // The machine's check after a transition, counting the running
                // frame, which is not on the stack.
                if m.frames.len() + 2 > m.limits.max_frames {
                    return Err(frame_limit(m));
                }
                let mode = if capturing(&f.regs, $cap) {
                    ReturnMode::Capture
                } else {
                    ReturnMode::Propagate
                };
                let mut fresh = take_regs(m, next.regs);
                for (slot, a) in fresh.iter_mut().zip(f.regs[s..s + n].iter_mut()) {
                    *slot = take(a);
                }
                f.then = Then::Store($dst);
                f.pc = pc;
                let caller = std::mem::replace(
                    &mut f,
                    FastFrame {
                        fun: callee_fun,
                        env: callee_env,
                        boundary: true,
                        regs: fresh,
                        pc: 0,
                        then: Then::Ignore,
                        mode,
                    },
                );
                m.push(Frame::Fast(caller));
            }
            pc = 0;
            fun = next;
            continue;
        }};
    }

    loop {
        if *fuel == 0 {
            f.then = Then::Ignore;
            f.pc = pc;
            m.push(Frame::Fast(f));
            m.give(Value::Unit);
            return Ok(());
        }
        *fuel -= 1;
        let op = fun.ops[pc as usize];
        pc += 1;
        let regs = &mut f.regs;
        match op {
            Op::Const { dst, k } => set(&mut regs[dst as usize], dup(&fun.consts[k as usize])),
            Op::Int { dst, n } => set(&mut regs[dst as usize], Value::Int(Int::from(i64::from(n)))),
            Op::Move { dst, src } => {
                let v = dup(&regs[src as usize]);
                set(&mut regs[dst as usize], v);
            }
            Op::Free { dst, aux, cap } => {
                let Aux::Free { name, global, node, hint } = &fun.aux[aux as usize] else {
                    return Err(internal("bad free name"));
                };
                let found = match (f.env, global) {
                    (None, Some(k)) => Some(fun.consts[*k as usize].clone()),
                    (None, None) => None,
                    (Some(env), _) => match resolve(&m.heap, hint, env, name)
                        .map_err(|()| internal("stale environment"))?
                    {
                        Some(at) => m.heap.binding(at).map(|b| b.value.clone()),
                        None => m.lookup(None, name)?,
                    },
                };
                let Some(value) = found else {
                    return Err(m.unknown(name, "name", Some(code.span(*node))));
                };
                let value = match &value {
                    Value::Constructor(c) if c.family == Family::Error && c.arity == 0 => {
                        Value::Variant(Rc::new(Variant::new(Family::Error, c.tag.clone(), vec![])))
                    }
                    _ => value,
                };
                if value.is_error() && !capturing(regs, cap) {
                    fail!(value);
                }
                regs[dst as usize] = value;
            }
            Op::CheckErr { reg, cap } => {
                if regs[reg as usize].is_error() && !capturing(regs, cap) {
                    let e = regs[reg as usize].clone();
                    fail!(e);
                }
            }
            Op::Arith { op, dst, a, b, node } => {
                let (x, y) = (&regs[a as usize], &regs[b as usize]);
                let v = match small_pair(x, y).and_then(|(x, y)| arith_small(op, x, y)) {
                    Some(r) => Value::Int(Int::from(r)),
                    None => arith_slow(&code, op, x, y, node)?,
                };
                set(&mut regs[dst as usize], v);
            }
            Op::ArithI { op, dst, a, n, node } => {
                let v =
                    match small(&regs[a as usize]).and_then(|x| arith_small(op, x, i64::from(n))) {
                        Some(r) => Value::Int(Int::from(r)),
                        None => arith_imm_slow(&code, op, &regs[a as usize], n, node)?,
                    };
                set(&mut regs[dst as usize], v);
            }
            Op::Cmp { op, dst, a, b, node } => {
                let v = compare(&code, op, &regs[a as usize], &regs[b as usize], node)?;
                set(&mut regs[dst as usize], Value::Bool(v));
            }
            Op::CmpI { op, dst, a, n, node } => {
                let v = compare_imm(&code, op, &regs[a as usize], n, node)?;
                set(&mut regs[dst as usize], Value::Bool(v));
            }
            Op::BrCmp { op, a, b, to, node } => {
                if !compare(&code, op, &regs[a as usize], &regs[b as usize], node)? {
                    pc = to;
                }
            }
            Op::BrCmpI { op, a, n, to, node } => {
                let holds = compare_imm(&code, op, &regs[a as usize], n, node)?;
                if !holds {
                    pc = to;
                }
            }
            Op::LoopCmp { op, a, b, to, node } => {
                if compare(&code, op, &regs[a as usize], &regs[b as usize], node)? {
                    pc = to;
                }
            }
            Op::LoopCmpI { op, a, n, to, node } => {
                let holds = compare_imm(&code, op, &regs[a as usize], n, node)?;
                if holds {
                    pc = to;
                }
            }
            Op::Binary { op, dst, a, b, node } => {
                let v = machine::binary(
                    op,
                    regs[a as usize].clone(),
                    regs[b as usize].clone(),
                    code.span(node),
                )?;
                set(&mut regs[dst as usize], v);
            }
            Op::Negate { dst, a, node } => {
                let v = match &regs[a as usize] {
                    Value::Int(n) => Value::Int(n.neg()),
                    Value::Float(x) => Value::Float(-x),
                    other => {
                        return Err(defect(
                            codes::TYPE_MISMATCH,
                            format!("Cannot negate {}", format_value(other)),
                            Some(code.span(node)),
                        ));
                    }
                };
                set(&mut regs[dst as usize], v);
            }
            Op::Jump { to } => pc = to,
            Op::JumpIfNot { cond, to, node, kind } => match &regs[cond as usize] {
                Value::Bool(true) => {}
                Value::Bool(false) => pc = to,
                other => {
                    let what = match kind {
                        CondKind::If => "conditional predicate must be a Bool",
                        CondKind::While => "while condition must be a Bool",
                        CondKind::Guard => "A guard must be a Bool",
                    };
                    return Err(defect(
                        codes::TYPE_MISMATCH,
                        format!("{what}, got {}", format_value(other)),
                        Some(code.span(node)),
                    ));
                }
            },
            Op::Short { reg, or, to, node } => match &regs[reg as usize] {
                Value::Bool(b) if *b == or => pc = to,
                Value::Bool(_) => {}
                _ => {
                    let op = if or { BinaryOp::Or } else { BinaryOp::And };
                    return Err(machine::bool_operands(op, code.span(node)));
                }
            },
            Op::BoolCheck { reg, or, node } => {
                if !matches!(regs[reg as usize], Value::Bool(_)) {
                    let op = if or { BinaryOp::Or } else { BinaryOp::And };
                    return Err(machine::bool_operands(op, code.span(node)));
                }
            }
            Op::Tuple { dst, start, n } | Op::List { dst, start, n } => {
                let s = start as usize;
                let items: Vec<Value> = regs[s..s + n as usize].iter_mut().map(take).collect();
                regs[dst as usize] = if matches!(op, Op::List { .. }) {
                    Value::list(items)
                } else {
                    Value::Tuple(Rc::new(Tuple::new(items)))
                };
            }
            Op::Index { dst, obj, idx, node } => {
                let v =
                    crate::lists::read(&regs[obj as usize], &regs[idx as usize], code.span(node))?;
                set(&mut regs[dst as usize], v);
            }
            Op::Call { dst, callee, start, n, node, cap, tail } => {
                let s = start as usize;
                let n = n as usize;
                let direct = match &regs[callee as usize] {
                    // A clause body's tail call leaves no frame of the body: the
                    // machine makes the call, as the tree walker does.
                    Value::Closure(c) if !tail || f.boundary => direct(m, &table, c, n)?,
                    _ => None,
                };
                if let Some(next) = direct {
                    let Value::Closure(c) = &regs[callee as usize] else {
                        return Err(internal("not a closure"));
                    };
                    let callee = (c.fun, c.env);
                    enter!(callee, next, s, n, dst, cap, tail);
                }
                let pure = match &regs[callee as usize] {
                    Value::Builtin(b) => crate::builtins::pure(
                        b,
                        &regs[s..s + n],
                        m.limits.max_list_items,
                        Some(code.span(node)),
                    ),
                    _ => None,
                };
                if let Some(result) = pure {
                    // As `builtins::apply` would give it, without a transition.
                    let v = result?;
                    if tail {
                        complete_with!(returned(&f.mode, v));
                    }
                    set(&mut regs[dst as usize], v);
                    continue;
                }
                match &regs[callee as usize] {
                    Value::Constructor(ctor) => {
                        let site = code.span(node);
                        if n != ctor.arity {
                            return Err(defect(
                                codes::ARITY_MISMATCH,
                                format!("{} expects {} field(s), got {}", ctor.tag, ctor.arity, n),
                                Some(site),
                            ));
                        }
                        let is_err = regs[callee as usize].is_err_constructor();
                        if is_err && !regs[s..s + n].first().is_some_and(Value::is_error) {
                            return Err(defect(
                                codes::ERR_OPERAND,
                                "Err expects a declared error",
                                Some(site),
                            ));
                        }
                        let ctor = Rc::clone(ctor);
                        let fields = regs[s..s + n].iter_mut().map(take).collect();
                        let v = Value::Variant(Rc::new(Variant::new(
                            ctor.family.clone(),
                            ctor.tag.clone(),
                            fields,
                        )));
                        if v.is_error() && !capturing(regs, cap) {
                            fail!(v);
                        }
                        if tail {
                            complete_with!(returned(&f.mode, v));
                        }
                        set(&mut regs[dst as usize], v);
                    }
                    _ => {
                        // The callee may be a local's own register.
                        let callee_value = regs[callee as usize].clone();
                        stats::count(|| match &callee_value {
                            Value::Builtin(b) => format!("machine call: builtin {b:?}"),
                            Value::Closure(_) => "machine call: closure".into(),
                            Value::Partial(_) => "machine call: partial".into(),
                            Value::Handler(_) => "machine call: handler".into(),
                            _ => "machine call: other".into(),
                        });
                        let args: Vec<Value> = regs[s..s + n].iter_mut().map(take).collect();
                        let capture = capturing(regs, cap) || cap_of(&callee_value, cap);
                        let site = Some(code.span(node));
                        m.fuel = *fuel;
                        if tail && !f.boundary {
                            recycle(m, std::mem::take(&mut f.regs));
                            return m.apply(callee_value, args, site, capture);
                        }
                        if tail && let Value::Closure(c) = &callee_value {
                            let c = Rc::clone(c);
                            recycle(m, std::mem::take(&mut f.regs));
                            return m.call_closure_tail(c, args, site);
                        }
                        f.then = if tail { Then::Return } else { Then::Store(dst) };
                        f.pc = pc;
                        m.push(Frame::Fast(f));
                        return m.apply(callee_value, args, site, capture);
                    }
                }
            }
            Op::CallDirect { dst, fun: callee, start, n, cap, tail } => {
                let next = table.get(callee).ok_or_else(|| internal("not compiled"))?;
                enter!((callee, None), next, start as usize, n as usize, dst, cap, tail);
            }
            Op::CallGlobal { dst, aux, start, n, cap, tail } => {
                let Aux::Global { k, node } = &fun.aux[aux as usize] else {
                    return Err(internal("bad global call"));
                };
                let Value::Closure(c) = &fun.consts[*k as usize] else {
                    return Err(internal("not a global function"));
                };
                let (s, n) = (start as usize, n as usize);
                if let Some(next) = direct(m, &table, c, n)? {
                    let callee = (c.fun, c.env);
                    enter!(callee, next, s, n, dst, cap, tail);
                }
                let callee_value = Value::Closure(Rc::clone(c));
                stats::count(|| "machine call: global closure".into());
                let site = Some(code.span(*node));
                let args: Vec<Value> = regs[s..s + n].iter_mut().map(take).collect();
                m.fuel = *fuel;
                if tail {
                    let Value::Closure(c) = callee_value else { unreachable!() };
                    recycle(m, std::mem::take(&mut f.regs));
                    return m.call_closure_tail(c, args, site);
                }
                f.then = Then::Store(dst);
                f.pc = pc;
                m.push(Frame::Fast(f));
                return m.apply(callee_value, args, site, false);
            }
            Op::Member { dst, obj, aux } => {
                let Aux::Member { name, construct, node } = &fun.aux[aux as usize] else {
                    return Err(internal("bad member"));
                };
                let span = Some(code.span(*node));
                if let Some(v) =
                    crate::handlers::member_value(&regs[obj as usize], name, *construct, span)?
                {
                    set(&mut regs[dst as usize], v);
                } else {
                    // Selecting runs something (a nullary request): as the tree
                    // walker's member frame does once the object is known.
                    let object = regs[obj as usize].clone();
                    f.then = Then::Store(dst);
                    m.fuel = *fuel;
                    f.pc = pc;
                    m.push(Frame::Fast(f));
                    return crate::handlers::select_member(m, object, name, *construct, span);
                }
            }
            Op::Partial { dst, callee, start, node } => {
                let Node::Call { args: slots, .. } = code.node(node) else {
                    return Err(internal("not a call"));
                };
                let mut next = start as usize;
                let mut args = Vec::with_capacity(slots.len());
                for slot in slots.iter() {
                    args.push(slot.map(|_| {
                        next += 1;
                        take(&mut regs[next - 1])
                    }));
                }
                let callee = regs[callee as usize].clone();
                let arity = match &callee {
                    Value::Closure(c) => Some(c.arity),
                    Value::Partial(p) => Some(p.holes()),
                    Value::Constructor(c) => Some(c.arity),
                    Value::Handler(h) => crate::handlers::arity(h),
                    Value::Builtin(b) => Some(b.arity()),
                    _ => None,
                };
                if arity != Some(args.len()) {
                    return Err(defect(
                        codes::ARITY_MISMATCH,
                        "Invalid partial application: account for every parameter",
                        Some(code.span(node)),
                    ));
                }
                regs[dst as usize] = Value::Partial(Rc::new(Partial::new(callee, args)));
            }
            Op::Ret { src } => {
                let v = take(&mut regs[src as usize]);
                complete_with!(returned(&f.mode, v));
            }
            Op::Eval { dst, node, cap, aux, tail } => {
                let Aux::Snapshot(names) = &fun.aux[aux as usize] else {
                    return Err(internal("bad snapshot"));
                };
                stats::count(|| format!("delegated {}", kind(&code, node)));
                let capture = capturing(regs, cap);
                let env = if names.is_empty() {
                    f.env
                } else {
                    let bindings = names
                        .iter()
                        .map(|(name, r)| Binding {
                            name: Rc::clone(name),
                            value: regs[*r as usize].clone(),
                            mutable: false,
                        })
                        .collect();
                    Some(m.heap.alloc(f.env, bindings))
                };
                m.fuel = *fuel;
                if tail && !f.boundary {
                    // A clause body's tail: its value goes to the clause directly.
                    recycle(m, std::mem::take(&mut f.regs));
                } else {
                    f.then = if tail { Then::Return } else { Then::Store(dst) };
                    f.pc = pc;
                    m.push(Frame::Fast(f));
                }
                m.eval_next(node, env, capture);
                return Ok(());
            }
            Op::Propagate { dst, src, node } => match &regs[src as usize] {
                Value::Variant(v) if v.family() == &Family::Result => {
                    let inner = v.fields().first().cloned().unwrap_or(Value::Unit);
                    if v.tag() == "Err" {
                        fail!(inner);
                    }
                    regs[dst as usize] = inner;
                }
                other => {
                    return Err(defect(
                        codes::PROPAGATE_NON_RESULT,
                        format!("! expects a Result, got {}", format_value(other)),
                        Some(code.span(node)),
                    ));
                }
            },
            Op::Forward { dst, src, row, node } => {
                let wrap = evidence(regs, row, node)?;
                match machine::forward(wrap, take(&mut regs[src as usize])) {
                    Ok(Ok(payload)) => regs[dst as usize] = payload,
                    Ok(Err(early)) => complete_with!(returned(&f.mode, early)),
                    Err(other) => {
                        return Err(defect(
                            codes::PROPAGATE_NON_RESULT,
                            format!("* expects the shape of its row, got {}", format_value(&other)),
                            Some(code.span(node)),
                        ));
                    }
                }
            }
            Op::RowComplete { dst, src, row, node } => {
                let wrap = evidence(regs, row, node)?;
                let v = take(&mut regs[src as usize]);
                regs[dst as usize] = match wrap {
                    Some(wrap) => wrap.apply(v),
                    None => v,
                };
            }
            Op::Complete { dst, src, node } => {
                let Node::Complete { wrap, target, .. } = code.node(node) else {
                    return Err(internal("not a completion"));
                };
                let v = take(&mut regs[src as usize]);
                let v = crate::completion::complete(*wrap, *target, v).map_err(|other| {
                    defect(
                        codes::TYPE_MISMATCH,
                        format!(
                            "A transition must return (next state, reply), got {}",
                            format_value(&other)
                        ),
                        Some(code.span(node)),
                    )
                })?;
                set(&mut regs[dst as usize], v);
            }
            Op::Interp { dst, start, node } => {
                let Node::Interp(parts) = code.node(node) else {
                    return Err(internal("not a string"));
                };
                let mut text = String::new();
                let mut next = start as usize;
                for part in parts.iter() {
                    match part {
                        InterpNode::Text(t) => text.push_str(t),
                        InterpNode::Expr(_) => {
                            machine::display(&mut text, &regs[next]);
                            regs[next] = Value::Unit;
                            next += 1;
                        }
                    }
                }
                regs[dst as usize] = Value::str(&text);
            }
            Op::ForStart { slot, src, node } => {
                let s = slot as usize;
                let value = take(&mut regs[src as usize]);
                let (a, b, c) = match value {
                    Value::List(list) => (Value::List(list), Value::Int(Int::ZERO), Value::Unit),
                    Value::Range(r) => (
                        Value::Int(r.first.clone()),
                        Value::Int(r.last.clone()),
                        Value::Int(Int::from(1)),
                    ),
                    Value::Variant(v) if v.tag() == telos_ir::library::REVERSED_VIEW => {
                        let Some((start, bound, step)) =
                            v.fields().first().and_then(crate::views::descending)
                        else {
                            return Err(internal("a reversed view of an unknown source"));
                        };
                        (Value::Int(start), Value::Int(bound), Value::Int(step))
                    }
                    Value::View(view) => match view.progression() {
                        Some((start, bound, step)) => {
                            (Value::Int(start), Value::Int(bound), Value::Int(step))
                        }
                        None => {
                            let crate::value::View::Scalars(text) = &*view else {
                                return Err(internal("a view without a progression"));
                            };
                            (Value::Str(Rc::clone(text)), Value::Int(Int::ZERO), Value::Bool(true))
                        }
                    },
                    other => {
                        return Err(defect(
                            codes::TYPE_MISMATCH,
                            machine::for_operand_message(&other),
                            Some(code.span(node)),
                        ));
                    }
                };
                regs[s] = a;
                regs[s + 1] = b;
                regs[s + 2] = c;
            }
            Op::ForNext { slot, dst, to } => {
                let s = slot as usize;
                let item = match (&regs[s], &regs[s + 1], &regs[s + 2]) {
                    (Value::List(list), Value::Int(i), Value::Unit) => {
                        let i = i.to_i64().unwrap_or(i64::MAX);
                        match usize::try_from(i).ok().and_then(|i| list.items().get(i)) {
                            Some(item) => {
                                let item = item.clone();
                                regs[s + 1] = Value::Int(Int::from(i + 1));
                                Some(item)
                            }
                            None => None,
                        }
                    }
                    (Value::Int(next), Value::Int(bound), Value::Int(step)) => {
                        let past = if step.is_negative() { next < bound } else { next > bound };
                        if past {
                            None
                        } else {
                            let after = next.add(step);
                            Some(std::mem::replace(&mut regs[s], Value::Int(after)))
                        }
                    }
                    (Value::Str(text), Value::Int(at), Value::Bool(_)) => {
                        let at = usize::try_from(at.to_i64().unwrap_or(-1)).unwrap_or(usize::MAX);
                        match text.get(at..).and_then(|rest| rest.chars().next()) {
                            Some(ch) => {
                                let end = at + ch.len_utf8();
                                let item = Value::str(&text[at..end]);
                                let end = i64::try_from(end).unwrap_or(i64::MAX);
                                regs[s + 1] = Value::Int(Int::from(end));
                                Some(item)
                            }
                            None => None,
                        }
                    }
                    _ => return Err(internal("a for loop without its state")),
                };
                match item {
                    Some(item) => regs[dst as usize] = item,
                    None => {
                        regs[s] = Value::Unit;
                        pc = to;
                    }
                }
            }
            Op::Stepped { src, item, state, to, node } => {
                let answer = take(&mut regs[src as usize]);
                let step = match &answer {
                    Value::Variant(v) if v.tag() == "None" => None,
                    Value::Variant(v) if v.tag() == "Some" => match v.fields().first() {
                        Some(Value::Tuple(pair)) if pair.items().len() == 2 => {
                            Some((pair.items()[0].clone(), pair.items()[1].clone()))
                        }
                        _ => return Err(bad_step(&code, node, &answer)),
                    },
                    _ => return Err(bad_step(&code, node, &answer)),
                };
                match step {
                    None => pc = to,
                    Some((i, s)) => {
                        regs[item as usize] = i;
                        regs[state as usize] = s;
                    }
                }
            }
            Op::Bind { src, aux } => {
                let Aux::Bind { names, at } = &fun.aux[aux as usize] else {
                    return Err(internal("bad binder"));
                };
                let (pattern, what, span) = match *at {
                    PatAt::Let { node, index } => {
                        let Node::Block(b) = code.node(node) else {
                            return Err(internal("not a block"));
                        };
                        let stmt = &b.stmts[index as usize];
                        let StmtKind::LetPattern { pattern, .. } = &stmt.kind else {
                            return Err(internal("not a let pattern"));
                        };
                        (pattern, "let", stmt.span)
                    }
                    PatAt::For { node } => {
                        let Node::Loop { kind: LoopNode::For { binder, .. }, .. } = code.node(node)
                        else {
                            return Err(internal("not a for loop"));
                        };
                        (binder, "for", code.span(node))
                    }
                };
                let mut out = std::mem::take(&mut m.fast_bindings);
                if !crate::patterns::match_pattern(pattern, &regs[src as usize], &mut out) {
                    m.fast_bindings = out;
                    return Err(defect(
                        codes::NON_EXHAUSTIVE,
                        format!(
                            "Defect: the {what} pattern does not match {}",
                            format_value(&regs[src as usize])
                        ),
                        Some(span),
                    ));
                }
                for b in out.drain(..) {
                    if let Some((_, r)) = names.iter().find(|(n, _)| *n == b.name) {
                        regs[*r as usize] = b.value;
                    }
                }
                m.fast_bindings = out;
            }
            Op::Place { root, start, aux } => {
                let Aux::Place { node, index } = &fun.aux[aux as usize] else {
                    return Err(internal("bad place"));
                };
                let Node::Block(b) = code.node(*node) else { return Err(internal("not a block")) };
                let stmt = &b.stmts[*index as usize];
                let StmtKind::SetField { path, .. } = &stmt.kind else {
                    return Err(internal("not a place"));
                };
                let n = path.iter().filter_map(PlaceStep::index).count();
                let s = start as usize;
                let mut values: Vec<Value> = regs[s..=s + n].iter_mut().map(take).collect();
                let value = values.pop().unwrap_or(Value::Unit);
                let root_value = take(&mut regs[root as usize]);
                let positions =
                    match crate::data::check_place(&root_value, path, &values, Some(stmt.span)) {
                        Ok(p) => p,
                        Err(d) => {
                            regs[root as usize] = root_value;
                            return Err(d);
                        }
                    };
                drop(values);
                regs[root as usize] = crate::data::build_place(root_value, path, &positions, value);
            }
            Op::CheckAssign { aux } => {
                let Aux::Assign { name, span, hint } = &fun.aux[aux as usize] else {
                    return Err(internal("bad assignment"));
                };
                outer_binding(m, f.env, name, *span, hint)?;
            }
            Op::Assign { src, aux } => {
                let Aux::Assign { name, span, hint } = &fun.aux[aux as usize] else {
                    return Err(internal("bad assignment"));
                };
                let at = outer_binding(m, f.env, name, *span, hint)?;
                let v = take(&mut f.regs[src as usize]);
                if !m.heap.set(at, v) {
                    return Err(internal("stale environment"));
                }
            }
            Op::Defect { aux } => {
                let Aux::Defect(d) = &fun.aux[aux as usize] else {
                    return Err(internal("bad defect"));
                };
                return Err(d.clone());
            }
            Op::Lambda { dst, aux } => {
                let Aux::Lambda { fun: id, names } = &fun.aux[aux as usize] else {
                    return Err(internal("bad lambda"));
                };
                // The scope the tree walker's lambda would close over, as `Op::Eval`
                // builds it.
                let env = if names.is_empty() {
                    f.env
                } else {
                    let bindings = names
                        .iter()
                        .map(|(name, r)| Binding {
                            name: Rc::clone(name),
                            value: regs[*r as usize].clone(),
                            mutable: false,
                        })
                        .collect();
                    Some(m.heap.alloc(f.env, bindings))
                };
                regs[dst as usize] = Value::Closure(Rc::new(Closure {
                    fun: *id,
                    name: None,
                    arity: code.fun(*id).params.len(),
                    env,
                    fallible: std::cell::Cell::new(None),
                }));
                if !names.is_empty() && collection_due(m) {
                    // A safe point: the machine collects (or enforces the scope
                    // limit) before the frame continues, as after a delegation.
                    f.then = Then::Ignore;
                    m.fuel = *fuel;
                    f.pc = pc;
                    m.push(Frame::Fast(f));
                    m.give(Value::Unit);
                    return Ok(());
                }
            }
            Op::Record { dst, start, node } => {
                let Node::Data(DataNode::Record(entries)) = code.node(node) else {
                    return Err(internal("not a record"));
                };
                let s = start as usize;
                let mut fields = Vec::with_capacity(entries.len());
                for (entry, slot) in entries.iter().zip(&mut regs[s..s + entries.len()]) {
                    match (entry, take(slot)) {
                        (Entry::Field(name, _), v) => fields.push((Rc::clone(name), v)),
                        (Entry::Spread(_), Value::Record(r)) => {
                            fields.extend(r.fields().iter().cloned());
                        }
                        _ => return Err(internal("spread of no record")),
                    }
                }
                regs[dst as usize] = Value::Record(Rc::new(Record::new(fields)));
            }
            Op::Spread { reg, node } => {
                if !matches!(regs[reg as usize], Value::Record(_)) {
                    let message = format!(
                        "Only a record can be spread, got {}",
                        format_value(&regs[reg as usize])
                    );
                    return Err(defect(codes::TYPE_MISMATCH, message, Some(code.span(node))));
                }
            }
            Op::GetField { dst, obj, aux } => {
                let Aux::Field { name, node, hint } = &fun.aux[aux as usize] else {
                    return Err(internal("bad field read"));
                };
                if let Value::Record(r) = &regs[obj as usize]
                    && let Some((i, v)) = r.find(name, hint.get() as usize)
                {
                    let v = dup(v);
                    hint.set(u32::try_from(i).unwrap_or(0));
                    set(&mut regs[dst as usize], v);
                    continue;
                }
                let span = Some(code.span(*node));
                if matches!(regs[obj as usize], Value::Handler(_)) {
                    // As the tree walker's field frame: select the member.
                    let object = regs[obj as usize].clone();
                    f.then = Then::Store(dst);
                    m.fuel = *fuel;
                    f.pc = pc;
                    m.push(Frame::Fast(f));
                    return crate::handlers::select_member(m, object, name, false, span);
                }
                // A defect, as the tree walker reports it.
                let v = crate::data::field(&regs[obj as usize], name, span)?;
                set(&mut regs[dst as usize], v);
            }
            Op::Field { dst, obj, node } => {
                let span = Some(code.span(node));
                let v = match code.node(node) {
                    Node::Data(DataNode::Field { name, .. }) => {
                        if matches!(regs[obj as usize], Value::Handler(_)) {
                            // As the tree walker's field frame: select the member.
                            let object = regs[obj as usize].clone();
                            f.then = Then::Store(dst);
                            m.fuel = *fuel;
                            f.pc = pc;
                            m.push(Frame::Fast(f));
                            return crate::handlers::select_member(m, object, name, false, span);
                        }
                        crate::data::field(&regs[obj as usize], name, span)?
                    }
                    Node::Data(DataNode::OptionalField { name, .. }) => {
                        match crate::data::option(&regs[obj as usize], "?.", span)? {
                            None => Value::none(),
                            Some(object) => {
                                let v = crate::data::field(&object, name, span)?;
                                if crate::data::is_option(&v) { v } else { Value::some(v) }
                            }
                        }
                    }
                    _ => return Err(internal("not a field read")),
                };
                set(&mut regs[dst as usize], v);
            }
            Op::Coalesce { dst, src, to, node } => {
                if let Some(v) =
                    crate::data::option(&regs[src as usize], "??", Some(code.span(node)))?
                {
                    set(&mut regs[dst as usize], v);
                    pc = to;
                }
            }
            Op::Match { src, aux, to } => {
                let Aux::Arm { node, arm, names } = &fun.aux[aux as usize] else {
                    return Err(internal("bad arm"));
                };
                let Node::Pattern(p) = code.node(*node) else {
                    return Err(internal("not a match"));
                };
                let mut out = std::mem::take(&mut m.fast_bindings);
                let pattern = p.arms()[*arm as usize].pattern();
                if crate::patterns::match_pattern(pattern, &regs[src as usize], &mut out) {
                    for b in out.drain(..) {
                        if let Some((_, r)) = names.iter().find(|(n, _)| *n == b.name) {
                            regs[*r as usize] = b.value;
                        }
                    }
                } else {
                    pc = to;
                }
                m.fast_bindings = out;
            }
            Op::Restart { start, n } => {
                // As `enter!` for a tail call of this function.
                let (s, n) = (start as usize, n as usize);
                for i in 0..n {
                    regs.swap(i, s + i);
                }
                for r in &mut regs[n..] {
                    set(r, Value::Unit);
                }
                f.env = None;
                f.mode = ReturnMode::Forward;
                pc = 0;
            }
            Op::FrameCheck => {
                // As `enter!` before a non-tail call.
                if m.frames.len() + 2 > m.limits.max_frames {
                    return Err(frame_limit(m));
                }
            }
            Op::NoMatch { src, node } => {
                return Err(defect(
                    codes::NON_EXHAUSTIVE,
                    format!("Defect: no match arm covers {}", format_value(&regs[src as usize])),
                    Some(code.span(node)),
                ));
            }
        }
    }
}

/// Whether a callee value itself makes its arguments a capture position; only for
/// the dynamic case, where `cap` named the callee's register (taken by now).
fn cap_of(callee: &Value, cap: Cap) -> bool {
    cap != CAP_NO
        && cap != CAP_YES
        && (callee.is_err_constructor() || matches!(callee, Value::Builtin(Builtin::CausedBy)))
}

fn frame_limit(m: &Machine) -> Diagnostic {
    defect(
        codes::FRAME_LIMIT,
        format!("Recursion too deep: the run exceeded its limit of {} frames", m.limits.max_frames),
        None,
    )
}

fn evidence(
    regs: &[Value],
    row: Reg,
    node: NodeId,
) -> Result<Option<crate::completion::Wrap>, Diagnostic> {
    crate::completion::decode(&regs[row as usize])
        .ok_or_else(|| internal(&format!("no row evidence at node {node}")))
}

fn bad_step(code: &Code, node: NodeId, answer: &Value) -> Diagnostic {
    defect(
        codes::TYPE_MISMATCH,
        format!("Iterate.Next must answer (item, state)? but answered {}", format_value(answer)),
        Some(code.span(node)),
    )
}

/// The `mut` binding outside the function that an assignment targets, checked as
/// the tree walker's `assign_target` checks it.
fn outer_binding(
    m: &Machine,
    env: machine::Env,
    name: &str,
    span: Span,
    hint: &Hint,
) -> Result<crate::heap::Location, Diagnostic> {
    let found = match env {
        Some(env) => resolve(&m.heap, hint, env, name),
        None => Ok(None),
    };
    let at = match found.map_err(|()| internal("stale environment"))? {
        Some(at) => at,
        None if m.globals.contains_key(name) => {
            return Err(defect(
                codes::IMMUTABLE_ASSIGN,
                format!("Cannot assign to immutable binding {name}"),
                Some(span),
            ));
        }
        None => return Err(m.unknown(name, "variable", Some(span))),
    };
    if !m.heap.binding(at).is_some_and(|b| b.mutable) {
        return Err(defect(
            codes::IMMUTABLE_ASSIGN,
            format!("Cannot assign to immutable binding {name}"),
            Some(span),
        ));
    }
    Ok(at)
}

// --- compiling -----------------------------------------------------------------------

/// Compile every function of `code` the fast path can run.
pub(crate) fn compile(code: &Code, globals: &Globals) -> Table {
    // `TELOS_FAST_NO_OPT` skips the optimizer, to compare (as `TELOS_FAST_DUMP`, a
    // diagnostic).
    compile_with(code, globals, std::env::var_os("TELOS_FAST_NO_OPT").is_none())
}

/// [`compile`], with or without the bytecode optimizer ([`opt`]).
pub(crate) fn compile_with(code: &Code, globals: &Globals, optimize: bool) -> Table {
    let mut table = Table { shortcuts: true, ..Table::default() };
    let mut global_ids: HashMap<&str, ()> = HashMap::new();
    for name in globals.keys() {
        global_ids.insert(name, ());
    }
    // Functions without environment: their free names are the globals.
    let top: std::collections::HashSet<FnId> = globals
        .values()
        .filter_map(|g| match g {
            Global::Value(Value::Closure(c)) if c.env.is_none() => Some(c.fun),
            _ => None,
        })
        .collect();
    for (id, fun) in code.fns.iter().enumerate() {
        let id = FnId::try_from(id).unwrap_or(FnId::MAX);
        let mut compiler = Compiler::new(code, globals);
        compiler.top_level = top.contains(&id);
        match compiler.function(fun) {
            Ok(f) => table.fns.push(Some(f)),
            Err(why) => {
                table.fns.push(None);
                table.rejected.push((id, why));
            }
        }
    }
    table.functions = table.fns.len();
    link(code, &mut table);
    let dump = std::env::var_os("TELOS_FAST_DUMP").is_some();
    for body in crate::handlers::clause_bodies(globals) {
        if table.bodies.contains_key(&body) {
            continue;
        }
        match Compiler::new(code, globals).clause_body(body) {
            Ok(f) => {
                let id = FnId::try_from(table.fns.len()).unwrap_or(FnId::MAX);
                table.fns.push(Some(f));
                table.bodies.insert(body, id);
            }
            Err(why) => {
                if dump {
                    eprintln!("clause body {body:?}: rejected: {why}");
                }
            }
        }
    }
    if optimize {
        opt::optimize(code, &mut table);
    } else {
        for f in table.fns.iter_mut().flatten() {
            f.live = liveness(&Shape { code, aux: &f.aux, max: f.regs }, &f.ops);
        }
    }
    if dump {
        for (id, f) in table.fns.iter().enumerate() {
            match f {
                Some(f) => {
                    eprintln!("fn {id} ({} regs):", f.regs);
                    for (i, op) in f.ops.iter().enumerate() {
                        eprintln!("  {i:3} {op:?}");
                    }
                }
                None => eprintln!("fn {id}: rejected: {}", table.why(id as FnId).unwrap_or("?")),
            }
        }
    }
    table
}

/// Turn each [`Op::CallGlobal`] whose callee [`direct`] would always accept into
/// an [`Op::CallDirect`]: a compiled function with no environment, taking that
/// many arguments, that is statically
/// [`Fallible::No`](crate::fallible::Fallible::No), so [`eligible`] holds whatever
/// the machine's state. Clause bodies are compiled later and call nothing directly.
fn link(code: &Code, table: &mut Table) {
    let params: Vec<Option<usize>> =
        table.fns.iter().map(|f| f.as_ref().map(|f| f.params)).collect();
    for f in table.fns.iter_mut().flatten() {
        for i in 0..f.ops.len() {
            if let Op::CallGlobal { dst, aux, start, n, cap, tail } = f.ops[i]
                && let Aux::Global { k, .. } = &f.aux[aux as usize]
                && let Value::Closure(c) = &f.consts[*k as usize]
                && c.env.is_none()
                && c.arity == usize::from(n)
                && params.get(c.fun as usize).copied().flatten() == Some(usize::from(n))
                && matches!(code.fun(c.fun).fallible, crate::fallible::Fallible::No)
            {
                f.ops[i] = Op::CallDirect { dst, fun: c.fun, start, n, cap, tail };
            }
        }
    }
}

/// Run clause body `node` in `env` on the fast path, if it is compiled: the frame
/// starts once the machine delivers the `()` given here.
pub(crate) fn enter_clause(m: &mut Machine, node: NodeId, env: machine::Env) -> bool {
    let Some(&fun) = m.fast.bodies.get(&node) else {
        stats::count(|| "tree-walker clause body".into());
        return false;
    };
    let Some(code) = m.fast.get(fun) else { return false };
    let regs = take_regs(m, code.regs);
    m.push(Frame::Fast(FastFrame {
        fun,
        env,
        boundary: false,
        regs,
        pc: 0,
        then: Then::Ignore,
        // Its value goes to the clause as an evaluation's would, without capture.
        mode: ReturnMode::Propagate,
    }));
    m.give(Value::Unit);
    true
}

type Reject = &'static str;

#[derive(Debug, Clone)]
struct Local {
    name: Name,
    reg: Reg,
    mutable: bool,
    /// May hold an `error` value (bound by a pattern), so reads check.
    may_err: bool,
}

struct LoopCtx {
    /// Where the loop's value goes.
    res: Reg,
    /// Jumps to patch to the loop's end (`break`).
    breaks: Vec<usize>,
    /// Where `continue` goes; `None` while unknown, with jumps to patch.
    cont: Option<u32>,
    conts: Vec<usize>,
}

struct Compiler<'a> {
    code: &'a Code,
    globals: &'a Globals,
    ops: Vec<Op>,
    consts: Vec<Value>,
    global_consts: HashMap<Name, u32>,
    aux: Vec<Aux>,
    locals: Vec<Local>,
    next: usize,
    max: usize,
    loops: Vec<LoopCtx>,
    /// How many times each name is bound in this function (outside lambdas).
    bound: HashMap<Name, usize>,
    /// The function has no environment: a free name is the global.
    top_level: bool,
    /// Compiling a clause body, not a function.
    clause: bool,
}

impl<'a> Compiler<'a> {
    fn new(code: &'a Code, globals: &'a Globals) -> Self {
        Self {
            code,
            globals,
            ops: Vec::new(),
            consts: Vec::new(),
            global_consts: HashMap::new(),
            aux: Vec::new(),
            locals: Vec::new(),
            next: 0,
            max: 0,
            loops: Vec::new(),
            bound: HashMap::new(),
            top_level: false,
            clause: false,
        }
    }

    /// Compile clause body `node`: no parameters, no completion boundary.
    fn clause_body(mut self, node: NodeId) -> Result<FastFn, Reject> {
        self.clause = true;
        self.count_bindings(node);
        self.tail(node)?;
        Ok(FastFrame::code(self, 0))
    }

    fn function(mut self, fun: &crate::ir::FnCode) -> Result<FastFn, Reject> {
        for p in fun.params.iter() {
            *self.bound.entry(Rc::clone(p)).or_default() += 1;
        }
        self.count_bindings(fun.body);
        for p in fun.params.iter() {
            let reg = self.alloc()?;
            self.locals.push(Local { name: Rc::clone(p), reg, mutable: false, may_err: false });
        }
        self.tail(fun.body)?;
        Ok(FastFrame::code(self, fun.params.len()))
    }

    /// Count the names bound by statements and loops of the function (not lambdas).
    fn count_bindings(&mut self, root: NodeId) {
        let mut stack = vec![root];
        let mut kids = Vec::new();
        while let Some(id) = stack.pop() {
            match self.code.node(id) {
                Node::Block(b) => {
                    for s in b.stmts.iter() {
                        match &s.kind {
                            StmtKind::Let { name: Some(name), .. } => {
                                *self.bound.entry(Rc::clone(name)).or_default() += 1;
                            }
                            StmtKind::LetPattern { pattern, .. } => {
                                let mut names = Vec::new();
                                pattern.names(&mut names);
                                for n in names {
                                    *self.bound.entry(n).or_default() += 1;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Node::Loop { kind: LoopNode::For { binder, .. }, .. } => {
                    let mut names = Vec::new();
                    binder.names(&mut names);
                    names.push(TRAVERSAL_SOURCE.into());
                    names.push(TRAVERSAL_STATE.into());
                    for n in names {
                        *self.bound.entry(n).or_default() += 1;
                    }
                }
                _ => {}
            }
            kids.clear();
            children(self.code, id, &mut kids, false);
            stack.extend(kids.iter().copied());
        }
    }

    fn here(&self) -> u32 {
        u32::try_from(self.ops.len()).unwrap_or(u32::MAX)
    }

    fn emit(&mut self, op: Op) -> usize {
        self.ops.push(op);
        self.ops.len() - 1
    }

    fn patch(&mut self, at: usize, target: u32) {
        match &mut self.ops[at] {
            Op::Jump { to }
            | Op::JumpIfNot { to, .. }
            | Op::Short { to, .. }
            | Op::BrCmp { to, .. }
            | Op::BrCmpI { to, .. }
            | Op::LoopCmp { to, .. }
            | Op::LoopCmpI { to, .. }
            | Op::ForNext { to, .. }
            | Op::Stepped { to, .. }
            | Op::Coalesce { to, .. }
            | Op::Match { to, .. } => *to = target,
            _ => {}
        }
    }

    fn alloc(&mut self) -> Result<Reg, Reject> {
        if self.next >= MAX_REGS {
            return Err("too many registers");
        }
        let r = self.next;
        self.next += 1;
        self.max = self.max.max(self.next);
        Ok(Reg::try_from(r).unwrap_or(0))
    }

    fn alloc_n(&mut self, n: usize) -> Result<Reg, Reject> {
        let start = self.alloc()?;
        for _ in 1..n {
            self.alloc()?;
        }
        Ok(start)
    }

    fn konst(&mut self, v: Value) -> u32 {
        self.consts.push(v);
        u32::try_from(self.consts.len() - 1).unwrap_or(u32::MAX)
    }

    fn aux(&mut self, a: Aux) -> u32 {
        self.aux.push(a);
        u32::try_from(self.aux.len() - 1).unwrap_or(u32::MAX)
    }

    fn local(&self, name: &str) -> Option<&Local> {
        self.locals.iter().rev().find(|l| &*l.name == name)
    }

    fn load_const(&mut self, dst: Reg, v: &Value) {
        if let Value::Int(n) = v
            && let Some(n) = n.to_i64().and_then(|n| i32::try_from(n).ok())
        {
            self.emit(Op::Int { dst, n });
            return;
        }
        let k = self.konst(v.clone());
        self.emit(Op::Const { dst, k });
    }

    /// The global `name` as a constant, if it is a value.
    fn global(&mut self, name: &Name) -> Option<u32> {
        if let Some(k) = self.global_consts.get(name) {
            return Some(*k);
        }
        let Some(Global::Value(v)) = self.globals.get(name) else { return None };
        let k = self.konst(v.clone());
        self.global_consts.insert(Rc::clone(name), k);
        Some(k)
    }

    /// A register holding the value of `node`: a local's own register when reading
    /// it needs no check and nothing in `later` can assign it; otherwise a temporary.
    fn operand(&mut self, node: NodeId, later: &[NodeId]) -> Result<Reg, Reject> {
        if let Node::Var(name) = self.code.node(node)
            && let Some(l) = self.local(name)
            && !l.may_err
            && (!l.mutable || later.iter().all(|n| !assigns(self.code, *n)))
        {
            return Ok(l.reg);
        }
        let r = self.alloc()?;
        self.expr(node, r, CAP_NO)?;
        Ok(r)
    }

    /// A small Int constant operand.
    fn small(&self, node: NodeId) -> Option<i32> {
        match self.code.node(node) {
            Node::Const(Value::Int(n)) => n.to_i64().and_then(|n| i32::try_from(n).ok()),
            _ => None,
        }
    }

    /// Compile `node` in tail position: its value completes the function.
    fn tail(&mut self, node: NodeId) -> Result<(), Reject> {
        let code = self.code;
        match code.node(node) {
            Node::Block(b) => {
                let mark = (self.locals.len(), self.next);
                let n = b.stmts.len();
                for i in 0..n {
                    let last = i + 1 == n;
                    match &b.stmts[i].kind {
                        StmtKind::Expr(e) if last => {
                            self.tail(*e)?;
                            self.restore(mark);
                            return Ok(());
                        }
                        _ => self.stmt(node, i)?,
                    }
                }
                self.restore(mark);
                let r = self.alloc()?;
                let k = self.konst_unit();
                self.emit(Op::Const { dst: r, k });
                self.emit(Op::Ret { src: r });
                Ok(())
            }
            Node::If { cond, then, otherwise } => {
                let jump = self.cond(*cond, node)?;
                self.tail(*then)?;
                let here = self.here();
                self.patch(jump, here);
                match otherwise {
                    Some(e) => self.tail(*e),
                    None => {
                        let r = self.alloc()?;
                        let k = self.konst_unit();
                        self.emit(Op::Const { dst: r, k });
                        self.emit(Op::Ret { src: r });
                        Ok(())
                    }
                }
            }
            // In a clause body a tail call hands over to the machine (see `exec`).
            Node::Call { .. } => {
                let mark = self.next;
                let r = self.alloc()?;
                self.call(node, r, CAP_NO, true)?;
                self.next = mark;
                Ok(())
            }
            Node::Pattern(p) if !(p.is_catch() || self.clause && leaves(code, node)) => {
                let mark = self.next;
                let r = self.alloc()?;
                self.match_(node, r, true)?;
                self.next = mark;
                Ok(())
            }
            // The fallback is in tail position, as in the tree walker.
            Node::Data(DataNode::Coalesce { value, fallback })
                if !(self.clause && leaves(code, node)) =>
            {
                let mark = self.next;
                let r = self.alloc()?;
                self.expr(*value, r, CAP_NO)?;
                let j = self.emit(Op::Coalesce { dst: r, src: r, to: 0, node });
                self.tail(*fallback)?;
                let here = self.here();
                self.patch(j, here);
                self.emit(Op::Ret { src: r });
                self.next = mark;
                Ok(())
            }
            n if !natively(n) || (self.clause && leaves(code, node)) => {
                let mark = self.next;
                let r = self.alloc()?;
                self.delegate(node, r, CAP_NO, true)?;
                self.next = mark;
                Ok(())
            }
            _ => {
                let mark = self.next;
                let r = self.alloc()?;
                self.expr(node, r, CAP_NO)?;
                self.emit(Op::Ret { src: r });
                self.next = mark;
                Ok(())
            }
        }
    }

    fn konst_unit(&mut self) -> u32 {
        self.konst(Value::Unit)
    }

    fn restore(&mut self, (locals, next): (usize, usize)) {
        self.locals.truncate(locals);
        self.next = next;
    }

    /// Compile a condition; returns the jump to patch to the false branch.
    fn cond(&mut self, cond: NodeId, at: NodeId) -> Result<usize, Reject> {
        let mark = self.next;
        if let Node::Binary { op, left, right } = self.code.node(cond)
            && let Some(c) = cmp_of(*op)
        {
            let a = self.operand(*left, &[*right])?;
            let j = match self.small(*right) {
                Some(n) => self.emit(Op::BrCmpI { op: c, a, n, to: 0, node: cond }),
                None => {
                    let b = self.operand(*right, &[])?;
                    self.emit(Op::BrCmp { op: c, a, b, to: 0, node: cond })
                }
            };
            self.next = mark;
            return Ok(j);
        }
        let r = self.operand(cond, &[])?;
        let kind = match self.code.node(at) {
            Node::Loop { .. } => CondKind::While,
            Node::Pattern(_) => CondKind::Guard,
            _ => CondKind::If,
        };
        let j = self.emit(Op::JumpIfNot { cond: r, to: 0, node: at, kind });
        self.next = mark;
        Ok(j)
    }

    /// Whether `cond` compiles to a compare-and-branch, so a `while` loop testing it
    /// can be rotated (see [`Op::LoopCmp`]).
    fn compares(&self, cond: NodeId) -> bool {
        matches!(self.code.node(cond), Node::Binary { op, .. } if cmp_of(*op).is_some())
    }

    /// The bottom test of a rotated `while` loop: compare as [`Compiler::cond`]
    /// does, jumping back to `body` while the comparison holds.
    fn loop_test(&mut self, cond: NodeId, body: u32) -> Result<(), Reject> {
        let Node::Binary { op, left, right } = self.code.node(cond) else {
            return Err("not a comparison");
        };
        let c = cmp_of(*op).ok_or("not a comparison")?;
        let mark = self.next;
        let a = self.operand(*left, &[*right])?;
        match self.small(*right) {
            Some(n) => self.emit(Op::LoopCmpI { op: c, a, n, to: body, node: cond }),
            None => {
                let b = self.operand(*right, &[])?;
                self.emit(Op::LoopCmp { op: c, a, b, to: body, node: cond })
            }
        };
        self.next = mark;
        Ok(())
    }

    /// Compile `node` for its effects only: a block's statements without the `()`
    /// it would yield, anything else into a temporary.
    fn discard(&mut self, node: NodeId) -> Result<(), Reject> {
        if let Node::Block(b) = self.code.node(node) {
            let saved = (self.locals.len(), self.next);
            for i in 0..b.stmts.len() {
                self.stmt(node, i)?;
            }
            self.restore(saved);
            return Ok(());
        }
        let mark = self.next;
        let t = self.alloc()?;
        self.expr(node, t, CAP_NO)?;
        self.next = mark;
        Ok(())
    }

    /// Statement `index` of block `node`, not in tail position.
    fn stmt(&mut self, node: NodeId, index: usize) -> Result<(), Reject> {
        let Node::Block(b) = self.code.node(node) else { return Err("not a block") };
        let stmt = &b.stmts[index];
        let mark = self.next;
        match &stmt.kind {
            StmtKind::Let { name: Some(name), mutable, init } => {
                let r = self.alloc()?;
                self.expr(*init, r, CAP_NO)?;
                self.locals.push(Local {
                    name: Rc::clone(name),
                    reg: r,
                    mutable: *mutable,
                    may_err: false,
                });
                // The local keeps its register; temporaries above it are free.
                return Ok(());
            }
            StmtKind::Let { name: None, init, .. } | StmtKind::Expr(init) => {
                let r = self.alloc()?;
                self.expr(*init, r, CAP_NO)?;
            }
            StmtKind::LetPattern { pattern, init } => {
                let src = self.alloc()?;
                self.expr(*init, src, CAP_NO)?;
                let mut names = Vec::new();
                pattern.names(&mut names);
                let mut binds = Vec::new();
                let mut fresh = Vec::new();
                for n in names {
                    let r = self.alloc()?;
                    binds.push((Rc::clone(&n), r));
                    fresh.push(Local { name: n, reg: r, mutable: false, may_err: true });
                }
                let at = PatAt::Let { node, index: u32::try_from(index).unwrap_or(0) };
                let aux = self.aux(Aux::Bind { names: binds.into_boxed_slice(), at });
                self.emit(Op::Bind { src, aux });
                self.locals.extend(fresh);
                return Ok(());
            }
            StmtKind::Assign { name, value } => match self.local(name).cloned() {
                Some(l) if l.mutable => {
                    let direct =
                        matches!(
                            self.code.node(*value),
                            Node::Binary { op, .. } if !matches!(op, BinaryOp::And | BinaryOp::Or)
                        ) || matches!(self.code.node(*value), Node::Const(_) | Node::Call { .. });
                    if direct {
                        self.expr(*value, l.reg, CAP_NO)?;
                    } else {
                        let r = self.alloc()?;
                        self.expr(*value, r, CAP_NO)?;
                        self.emit(Op::Move { dst: l.reg, src: r });
                    }
                    // A pattern-bound local is never `mut`; the value checked.
                }
                Some(_) => {
                    let d = defect(
                        codes::IMMUTABLE_ASSIGN,
                        format!("Cannot assign to immutable binding {name}"),
                        Some(stmt.span),
                    );
                    let aux = self.aux(Aux::Defect(d));
                    self.emit(Op::Defect { aux });
                }
                None => {
                    let aux = self.aux(Aux::Assign {
                        name: Rc::clone(name),
                        span: stmt.span,
                        hint: Hint::default(),
                    });
                    self.emit(Op::CheckAssign { aux });
                    let r = self.alloc()?;
                    self.expr(*value, r, CAP_NO)?;
                    self.emit(Op::Assign { src: r, aux });
                }
            },
            StmtKind::SetField { root, path, value } => {
                let Some(l) = self.local(root).cloned() else { return Err("place outside") };
                if !l.mutable {
                    let d = defect(
                        codes::IMMUTABLE_ASSIGN,
                        format!("Cannot assign to immutable binding {root}"),
                        Some(stmt.span),
                    );
                    let aux = self.aux(Aux::Defect(d));
                    self.emit(Op::Defect { aux });
                    self.next = mark;
                    return Ok(());
                }
                let indices: Vec<NodeId> = path.iter().filter_map(PlaceStep::index).collect();
                let start = self.alloc_n(indices.len() + 1)?;
                for (i, idx) in indices.iter().enumerate() {
                    self.expr(*idx, start + Reg::try_from(i).unwrap_or(0), CAP_NO)?;
                }
                let vr = start + Reg::try_from(indices.len()).unwrap_or(0);
                self.expr(*value, vr, CAP_NO)?;
                let aux = self.aux(Aux::Place { node, index: u32::try_from(index).unwrap_or(0) });
                self.emit(Op::Place { root: l.reg, start, aux });
            }
        }
        self.next = mark;
        Ok(())
    }

    /// Compile `node`'s value into `dst`. `cap` as `Control::Eval`'s `capture`.
    #[allow(clippy::too_many_lines, reason = "one case per node")]
    fn expr(&mut self, node: NodeId, dst: Reg, cap: Cap) -> Result<(), Reject> {
        let code = self.code;
        let mark = self.next;
        match code.node(node) {
            Node::Const(v) => self.load_const(dst, v),
            Node::Var(name) => match self.local(name).cloned() {
                Some(l) => {
                    if l.reg != dst {
                        self.emit(Op::Move { dst, src: l.reg });
                    }
                    if l.may_err && cap != CAP_YES {
                        self.emit(Op::CheckErr { reg: dst, cap });
                    }
                }
                None => {
                    let global = self.global(name);
                    let aux = self.aux(Aux::Free {
                        name: Rc::clone(name),
                        global,
                        node,
                        hint: Hint::default(),
                    });
                    self.emit(Op::Free { dst, aux, cap });
                }
            },
            Node::Tuple(items) | Node::List(items) => {
                let list = matches!(code.node(node), Node::List(_));
                if items.is_empty() {
                    let v = if list { Value::list(Vec::new()) } else { Value::Unit };
                    let k = self.konst(v);
                    self.emit(Op::Const { dst, k });
                } else {
                    let start = self.alloc_n(items.len())?;
                    for (i, item) in items.iter().enumerate() {
                        self.expr(*item, start + Reg::try_from(i).unwrap_or(0), CAP_NO)?;
                    }
                    let n = u16::try_from(items.len()).map_err(|_| "too many items")?;
                    self.emit(if list {
                        Op::List { dst, start, n }
                    } else {
                        Op::Tuple { dst, start, n }
                    });
                }
            }
            Node::Block(b) => {
                let saved = (self.locals.len(), self.next);
                let n = b.stmts.len();
                let mut valued = false;
                for i in 0..n {
                    match &b.stmts[i].kind {
                        StmtKind::Expr(e) if i + 1 == n => {
                            self.expr(*e, dst, CAP_NO)?;
                            valued = true;
                        }
                        _ => self.stmt(node, i)?,
                    }
                }
                if !valued {
                    let k = self.konst_unit();
                    self.emit(Op::Const { dst, k });
                }
                self.restore(saved);
            }
            Node::If { cond, then, otherwise } => {
                let jump = self.cond(*cond, node)?;
                self.expr(*then, dst, CAP_NO)?;
                let end = self.emit(Op::Jump { to: 0 });
                let here = self.here();
                self.patch(jump, here);
                match otherwise {
                    Some(e) => self.expr(*e, dst, CAP_NO)?,
                    None => {
                        let k = self.konst_unit();
                        self.emit(Op::Const { dst, k });
                    }
                }
                let here = self.here();
                self.patch(end, here);
            }
            Node::Negate(operand) => {
                let a = self.operand(*operand, &[])?;
                self.emit(Op::Negate { dst, a, node });
            }
            Node::Binary { op, left, right } => match op {
                BinaryOp::And | BinaryOp::Or => {
                    let or = *op == BinaryOp::Or;
                    let t = self.alloc()?;
                    self.expr(*left, t, CAP_NO)?;
                    let j = self.emit(Op::Short { reg: t, or, to: 0, node });
                    self.expr(*right, t, CAP_NO)?;
                    self.emit(Op::BoolCheck { reg: t, or, node });
                    let here = self.here();
                    self.patch(j, here);
                    self.emit(Op::Move { dst, src: t });
                }
                _ => {
                    let a = self.operand(*left, &[*right])?;
                    let imm = self.small(*right);
                    if let Some(c) = cmp_of(*op) {
                        match imm {
                            Some(n) => self.emit(Op::CmpI { op: c, dst, a, n, node }),
                            None => {
                                let b = self.operand(*right, &[])?;
                                self.emit(Op::Cmp { op: c, dst, a, b, node })
                            }
                        };
                    } else if let Some(x) = arith_of(*op) {
                        match imm {
                            Some(n) => self.emit(Op::ArithI { op: x, dst, a, n, node }),
                            None => {
                                let b = self.operand(*right, &[])?;
                                self.emit(Op::Arith { op: x, dst, a, b, node })
                            }
                        };
                    } else {
                        let b = self.operand(*right, &[])?;
                        self.emit(Op::Binary { op: *op, dst, a, b, node });
                    }
                }
            },
            Node::Index { object, index } => {
                let obj = self.operand(*object, &[*index])?;
                let idx = self.operand(*index, &[])?;
                self.emit(Op::Index { dst, obj, idx, node });
            }
            // `*` and row completion complete the enclosing function with its row
            // evidence, which a clause body does not have. (The checker rejects
            // `return` in a clause body; `!` needs no case: an `Err` unwinds the
            // machine from a clause body, see `fail!`.)
            Node::Forward(_) | Node::RowComplete(_) | Node::Return(_) if self.clause => {
                return Err("a clause body leaves through its function");
            }
            Node::Propagate(operand) => {
                let src = self.operand(*operand, &[])?;
                self.emit(Op::Propagate { dst, src, node });
            }
            Node::Forward(operand) => {
                let row = self.alloc()?;
                self.row(row, node)?;
                let src = self.alloc()?;
                self.expr(*operand, src, CAP_NO)?;
                self.emit(Op::Forward { dst, src, row, node });
            }
            Node::RowComplete(inner) => {
                let row = self.alloc()?;
                self.row(row, node)?;
                let src = self.alloc()?;
                self.expr(*inner, src, CAP_NO)?;
                self.emit(Op::RowComplete { dst, src, row, node });
            }
            Node::Complete { inner, .. } => {
                let src = self.alloc()?;
                self.expr(*inner, src, CAP_NO)?;
                self.emit(Op::Complete { dst, src, node });
            }
            Node::Call { .. } => self.call(node, dst, cap, false)?,
            Node::Interp(parts) => {
                let exprs: Vec<NodeId> = parts
                    .iter()
                    .filter_map(|p| match p {
                        InterpNode::Expr(e) => Some(*e),
                        InterpNode::Text(_) => None,
                    })
                    .collect();
                let start = self.alloc_n(exprs.len().max(1))?;
                for (i, e) in exprs.iter().enumerate() {
                    self.expr(*e, start + Reg::try_from(i).unwrap_or(0), CAP_NO)?;
                }
                self.emit(Op::Interp { dst, start, node });
            }
            Node::Loop { kind, body } => self.loop_(node, kind, *body, dst)?,
            Node::Break(value) => {
                let Some(res) = self.loops.last().map(|l| l.res) else {
                    return Err("break outside a loop");
                };
                match value {
                    Some(v) => self.expr(*v, res, CAP_NO)?,
                    None => {
                        let k = self.konst_unit();
                        self.emit(Op::Const { dst: res, k });
                    }
                }
                let j = self.emit(Op::Jump { to: 0 });
                if let Some(l) = self.loops.last_mut() {
                    l.breaks.push(j);
                }
            }
            Node::Continue => {
                let Some(l) = self.loops.last() else { return Err("continue outside a loop") };
                match l.cont {
                    Some(to) => {
                        self.emit(Op::Jump { to });
                    }
                    None => {
                        let j = self.emit(Op::Jump { to: 0 });
                        if let Some(l) = self.loops.last_mut() {
                            l.conts.push(j);
                        }
                    }
                }
            }
            Node::Return(value) => match value {
                Some(v) => {
                    if matches!(code.node(*v), Node::Call { .. }) {
                        let r = self.alloc()?;
                        self.call(*v, r, CAP_NO, true)?;
                    } else {
                        self.tail(*v)?;
                    }
                }
                None => {
                    let r = self.alloc()?;
                    let k = self.konst_unit();
                    self.emit(Op::Const { dst: r, k });
                    self.emit(Op::Ret { src: r });
                }
            },
            Node::Handler(crate::handlers::HandlerNode::Member { object, name, construct }) => {
                // `Effect.op` of a global effect in a function without environment
                // is a constant.
                if self.top_level
                    && let Node::Var(var) = code.node(*object)
                    && self.local(var).is_none()
                    && let Some(Global::Value(effect)) = self.globals.get(var)
                    && let Ok(Some(v)) =
                        crate::handlers::member_value(effect, name, *construct, None)
                {
                    let k = self.konst(v);
                    self.emit(Op::Const { dst, k });
                } else {
                    let obj = self.operand(*object, &[])?;
                    let aux = self.aux(Aux::Member {
                        name: Rc::clone(name),
                        construct: *construct,
                        node,
                    });
                    self.emit(Op::Member { dst, obj, aux });
                }
            }
            Node::Lambda(fun) => {
                let names = self.snapshot(node)?;
                let aux = self.aux(Aux::Lambda { fun: *fun, names });
                self.emit(Op::Lambda { dst, aux });
            }
            // In a clause body, one that leaves through its function stays delegated.
            Node::Pattern(_) | Node::Data(_) if self.clause && leaves(code, node) => {
                self.delegate(node, dst, cap, false)?;
            }
            Node::Pattern(p) if !p.is_catch() => self.match_(node, dst, false)?,
            Node::Data(DataNode::Record(entries)) => {
                let start = self.alloc_n(entries.len().max(1))?;
                for (i, entry) in entries.iter().enumerate() {
                    let r = start + Reg::try_from(i).unwrap_or(0);
                    match entry {
                        Entry::Field(_, value) => self.expr(*value, r, CAP_NO)?,
                        Entry::Spread(value) => {
                            self.expr(*value, r, CAP_NO)?;
                            self.emit(Op::Spread { reg: r, node: *value });
                        }
                    }
                }
                self.emit(Op::Record { dst, start, node });
            }
            Node::Data(DataNode::Field { object, name }) => {
                let obj = self.operand(*object, &[])?;
                let hint = std::cell::Cell::new(0);
                let aux = self.aux(Aux::Field { name: Rc::clone(name), node, hint });
                self.emit(Op::GetField { dst, obj, aux });
            }
            Node::Data(DataNode::OptionalField { object, .. }) => {
                let obj = self.operand(*object, &[])?;
                self.emit(Op::Field { dst, obj, node });
            }
            Node::Data(DataNode::Coalesce { value, fallback }) => {
                let src = self.alloc()?;
                self.expr(*value, src, CAP_NO)?;
                let j = self.emit(Op::Coalesce { dst, src, to: 0, node });
                self.expr(*fallback, dst, CAP_NO)?;
                let here = self.here();
                self.patch(j, here);
            }
            Node::Handler(_) | Node::Pattern(_) | Node::Data(_) => {
                self.delegate(node, dst, cap, false)?;
            }
        }
        self.next = mark.max(self.next.min(mark));
        self.next = mark;
        Ok(())
    }

    /// The row evidence of the function, into `dst`.
    fn row(&mut self, dst: Reg, node: NodeId) -> Result<(), Reject> {
        match self.local(ROW_PARAM).cloned() {
            Some(l) => {
                self.emit(Op::Move { dst, src: l.reg });
            }
            None => {
                let name: Name = ROW_PARAM.into();
                let aux = self.aux(Aux::Free { name, global: None, node, hint: Hint::default() });
                self.emit(Op::Free { dst, aux, cap: CAP_YES });
            }
        }
        Ok(())
    }

    fn call(&mut self, node: NodeId, dst: Reg, cap: Cap, tail: bool) -> Result<(), Reject> {
        let Node::Call { callee, args } = self.code.node(node) else { return Err("not a call") };
        let present: Vec<NodeId> = args.iter().flatten().copied().collect();
        if self.top_level
            && present.len() == args.len()
            && let Node::Var(name) = self.code.node(*callee)
            && self.local(name).is_none()
            && let Some(k) = self.global(name)
            && matches!(&self.consts[k as usize], Value::Closure(c) if c.env.is_none())
        {
            // A closure takes no capture positions.
            let start = self.alloc_n(present.len().max(1))?;
            for (i, a) in present.iter().enumerate() {
                self.expr(*a, start + Reg::try_from(i).unwrap_or(0), CAP_NO)?;
            }
            let n = u16::try_from(present.len()).map_err(|_| "too many arguments")?;
            let aux = self.aux(Aux::Global { k, node });
            self.emit(Op::CallGlobal { dst, aux, start, n, cap, tail });
            return Ok(());
        }
        let callee_reg = self.operand(*callee, &present)?;
        // Whether the arguments are capture positions: statically when the callee
        // is a global of a function without environment, otherwise at run time.
        let arg_cap = match self.code.node(*callee) {
            Node::Var(name) if self.local(name).is_none() => CAP_DYNAMIC,
            _ => CAP_DYNAMIC,
        };
        let arg_cap = if arg_cap == CAP_DYNAMIC { callee_reg } else { arg_cap };
        let start = self.alloc_n(present.len().max(1))?;
        for (i, a) in present.iter().enumerate() {
            self.expr(*a, start + Reg::try_from(i).unwrap_or(0), arg_cap)?;
        }
        if present.len() != args.len() {
            self.emit(Op::Partial { dst, callee: callee_reg, start, node });
            if tail {
                self.emit(Op::Ret { src: dst });
            }
            return Ok(());
        }
        let n = u16::try_from(present.len()).map_err(|_| "too many arguments")?;
        self.emit(Op::Call { dst, callee: callee_reg, start, n, node, cap, tail });
        Ok(())
    }

    /// Delegate `node` to the tree walker.
    fn delegate(&mut self, node: NodeId, dst: Reg, cap: Cap, tail: bool) -> Result<(), Reject> {
        let names = self.snapshot(node)?;
        let aux = self.aux(Aux::Snapshot(names));
        self.emit(Op::Eval { dst, node, cap, aux, tail });
        Ok(())
    }

    /// Compile `match` `node` (no `catch`) into `dst`, or completing the function
    /// with `tail`: as `patterns::select` and `run_arm` evaluate it. The scrutinee
    /// first; then each arm in order: its pattern, binding its names, then its
    /// guard with them, the first that holds running its body.
    fn match_(&mut self, node: NodeId, dst: Reg, tail: bool) -> Result<(), Reject> {
        let Node::Pattern(p) = self.code.node(node) else { return Err("not a match") };
        let mark = self.next;
        let src = self.alloc()?;
        self.expr(p.scrutinee(), src, CAP_NO)?;
        let mut ends = Vec::new();
        for (i, arm) in p.arms().iter().enumerate() {
            let saved = (self.locals.len(), self.next);
            let mut names = Vec::new();
            arm.pattern().names(&mut names);
            let mut binds = Vec::new();
            let mut fresh = Vec::new();
            for n in names {
                let r = self.alloc()?;
                binds.push((Rc::clone(&n), r));
                fresh.push(Local { name: n, reg: r, mutable: false, may_err: true });
            }
            let arm_index = u32::try_from(i).map_err(|_| "too many arms")?;
            let aux = self.aux(Aux::Arm { node, arm: arm_index, names: binds.into_boxed_slice() });
            let skip = self.emit(Op::Match { src, aux, to: 0 });
            self.locals.extend(fresh);
            let guard = match arm.guard() {
                Some(g) => Some(self.cond(g, node)?),
                None => None,
            };
            if tail {
                self.tail(arm.body())?;
            } else {
                self.expr(arm.body(), dst, CAP_NO)?;
                ends.push(self.emit(Op::Jump { to: 0 }));
            }
            self.restore(saved);
            let here = self.here();
            self.patch(skip, here);
            if let Some(j) = guard {
                self.patch(j, here);
            }
        }
        self.emit(Op::NoMatch { src, node });
        let here = self.here();
        for j in ends {
            self.patch(j, here);
        }
        self.next = mark;
        Ok(())
    }

    /// The locals delegated node (or lambda) `node` sees, checking it may see copies.
    fn snapshot(&mut self, node: NodeId) -> Result<Box<[(Name, Reg)]>, Reject> {
        let mut scan = Scan::default();
        scan.walk(self.code, node);
        if scan.escapes {
            return Err("break or continue leaves a delegated node");
        }
        let mut names: Vec<(Name, Reg)> = Vec::new();
        for name in &scan.assigned {
            if self.local(name).is_some() {
                return Err("a delegated node assigns a local");
            }
        }
        for name in &scan.lambda_names {
            let count = self.bound.get(name).copied().unwrap_or(0);
            match self.local(name) {
                Some(l) if l.mutable => return Err("a lambda sees a mut local"),
                Some(_) if count > 1 => return Err("a lambda sees a name bound twice"),
                None if count > 0 => return Err("a lambda sees a name bound later"),
                _ => {}
            }
        }
        for name in scan.names.iter().chain(&scan.lambda_names) {
            if names.iter().any(|(n, _)| n == name) {
                continue;
            }
            if let Some(l) = self.local(name) {
                names.push((Rc::clone(&l.name), l.reg));
            }
        }
        Ok(names.into_boxed_slice())
    }

    fn loop_(
        &mut self,
        node: NodeId,
        kind: &LoopNode,
        body: NodeId,
        dst: Reg,
    ) -> Result<(), Reject> {
        let res = self.alloc()?;
        let saved = (self.locals.len(), self.next);
        match kind {
            LoopNode::Loop => {
                let top = self.here();
                self.loops.push(LoopCtx {
                    res,
                    breaks: Vec::new(),
                    cont: Some(top),
                    conts: Vec::new(),
                });
                self.discard(body)?;
                self.emit(Op::Jump { to: top });
                self.end_loop(None)?;
            }
            // Rotated: the test once before the first iteration and then at the
            // bottom of each, as often and in the same order as at the top.
            LoopNode::While(cond) if self.compares(*cond) => {
                let exit = self.cond(*cond, node)?;
                let top = self.here();
                self.loops.push(LoopCtx { res, breaks: Vec::new(), cont: None, conts: Vec::new() });
                self.discard(body)?;
                let test = self.here();
                if let Some(l) = self.loops.last_mut() {
                    l.cont = Some(test);
                }
                self.loop_test(*cond, top)?;
                self.end_loop(Some(exit))?;
            }
            LoopNode::While(cond) => {
                let top = self.here();
                let exit = self.cond(*cond, node)?;
                self.loops.push(LoopCtx {
                    res,
                    breaks: Vec::new(),
                    cont: Some(top),
                    conts: Vec::new(),
                });
                self.discard(body)?;
                self.emit(Op::Jump { to: top });
                self.end_loop(Some(exit))?;
            }
            LoopNode::For { binder, items, traversal: None } => {
                let src = self.alloc()?;
                self.expr(*items, src, CAP_NO)?;
                let slot = self.alloc_n(3)?;
                self.emit(Op::ForStart { slot, src, node });
                let top = self.here();
                let item = self.alloc()?;
                let exit = self.emit(Op::ForNext { slot, dst: item, to: 0 });
                self.loops.push(LoopCtx {
                    res,
                    breaks: Vec::new(),
                    cont: Some(top),
                    conts: Vec::new(),
                });
                self.binder(binder, item, node)?;
                self.discard(body)?;
                self.emit(Op::Jump { to: top });
                self.end_loop(Some(exit))?;
            }
            LoopNode::For { binder, items, traversal: Some((start, next)) } => {
                let source = self.alloc()?;
                self.expr(*items, source, CAP_NO)?;
                self.locals.push(Local {
                    name: TRAVERSAL_SOURCE.into(),
                    reg: source,
                    mutable: false,
                    may_err: false,
                });
                let state = self.alloc()?;
                self.expr(*start, state, CAP_NO)?;
                self.locals.push(Local {
                    name: TRAVERSAL_STATE.into(),
                    reg: state,
                    mutable: false,
                    may_err: false,
                });
                let top = self.here();
                let answer = self.alloc()?;
                self.expr(*next, answer, CAP_NO)?;
                let item = self.alloc()?;
                let exit = self.emit(Op::Stepped { src: answer, item, state, to: 0, node });
                self.loops.push(LoopCtx {
                    res,
                    breaks: Vec::new(),
                    cont: Some(top),
                    conts: Vec::new(),
                });
                self.binder(binder, item, node)?;
                self.discard(body)?;
                self.emit(Op::Jump { to: top });
                self.end_loop(Some(exit))?;
            }
        }
        self.restore(saved);
        self.emit(Op::Move { dst, src: res });
        Ok(())
    }

    /// Bind a `for` binder to the item in `item`.
    fn binder(&mut self, binder: &Pat, item: Reg, node: NodeId) -> Result<(), Reject> {
        match binder {
            Pat::Wild => {}
            Pat::Bind(name) => self.locals.push(Local {
                name: Rc::clone(name),
                reg: item,
                mutable: false,
                may_err: true,
            }),
            pattern => {
                let mut names = Vec::new();
                pattern.names(&mut names);
                let mut binds = Vec::new();
                for n in names {
                    let r = self.alloc()?;
                    binds.push((Rc::clone(&n), r));
                    self.locals.push(Local { name: n, reg: r, mutable: false, may_err: true });
                }
                let aux = self
                    .aux(Aux::Bind { names: binds.into_boxed_slice(), at: PatAt::For { node } });
                self.emit(Op::Bind { src: item, aux });
            }
        }
        Ok(())
    }

    /// Close the innermost loop: the normal exit (from `exit`) yields `()`, `break`
    /// jumps past it with its value.
    fn end_loop(&mut self, exit: Option<usize>) -> Result<(), Reject> {
        let l = self.loops.pop().ok_or("no loop")?;
        if let Some(exit) = exit {
            let here = self.here();
            self.patch(exit, here);
            let k = self.konst_unit();
            self.emit(Op::Const { dst: l.res, k });
        }
        let end = self.here();
        for b in l.breaks {
            self.patch(b, end);
        }
        if let Some(to) = l.cont {
            for c in l.conts {
                self.patch(c, to);
            }
        }
        Ok(())
    }
}

/// A placeholder: the argument capture is decided by the callee register.
const CAP_DYNAMIC: Cap = u16::MAX - 2;

fn cmp_of(op: BinaryOp) -> Option<Cmp> {
    Some(match op {
        BinaryOp::Lt => Cmp::Lt,
        BinaryOp::LtEq => Cmp::Le,
        BinaryOp::Gt => Cmp::Gt,
        BinaryOp::GtEq => Cmp::Ge,
        BinaryOp::Eq => Cmp::Eq,
        BinaryOp::NotEq => Cmp::Ne,
        _ => return None,
    })
}

fn arith_of(op: BinaryOp) -> Option<Arith> {
    Some(match op {
        BinaryOp::Add => Arith::Add,
        BinaryOp::Sub => Arith::Sub,
        BinaryOp::Mul => Arith::Mul,
        BinaryOp::Div => Arith::Div,
        BinaryOp::Rem => Arith::Rem,
        _ => return None,
    })
}

/// Whether the compiler handles `node` itself (rather than delegating it).
fn natively(node: &Node) -> bool {
    match node {
        Node::Handler(h) => matches!(h, crate::handlers::HandlerNode::Member { .. }),
        Node::Pattern(p) => !p.is_catch(),
        Node::Data(d) => !matches!(d, DataNode::Absent { .. }),
        _ => true,
    }
}

/// The nodes `id` evaluates directly; with `lambdas`, also lambda bodies.
fn children(code: &Code, id: NodeId, out: &mut Vec<NodeId>, lambdas: bool) {
    match code.node(id) {
        Node::Const(_) | Node::Var(_) | Node::Continue | Node::Break(None) | Node::Return(None) => {
        }
        Node::Tuple(items) | Node::List(items) => out.extend(items.iter().copied()),
        Node::Block(b) => {
            for s in b.stmts.iter() {
                match &s.kind {
                    StmtKind::Let { init, .. }
                    | StmtKind::LetPattern { init, .. }
                    | StmtKind::Expr(init) => out.push(*init),
                    StmtKind::Assign { value, .. } => out.push(*value),
                    StmtKind::SetField { path, value, .. } => {
                        out.extend(path.iter().filter_map(PlaceStep::index));
                        out.push(*value);
                    }
                }
            }
        }
        Node::Lambda(f) => {
            if lambdas {
                out.push(code.fun(*f).body);
            }
        }
        Node::If { cond, then, otherwise } => {
            out.extend([*cond, *then]);
            out.extend(*otherwise);
        }
        Node::Negate(n)
        | Node::Propagate(n)
        | Node::Forward(n)
        | Node::RowComplete(n)
        | Node::Complete { inner: n, .. }
        | Node::Break(Some(n))
        | Node::Return(Some(n)) => out.push(*n),
        Node::Binary { left, right, .. } => out.extend([*left, *right]),
        Node::Index { object, index } => out.extend([*object, *index]),
        Node::Call { callee, args } => {
            out.push(*callee);
            out.extend(args.iter().flatten().copied());
        }
        Node::Handler(h) => h.children(out),
        Node::Pattern(p) => p.children(out),
        Node::Data(d) => d.children(out),
        Node::Interp(parts) => out.extend(parts.iter().filter_map(|p| match p {
            InterpNode::Expr(e) => Some(*e),
            InterpNode::Text(_) => None,
        })),
        Node::Loop { kind, body } => {
            match kind {
                LoopNode::Loop => {}
                LoopNode::While(c) => out.push(*c),
                LoopNode::For { items, traversal, .. } => {
                    out.push(*items);
                    if let Some((a, b)) = traversal {
                        out.extend([*a, *b]);
                    }
                }
            }
            out.push(*body);
        }
    }
}

/// Whether `node` may complete the enclosing function (`return`, `*`, row
/// completion), which a clause body compiled on its own cannot (outside lambdas).
/// (`!` it compiles: an `Err` unwinds from a clause body, see `fail!`.)
fn leaves(code: &Code, node: NodeId) -> bool {
    let mut stack = vec![node];
    let mut kids = Vec::new();
    while let Some(id) = stack.pop() {
        if matches!(code.node(id), Node::Forward(_) | Node::RowComplete(_) | Node::Return(_)) {
            return true;
        }
        kids.clear();
        children(code, id, &mut kids, false);
        stack.extend(kids.iter().copied());
    }
    false
}

/// Whether evaluating `node` may assign a binding (outside lambdas).
fn assigns(code: &Code, node: NodeId) -> bool {
    let mut stack = vec![node];
    let mut kids = Vec::new();
    while let Some(id) = stack.pop() {
        if let Node::Block(b) = code.node(id)
            && b.stmts
                .iter()
                .any(|s| matches!(s.kind, StmtKind::Assign { .. } | StmtKind::SetField { .. }))
        {
            return true;
        }
        kids.clear();
        children(code, id, &mut kids, false);
        stack.extend(kids.iter().copied());
    }
    false
}

/// What a delegated node does with the names around it.
#[derive(Default)]
struct Scan {
    /// Names it reads (outside lambdas).
    names: Vec<Name>,
    /// Names lambdas in it read.
    lambda_names: Vec<Name>,
    /// Names it assigns, in lambdas too.
    assigned: Vec<Name>,
    /// A `break` or `continue` leaves it.
    escapes: bool,
}

impl Scan {
    fn walk(&mut self, code: &Code, root: NodeId) {
        // (node, inside a lambda, loops entered inside the node)
        let mut stack = vec![(root, false, 0u32)];
        let mut kids = Vec::new();
        while let Some((id, in_lambda, loops)) = stack.pop() {
            let names = if in_lambda { &mut self.lambda_names } else { &mut self.names };
            match code.node(id) {
                Node::Var(name) => names.push(Rc::clone(name)),
                Node::Forward(_) | Node::RowComplete(_) => names.push(ROW_PARAM.into()),
                Node::Break(_) | Node::Continue if !in_lambda && loops == 0 => {
                    self.escapes = true;
                }
                Node::Block(b) => {
                    for s in b.stmts.iter() {
                        if let StmtKind::Assign { name, .. }
                        | StmtKind::SetField { root: name, .. } = &s.kind
                        {
                            self.assigned.push(Rc::clone(name));
                            names.push(Rc::clone(name));
                        }
                    }
                }
                Node::Lambda(f) => {
                    stack.push((code.fun(*f).body, true, loops));
                    continue;
                }
                _ => {}
            }
            kids.clear();
            children(code, id, &mut kids, false);
            let inner = match code.node(id) {
                Node::Loop { body, .. } => Some(*body),
                _ => None,
            };
            for k in &kids {
                let l = if Some(*k) == inner { loops + 1 } else { loops };
                stack.push((*k, in_lambda, l));
            }
        }
    }
}
