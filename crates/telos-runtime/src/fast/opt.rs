//! A bounded optimizer over the compiled bytecode, run once when a program loads.
//!
//! Every rewrite keeps what a run of the function can observe: its result, the
//! defects it raises (with their spans: rewritten instructions keep their `node`),
//! the effects, host requests and calls it makes, in order, and the frame limit it
//! hits. The step budget still advances by one per instruction, so a loop still
//! pauses for the host (and can be cancelled) on every iteration: no rewrite turns a
//! loop into code without an instruction. What changes is how many instructions
//! (and so budget steps) the same work takes, and which dead or non-escaping values
//! are made at all.
//!
//! The passes, repeated a few rounds over each function:
//!
//! - **Constant folding** within a basic block: an `Int`/`Bool` known in a register
//!   folds the arithmetic, comparisons, branches and checks that read it, when the
//!   fold cannot fail (an overflow or a division by zero is left to run and raise
//!   or promote as before); a constant right operand turns an instruction into its
//!   immediate form; a tuple, list or record of constants becomes a constant, and
//!   a field read of a constant record a constant; a second frame check in a block
//!   without a call between is dropped.
//! - **Copy propagation**: a `Move` whose copy is read once, by the next
//!   instruction, and then dead is read from its source instead.
//! - **Dead code elimination**: unreachable instructions, jumps to the next
//!   instruction, and instructions without effect (a constant, a copy, a tuple,
//!   list or record, a closure without captured locals) whose result is dead.
//! - **Jump threading**: a jump to a jump goes to its target, a jump to a `return`
//!   returns.
//!
//! Between functions:
//!
//! - **Self tail calls** of a function become [`Op::Restart`]: the same frame
//!   replacement, without the call's lookups.
//! - **Inlining** of small leaf functions (straight-line arithmetic and branches,
//!   no calls, no loops) at their direct calls, after a [`Op::FrameCheck`] for a
//!   non-tail call so the frame limit is hit where it was. A leaf can neither
//!   recurse nor produce an `error` value, so the call's return mode cannot matter.
//!
//! Escape analysis is the part of these that removes allocations: a tuple, list,
//! record or closure that never escapes (its register is dead) is not made, and one
//! made of constants is made once, at load.

use std::collections::HashMap;
use std::rc::Rc;

use super::{
    Aux, Code, DataNode, Effect, Entry, FastFn, Int, Live, MAX_REGS, Node, Op, Record, Reg, Shape,
    Table, Tuple, Value, arith_small, cmp_small, effect, live_in, liveness, parks,
};

/// Rounds of the local passes per function.
const ROUNDS: usize = 4;
/// The most instructions an inlined leaf may have.
const LEAF_OPS: usize = 12;
/// The most registers an inlined leaf may use.
const LEAF_REGS: usize = 16;
/// How many instructions inlining may add to one function, beyond its own size.
const GROWTH: usize = 64;
/// Jumps followed when threading one.
const HOPS: usize = 8;

/// Optimize every compiled function of `table` (functions and clause bodies), and
/// set their liveness ([`FastFn::live`]: the compiler leaves it for this).
pub(super) fn optimize(code: &Code, table: &mut Table) {
    let functions = table.functions;
    let mut caches: Vec<Cache> = Vec::with_capacity(table.fns.len());
    for (id, f) in table.fns.iter_mut().enumerate() {
        let Some(f) = f else {
            caches.push(Cache::default());
            continue;
        };
        if id < functions {
            restart(f, id);
        }
        caches.push(local(code, f));
    }
    let leaves: Vec<Option<Leaf>> =
        table.fns.iter().take(functions).map(|f| f.as_ref().and_then(|f| leaf(code, f))).collect();
    if leaves.iter().any(Option::is_some) {
        for (id, f) in table.fns.iter_mut().enumerate() {
            let Some(f) = f else { continue };
            if inline(code, f, id, &leaves) {
                caches[id] = local(code, f);
            }
        }
    }
    for (f, cache) in table.fns.iter_mut().zip(caches) {
        let Some(f) = f else { continue };
        f.live = cache.live(&Shape { code, aux: &f.aux, max: f.regs }, &f.ops);
    }
}

/// The local passes, to a fixed point or [`ROUNDS`]. The analysis of the code they
/// leave, if the last round made one and changed nothing after it.
fn local(code: &Code, f: &mut FastFn) -> Cache {
    let mut ops = std::mem::take(&mut f.ops).into_vec();
    let mut consts = std::mem::take(&mut f.consts).into_vec();
    let mut cache = Cache::default();
    for _ in 0..ROUNDS {
        let shape = Shape { code, aux: &f.aux, max: f.regs };
        let c = fold(&shape, &mut ops, &mut consts, &mut cache);
        let mut changed = cache.update(c);
        changed |= cache.update(thread(&mut ops));
        let c = propagate(&shape, &mut ops, &mut cache);
        changed |= cache.update(c);
        let c = sweep(&shape, &mut ops, &mut cache);
        changed |= cache.update(c);
        if !changed {
            break;
        }
    }
    f.ops = ops.into_boxed_slice();
    f.consts = consts.into_boxed_slice();
    cache
}

// --- shared helpers -------------------------------------------------------------------

/// The jump target of `op`, if it has one ([`Op::Restart`]'s `pc` 0 is implicit).
fn target(op: &mut Op) -> Option<&mut u32> {
    match op {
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
        | Op::Match { to, .. } => Some(to),
        _ => None,
    }
}

/// Which instructions are jump targets (a basic block starts there).
fn leaders(ops: &[Op]) -> Vec<bool> {
    let mut out = vec![false; ops.len() + 1];
    out[0] = true;
    for op in ops {
        let mut op = *op;
        if let Some(to) = target(&mut op) {
            out[(*to as usize).min(ops.len())] = true;
        }
    }
    out
}

/// A no-op: a jump to the next instruction, which [`sweep`] removes.
fn nop(pc: usize) -> Op {
    Op::Jump { to: u32::try_from(pc + 1).unwrap_or(u32::MAX) }
}

/// Keep the instructions `keep` marks, retargeting jumps: a jump to a removed
/// instruction goes to the next kept one.
fn compact(ops: &mut Vec<Op>, keep: &[bool]) {
    let n = ops.len();
    let mut at = vec![0u32; n + 1];
    let mut next = 0u32;
    for pc in 0..n {
        at[pc] = next;
        if keep[pc] {
            next += 1;
        }
    }
    at[n] = next;
    let mut out = Vec::with_capacity(next as usize);
    for (pc, op) in ops.iter().enumerate() {
        if keep[pc] {
            let mut op = *op;
            if let Some(to) = target(&mut op) {
                *to = at[(*to as usize).min(n)];
            }
            out.push(op);
        }
    }
    *ops = out;
}

/// The [`Liveness`] of a function's code while no pass changes it: the passes of
/// a round share it, and the last one, if the code did not change since, gives the
/// function's [`Live`] sets.
#[derive(Default)]
struct Cache(Option<Rc<Liveness>>);

impl Cache {
    fn analysis(&mut self, shape: &Shape<'_>, ops: &[Op]) -> Rc<Liveness> {
        Rc::clone(self.0.get_or_insert_with(|| Rc::new(Liveness::of(shape, ops))))
    }

    /// The liveness of `ops`, unless they are too large to analyse.
    fn get(&mut self, shape: &Shape<'_>, ops: &[Op]) -> Option<Rc<Liveness>> {
        let live = self.analysis(shape, ops);
        live.bits.is_some().then_some(live)
    }

    /// After `changed` code, forget it.
    fn update(&mut self, changed: bool) -> bool {
        if changed {
            self.0 = None;
        }
        changed
    }

    /// The [`Live`] sets of `ops`, from the cache if it holds them.
    fn live(self, shape: &Shape<'_>, ops: &[Op]) -> Live {
        match self.0.and_then(|l| Rc::try_unwrap(l).ok()) {
            Some(l) => parks(&l.effects, l.bits.map(|bits| (l.words, bits))),
            None => liveness(shape, ops),
        }
    }
}

/// The live-in sets of a function's code (`None` for code too large to analyse),
/// and whether register `r` is in the one of `pc`.
struct Liveness {
    effects: Vec<Effect>,
    words: usize,
    bits: Option<Vec<u64>>,
}

impl Liveness {
    fn of(shape: &Shape<'_>, ops: &[Op]) -> Self {
        let effects: Vec<_> = ops.iter().map(|op| effect(shape, *op)).collect();
        let (words, bits) = live_in(shape, &effects).map_or((0, None), |(w, b)| (w, Some(b)));
        Self { effects, words, bits }
    }

    fn has(&self, pc: usize, r: usize) -> bool {
        let bits = self.bits.as_deref().unwrap_or_default();
        let w = bits.get(pc * self.words + r / 64).copied().unwrap_or(0);
        w & (1 << (r % 64)) != 0
    }

    /// Whether `r` is dead after `op` at `pc`, on every edge out.
    fn dead_after(&self, shape: &Shape<'_>, op: Op, pc: usize, r: usize) -> bool {
        let e = effect(shape, op);
        (!e.falls || !self.has(pc + 1, r)) && e.to.is_none_or(|to| !self.has(to as usize, r))
    }
}

// --- constant folding -----------------------------------------------------------------

/// A value known in a register.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Known {
    Int(i64),
    Bool(bool),
    /// Constant `k`, any other value.
    Const(u32),
}

fn value_of(consts: &[Value], k: Known) -> Value {
    match k {
        Known::Int(n) => Value::Int(Int::from(n)),
        Known::Bool(b) => Value::Bool(b),
        Known::Const(k) => consts[k as usize].clone(),
    }
}

fn known_of(consts: &[Value], k: u32) -> Known {
    match &consts[k as usize] {
        Value::Int(n) => n.to_i64().map_or(Known::Const(k), Known::Int),
        Value::Bool(b) => Known::Bool(*b),
        _ => Known::Const(k),
    }
}

/// The instruction loading `v` into `dst`, adding a constant if needed (a scalar
/// one already there is reused).
fn load(consts: &mut Vec<Value>, dst: Reg, v: Value) -> Op {
    if let Value::Int(n) = &v
        && let Some(n) = n.to_i64().and_then(|n| i32::try_from(n).ok())
    {
        return Op::Int { dst, n };
    }
    let scalar = |c: &Value| match (c, &v) {
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Int(a), Value::Int(b)) => a.to_i64().is_some() && a.to_i64() == b.to_i64(),
        _ => false,
    };
    let k = match consts.iter().position(scalar) {
        Some(k) => k,
        None => {
            consts.push(v);
            consts.len() - 1
        }
    };
    Op::Const { dst, k: u32::try_from(k).unwrap_or(u32::MAX) }
}

/// Fold what the registers known to hold constants decide, block by block.
#[allow(clippy::too_many_lines, reason = "one arm per instruction")]
fn fold(shape: &Shape<'_>, ops: &mut [Op], consts: &mut Vec<Value>, cache: &mut Cache) -> bool {
    let lead = leaders(ops);
    // The liveness (for whether an aggregate's parts are dead after it) only for a
    // function that makes one.
    let aggregates =
        ops.iter().any(|op| matches!(op, Op::Tuple { .. } | Op::List { .. } | Op::Record { .. }));
    // (Rewrites below only remove reads, so this stays an over-approximation.)
    let live = if aggregates { cache.get(shape, ops) } else { None };
    let mut known: Vec<Option<Known>> = vec![None; shape.max.max(1)];
    // Whether an [`Op::FrameCheck`] passed earlier in the block.
    let mut checked = false;
    let mut changed = false;
    let int = |k: &[Option<Known>], r: Reg| match k[r as usize] {
        Some(Known::Int(n)) => Some(n),
        _ => None,
    };
    // A known `Int` that fits an immediate operand.
    let imm = |k: &[Option<Known>], r: Reg| match k[r as usize] {
        Some(Known::Int(n)) => i32::try_from(n).ok(),
        _ => None,
    };
    let boolean = |k: &[Option<Known>], r: Reg| match k[r as usize] {
        Some(Known::Bool(b)) => Some(b),
        _ => None,
    };
    for pc in 0..ops.len() {
        if lead[pc] {
            known.fill(None);
            checked = false;
        }
        let op = ops[pc];
        // The rewrite, and what the instruction leaves known in its `dst`.
        let mut new = None;
        let mut result: Option<(Reg, Option<Known>)> = None;
        match op {
            Op::Int { dst, n } => result = Some((dst, Some(Known::Int(i64::from(n))))),
            Op::Const { dst, k } => result = Some((dst, Some(known_of(consts, k)))),
            Op::Move { dst, src } => result = Some((dst, known[src as usize])),
            Op::Arith { op: a_op, dst, a, b, node } => {
                let folded =
                    int(&known, a).zip(int(&known, b)).and_then(|(x, y)| arith_small(a_op, x, y));
                match (folded, imm(&known, b)) {
                    (Some(r), _) => {
                        new = Some(load(consts, dst, Value::Int(Int::from(r))));
                        result = Some((dst, Some(Known::Int(r))));
                    }
                    (None, Some(n)) => {
                        new = Some(Op::ArithI { op: a_op, dst, a, n, node });
                        result = Some((dst, None));
                    }
                    (None, None) => result = Some((dst, None)),
                }
            }
            Op::ArithI { op: a_op, dst, a, n, .. } => match int(&known, a) {
                Some(x) if arith_small(a_op, x, i64::from(n)).is_some() => {
                    let r = arith_small(a_op, x, i64::from(n)).unwrap_or_default();
                    new = Some(load(consts, dst, Value::Int(Int::from(r))));
                    result = Some((dst, Some(Known::Int(r))));
                }
                _ => result = Some((dst, None)),
            },
            Op::Negate { dst, a, .. } => match int(&known, a).and_then(i64::checked_neg) {
                Some(r) => {
                    new = Some(load(consts, dst, Value::Int(Int::from(r))));
                    result = Some((dst, Some(Known::Int(r))));
                }
                None => result = Some((dst, None)),
            },
            Op::Cmp { op: c, dst, a, b, node } => {
                match (int(&known, a), int(&known, b), imm(&known, b)) {
                    (Some(x), Some(y), _) => {
                        let v = cmp_small(c, x, y);
                        new = Some(load(consts, dst, Value::Bool(v)));
                        result = Some((dst, Some(Known::Bool(v))));
                    }
                    (_, _, Some(n)) => {
                        new = Some(Op::CmpI { op: c, dst, a, n, node });
                        result = Some((dst, None));
                    }
                    _ => result = Some((dst, None)),
                }
            }
            Op::CmpI { op: c, dst, a, n, .. } => match int(&known, a) {
                Some(x) => {
                    let v = cmp_small(c, x, i64::from(n));
                    new = Some(load(consts, dst, Value::Bool(v)));
                    result = Some((dst, Some(Known::Bool(v))));
                }
                None => result = Some((dst, None)),
            },
            Op::BrCmp { op: c, a, b, to, node } => {
                match (int(&known, a), int(&known, b), imm(&known, b)) {
                    (Some(x), Some(y), _) => {
                        new = Some(if cmp_small(c, x, y) { nop(pc) } else { Op::Jump { to } });
                    }
                    (_, _, Some(n)) => new = Some(Op::BrCmpI { op: c, a, n, to, node }),
                    _ => {}
                }
            }
            Op::BrCmpI { op: c, a, n, to, .. } => {
                if let Some(x) = int(&known, a) {
                    let holds = cmp_small(c, x, i64::from(n));
                    new = Some(if holds { nop(pc) } else { Op::Jump { to } });
                }
            }
            Op::LoopCmp { op: c, a, b, to, node } => {
                match (int(&known, a), int(&known, b), imm(&known, b)) {
                    (Some(x), Some(y), _) => {
                        new = Some(if cmp_small(c, x, y) { Op::Jump { to } } else { nop(pc) });
                    }
                    (_, _, Some(n)) => new = Some(Op::LoopCmpI { op: c, a, n, to, node }),
                    _ => {}
                }
            }
            Op::LoopCmpI { op: c, a, n, to, .. } => {
                if let Some(x) = int(&known, a) {
                    let holds = cmp_small(c, x, i64::from(n));
                    new = Some(if holds { Op::Jump { to } } else { nop(pc) });
                }
            }
            Op::JumpIfNot { cond, to, .. } => {
                if let Some(b) = boolean(&known, cond) {
                    new = Some(if b { nop(pc) } else { Op::Jump { to } });
                }
            }
            Op::Short { reg, or, to, .. } => {
                if let Some(b) = boolean(&known, reg) {
                    new = Some(if b == or { Op::Jump { to } } else { nop(pc) });
                }
            }
            Op::Fit { reg, ty, .. } => {
                if int(&known, reg).is_some_and(|n| ty.holds(i128::from(n))) {
                    new = Some(nop(pc));
                }
            }
            Op::BoolCheck { reg, .. } => {
                if boolean(&known, reg).is_some() {
                    new = Some(nop(pc));
                }
            }
            Op::CheckErr { reg, .. } => {
                if matches!(known[reg as usize], Some(Known::Int(_) | Known::Bool(_))) {
                    new = Some(nop(pc));
                }
            }
            Op::Tuple { dst, start, n } | Op::List { dst, start, n } => {
                let regs = start as usize..start as usize + n as usize;
                let items: Option<Vec<Value>> =
                    regs.clone().map(|r| known[r].map(|k| value_of(consts, k))).collect();
                let dead = live.as_ref().is_some_and(|l| regs.clone().all(|r| !l.has(pc + 1, r)));
                match items {
                    Some(items) if dead && regs.clone().all(|r| r != dst as usize) => {
                        let v = if matches!(op, Op::List { .. }) {
                            Value::list(items)
                        } else {
                            Value::Tuple(std::rc::Rc::new(Tuple::new(items)))
                        };
                        consts.push(v);
                        let k = u32::try_from(consts.len() - 1).unwrap_or(u32::MAX);
                        new = Some(Op::Const { dst, k });
                        result = Some((dst, Some(Known::Const(k))));
                    }
                    _ => {
                        for r in regs {
                            known[r] = None;
                        }
                        result = Some((dst, None));
                    }
                }
            }
            Op::Record { dst, start, node } => {
                let Node::Data(DataNode::Record(entries)) = shape.code.node(node) else {
                    known.fill(None);
                    continue;
                };
                let regs = start as usize..start as usize + entries.len();
                let fields: Option<Vec<_>> = entries
                    .iter()
                    .zip(regs.clone())
                    .map(|(e, r)| match (e, known[r]) {
                        (Entry::Field(name, _), Some(k)) => {
                            Some((std::rc::Rc::clone(name), value_of(consts, k)))
                        }
                        _ => None,
                    })
                    .collect();
                let dead = live.as_ref().is_some_and(|l| regs.clone().all(|r| !l.has(pc + 1, r)));
                match fields {
                    Some(fields) if dead && regs.clone().all(|r| r != dst as usize) => {
                        consts.push(Value::Record(std::rc::Rc::new(Record::new(fields))));
                        let k = u32::try_from(consts.len() - 1).unwrap_or(u32::MAX);
                        new = Some(Op::Const { dst, k });
                        result = Some((dst, Some(Known::Const(k))));
                    }
                    _ => {
                        for r in regs {
                            known[r] = None;
                        }
                        result = Some((dst, None));
                    }
                }
            }
            Op::Jump { .. } | Op::Ret { .. } | Op::Spread { .. } => {}
            // A field of a constant record (one folded above, say) is a constant:
            // the record need not be made at all if nothing else reads it.
            Op::GetField { dst, obj, aux } => {
                let field = match (known[obj as usize], &shape.aux[aux as usize]) {
                    (Some(Known::Const(k)), Aux::Field { name, .. }) => match &consts[k as usize] {
                        Value::Record(r) => r.find(name, 0).map(|(_, v)| v.clone()),
                        _ => None,
                    },
                    _ => None,
                };
                match field {
                    Some(v) => {
                        let op = load(consts, dst, v);
                        let k = match op {
                            Op::Int { n, .. } => Known::Int(i64::from(n)),
                            Op::Const { k, .. } => known_of(consts, k),
                            _ => unreachable!("load gives a constant"),
                        };
                        new = Some(op);
                        result = Some((dst, Some(k)));
                    }
                    None => result = Some((dst, None)),
                }
            }
            Op::Index { dst, .. } | Op::Field { dst, .. } => result = Some((dst, None)),
            // A frame check after one in the same block, with no call between them,
            // sees the same number of frames.
            Op::FrameCheck => {
                if checked {
                    new = Some(nop(pc));
                }
                checked = true;
            }
            // Anything else may write registers it does not name (a pattern's
            // names, a loop's state, a call's arguments) or push frames: forget
            // everything.
            _ => {
                known.fill(None);
                checked = false;
            }
        }
        if let Some(new) = new {
            ops[pc] = new;
            changed = true;
        }
        if let Some((dst, k)) = result {
            known[dst as usize] = k;
        }
        let mut after = ops[pc];
        if !effect(shape, after).falls || target(&mut after).is_some_and(|to| *to as usize == pc) {
            known.fill(None);
            checked = false;
        }
    }
    changed
}

// --- jump threading -------------------------------------------------------------------

fn thread(ops: &mut [Op]) -> bool {
    let mut changed = false;
    for pc in 0..ops.len() {
        let mut op = ops[pc];
        let Some(to) = target(&mut op) else { continue };
        let mut t = *to as usize;
        for _ in 0..HOPS {
            match ops.get(t) {
                Some(Op::Jump { to: u }) if *u as usize != t => t = *u as usize,
                _ => break,
            }
        }
        if t != *to as usize {
            *to = u32::try_from(t).unwrap_or(u32::MAX);
            ops[pc] = op;
            changed = true;
        }
        if let Op::Jump { to } = ops[pc]
            && let Some(&ret @ Op::Ret { .. }) = ops.get(to as usize)
        {
            ops[pc] = ret;
            changed = true;
        }
    }
    changed
}

// --- copy propagation -----------------------------------------------------------------

/// The registers `op` reads without taking them, as mutable operands.
fn plain_reads(op: &mut Op) -> Vec<&mut Reg> {
    match op {
        Op::Move { src, .. } | Op::Ret { src } => vec![src],
        Op::Arith { a, b, .. }
        | Op::Cmp { a, b, .. }
        | Op::BrCmp { a, b, .. }
        | Op::LoopCmp { a, b, .. } => vec![a, b],
        Op::ArithI { a, .. }
        | Op::CmpI { a, .. }
        | Op::BrCmpI { a, .. }
        | Op::LoopCmpI { a, .. }
        | Op::Negate { a, .. } => vec![a],
        Op::JumpIfNot { cond, .. } => vec![cond],
        Op::Index { obj, idx, .. } => vec![obj, idx],
        Op::GetField { obj, .. } | Op::Field { obj, .. } => vec![obj],
        _ => vec![],
    }
}

/// `Move { dst: d, src: s }` followed by an instruction that reads `d` (not a jump
/// target), after which `d` is dead: the instruction reads `s`, and the move is dead.
fn propagate(shape: &Shape<'_>, ops: &mut [Op], cache: &mut Cache) -> bool {
    // The liveness costs more than the scan: only for a function with candidates.
    if !ops.windows(2).any(|w| matches!(w, [Op::Move { dst, .. }, next] if plain_reads(&mut { *next }).iter().any(|r| **r == *dst)))
    {
        return false;
    }
    let Some(live) = cache.get(shape, ops) else { return false };
    let lead = leaders(ops);
    let mut changed = false;
    let mut pc = 0;
    while pc + 1 < ops.len() {
        let (Op::Move { dst: d, src: s }, false) = (ops[pc], lead[pc + 1]) else {
            pc += 1;
            continue;
        };
        let next_op = ops[pc + 1];
        let e = effect(shape, next_op);
        let uses = e.uses.iter().filter(|&&r| r == d as usize).count();
        let overwritten = e.kills.contains(&(d as usize));
        let mut next = next_op;
        let reads = plain_reads(&mut next);
        let plain = reads.iter().filter(|r| ***r == d).count();
        // Every read of `d` must be one rewritten (not a taken range), and `d` dead
        // after it.
        if d == s
            || plain == 0
            || uses > plain
            || !overwritten && !live.dead_after(shape, next_op, pc + 1, d as usize)
        {
            pc += 1;
            continue;
        }
        for r in reads {
            if *r == d {
                *r = s;
            }
        }
        ops[pc + 1] = next;
        changed = true;
        pc += 2;
    }
    changed
}

// --- dead code ------------------------------------------------------------------------

/// Whether `op` only writes its result: removable when that is dead after it, and,
/// if it takes its operands (`Some(true)`: they are left `()`), they are too.
fn pure(shape: &Shape<'_>, op: Op) -> Option<bool> {
    match op {
        Op::Const { .. } | Op::Int { .. } | Op::Move { .. } => Some(false),
        Op::Tuple { .. } | Op::List { .. } => Some(true),
        // Without spreads, which [`Op::Spread`] checks.
        Op::Record { node, .. } => matches!(
            shape.code.node(node),
            Node::Data(DataNode::Record(entries))
                if entries.iter().all(|e| matches!(e, Entry::Field(..)))
        )
        .then_some(true),
        // Without captured locals it allocates no scope (nor yields for one).
        Op::Lambda { aux, .. } => {
            matches!(&shape.aux[aux as usize], Aux::Lambda { names, .. } if names.is_empty())
                .then_some(false)
        }
        _ => None,
    }
}

/// Remove unreachable instructions, jumps to the next one and dead pure ones.
fn sweep(shape: &Shape<'_>, ops: &mut Vec<Op>, cache: &mut Cache) -> bool {
    let n = ops.len();
    let analysis = cache.analysis(shape, ops);
    let effects = &analysis.effects;
    let live = analysis.bits.is_some().then_some(&*analysis);
    let mut reach = vec![false; n];
    let mut stack = vec![0usize];
    while let Some(pc) = stack.pop() {
        if pc >= n || reach[pc] {
            continue;
        }
        reach[pc] = true;
        let e = &effects[pc];
        if e.falls {
            stack.push(pc + 1);
        }
        if let Some(to) = e.to {
            stack.push(to as usize);
        }
        if matches!(ops[pc], Op::Restart { .. }) {
            stack.push(0);
        }
    }
    let mut keep = reach;
    for pc in 0..n {
        if !keep[pc] {
            continue;
        }
        let op = ops[pc];
        if matches!(op, Op::Jump { to } if to as usize == pc + 1) {
            keep[pc] = false;
        } else if let Some(live) = live
            && let Some(taken) = pure(shape, op)
        {
            let e = &effects[pc];
            let dead = |r: &usize| !live.has(pc + 1, *r);
            if e.falls
                && e.to.is_none()
                && e.kills.iter().all(dead)
                && (!taken || e.uses.iter().all(dead))
            {
                keep[pc] = false;
            }
        }
    }
    if keep.iter().all(|k| *k) {
        return false;
    }
    compact(ops, &keep);
    true
}

// --- tail calls -----------------------------------------------------------------------

/// Turn function `id`'s tail calls of itself into [`Op::Restart`].
fn restart(f: &mut FastFn, id: usize) {
    let mut ops = std::mem::take(&mut f.ops).into_vec();
    for op in &mut ops {
        if let Op::CallDirect { fun, start, n, tail: true, .. } = *op
            && fun as usize == id
            && usize::from(n) == f.params
        {
            *op = Op::Restart { start, n };
        }
    }
    f.ops = ops.into_boxed_slice();
}

// --- inlining -------------------------------------------------------------------------

/// A function small and simple enough to inline.
struct Leaf {
    ops: Vec<Op>,
    consts: Vec<Value>,
    regs: usize,
    params: usize,
}

/// `f` as a [`Leaf`], if it is one: straight-line code (forward jumps only) of
/// instructions that call nothing, park nowhere, read no environment and produce
/// no `error` value, reading no register but its parameters before writing it.
fn leaf(code: &Code, f: &FastFn) -> Option<Leaf> {
    if f.ops.len() > LEAF_OPS || f.regs > LEAF_REGS {
        return None;
    }
    for (pc, op) in f.ops.iter().enumerate() {
        let simple = match op {
            Op::Const { k, .. } => !f.consts[*k as usize].is_error(),
            Op::Int { .. }
            | Op::Move { .. }
            | Op::Arith { .. }
            | Op::ArithI { .. }
            | Op::Cmp { .. }
            | Op::CmpI { .. }
            | Op::Negate { .. }
            | Op::Fit { .. }
            | Op::Ret { .. }
            | Op::BoolCheck { .. }
            | Op::Short { .. }
            | Op::JumpIfNot { .. }
            | Op::BrCmp { .. }
            | Op::BrCmpI { .. }
            | Op::Jump { .. } => true,
            _ => false,
        };
        let mut op = *op;
        let forward = target(&mut op).is_none_or(|to| *to as usize > pc);
        if !simple || !forward {
            return None;
        }
    }
    // No path may fall off the end.
    if !matches!(f.ops.last(), Some(Op::Ret { .. } | Op::Jump { .. })) {
        return None;
    }
    let shape = Shape { code, aux: &f.aux, max: f.regs };
    let live = Liveness::of(&shape, &f.ops);
    live.bits.as_ref()?;
    if (f.params..f.regs).any(|r| live.has(0, r)) {
        return None;
    }
    Some(Leaf { ops: f.ops.to_vec(), consts: f.consts.to_vec(), regs: f.regs, params: f.params })
}

/// Inline the [`Leaf`]s function `id` calls directly. Whether anything changed.
fn inline(code: &Code, f: &mut FastFn, id: usize, leaves: &[Option<Leaf>]) -> bool {
    let budget = f.ops.len() + GROWTH;
    let mut ops = f.ops.to_vec();
    let mut consts = f.consts.to_vec();
    let base = f.regs;
    let mut extra = 0usize;
    let mut changed = false;
    let mut pc = 0;
    while pc < ops.len() {
        let Op::CallDirect { dst, fun, start, n, tail, .. } = ops[pc] else {
            pc += 1;
            continue;
        };
        let Some(Some(leaf)) = leaves.get(fun as usize) else {
            pc += 1;
            continue;
        };
        let size = leaf.ops.len() * 2 + 1;
        let regs = leaf.regs.saturating_sub(leaf.params);
        if fun as usize == id
            || usize::from(n) != leaf.params
            || ops.len() + size > budget
            || base + regs.max(extra) > MAX_REGS
        {
            pc += 1;
            continue;
        }
        // The arguments must be dead after the call (it took them), as the leaf's
        // parameters live in their registers.
        let shape = Shape { code, aux: &f.aux, max: base + extra };
        let live = Liveness::of(&shape, &ops);
        if live.bits.is_none() {
            break;
        }
        if (start as usize..start as usize + usize::from(n)).any(|r| live.has(pc + 1, r)) {
            pc += 1;
            continue;
        }
        let map = |r: Reg| -> Reg {
            let r = r as usize;
            let to = if r < leaf.params { start as usize + r } else { base + r - leaf.params };
            Reg::try_from(to).unwrap_or(Reg::MAX)
        };
        let block = splice(leaf, &mut consts, map, dst, tail, pc);
        extra = extra.max(regs);
        let len = block.len();
        // Retarget the function's own jumps past the call.
        for op in &mut ops {
            if let Some(to) = target(op)
                && *to as usize > pc
            {
                *to += u32::try_from(len - 1).unwrap_or(0);
            }
        }
        ops.splice(pc..=pc, block);
        pc += len;
        changed = true;
    }
    if changed {
        f.ops = ops.into_boxed_slice();
        f.consts = consts.into_boxed_slice();
        f.regs = base + extra;
    }
    changed
}

/// The leaf's code for a call at `at`, its registers renamed by `map`, its result
/// returned (`tail`) or written to `dst` with a jump past the block.
fn splice(
    leaf: &Leaf,
    consts: &mut Vec<Value>,
    map: impl Fn(Reg) -> Reg,
    dst: Reg,
    tail: bool,
    at: usize,
) -> Vec<Op> {
    let first = usize::from(!tail);
    // Where each of the leaf's instructions starts in the block.
    let mut pos = Vec::with_capacity(leaf.ops.len() + 1);
    let mut next = first;
    for op in &leaf.ops {
        pos.push(next);
        next += if !tail && matches!(op, Op::Ret { .. }) { 2 } else { 1 };
    }
    pos.push(next);
    let end = u32::try_from(at + next).unwrap_or(u32::MAX);
    let to_pc = |t: u32| u32::try_from(at + pos[(t as usize).min(leaf.ops.len())]).unwrap_or(0);
    let mut out = Vec::with_capacity(next);
    if !tail {
        out.push(Op::FrameCheck);
    }
    let mut ks: HashMap<u32, u32> = HashMap::new();
    for op in &leaf.ops {
        let mut op = *op;
        match &mut op {
            Op::Const { dst, k } => {
                *dst = map(*dst);
                *k = *ks.entry(*k).or_insert_with(|| {
                    consts.push(leaf.consts[*k as usize].clone());
                    u32::try_from(consts.len() - 1).unwrap_or(u32::MAX)
                });
            }
            Op::Int { dst, .. } => *dst = map(*dst),
            Op::Move { dst, src } => {
                *dst = map(*dst);
                *src = map(*src);
            }
            Op::Arith { dst, a, b, .. } | Op::Cmp { dst, a, b, .. } => {
                *dst = map(*dst);
                *a = map(*a);
                *b = map(*b);
            }
            Op::ArithI { dst, a, .. } | Op::CmpI { dst, a, .. } | Op::Negate { dst, a, .. } => {
                *dst = map(*dst);
                *a = map(*a);
            }
            Op::BrCmp { a, b, to, .. } => {
                *a = map(*a);
                *b = map(*b);
                *to = to_pc(*to);
            }
            Op::BrCmpI { a, to, .. } => {
                *a = map(*a);
                *to = to_pc(*to);
            }
            Op::JumpIfNot { cond, to, .. } => {
                *cond = map(*cond);
                *to = to_pc(*to);
            }
            Op::Short { reg, to, .. } => {
                *reg = map(*reg);
                *to = to_pc(*to);
            }
            Op::BoolCheck { reg, .. } | Op::Fit { reg, .. } => *reg = map(*reg),
            Op::Jump { to } => *to = to_pc(*to),
            Op::Ret { src } => {
                let src = map(*src);
                if tail {
                    out.push(Op::Ret { src });
                } else {
                    out.push(Op::Move { dst, src });
                    out.push(Op::Jump { to: end });
                }
                continue;
            }
            _ => {}
        }
        out.push(op);
    }
    out
}
