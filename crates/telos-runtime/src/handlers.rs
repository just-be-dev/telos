//! Effects, operations, implementations, `given` and one-shot continuations
//! (spec §3.3–§3.4, §6.1, §7, §10): the port of `install`, `drive`, `driveLoop`,
//! `selectClause` and `dispatch` from `src/interpreter.ts`.
//!
//! The core machine routes to this module through these hooks:
//!
//! | Hook | Called by | For |
//! | --- | --- | --- |
//! | [`effects`], [`declare`] | [`lower::load`](crate::lower) | the values of `effect`, `impl`, `machine` declarations |
//! | [`lower_member`], [`lower_with`] | [`Lowerer::expr`] | `Effect.Op`, `body with impl as alias` |
//! | [`eval`] | `Machine::eval` for [`Node::Handler`] | starting those nodes |
//! | [`resume`] | `Machine::resume` for [`Frame::Handler`] | a value reaching a handler frame |
//! | [`unwind`] | `Machine::unwind` | an expected error passing a handler frame |
//! | [`apply`], [`arity`] | `Machine::apply`, partial application | calling handler values (`Effect.Op(x)`, `impl(args)`, `resume(v)`) |
//! | [`suspended`], [`answer`] | `Machine::run`, [`Run`](crate::Run) | host requests |
//! | [`format_value`], [`trace_value`], [`trace_frame`], [`trace_state`] | printing, the collector | the module's values, frames and registers |
//!
//! # Installations are delimiters on the frame stack
//!
//! `body with impl(args)` runs the impl's setup, then pushes two frames and runs the
//! body above them:
//!
//! ```text
//! ... | Owner(I) | Prompt(I) | body frames ...
//! ```
//!
//! [`Owner`] deactivates the installation when it is popped, unwound **or dropped**
//! (a discarded continuation or a cancelled run), so cleanup runs exactly once on
//! every exit. `Prompt(I)` is the delimiter that requests to `I` capture up to. The
//! machine's handler context ([`State::ctx`], the reference's `Ctx`) is a register:
//! the chain of installations a default request (`Counter.Next`) resolves against.
//! Every frame that changes it restores it when popped or unwound.
//!
//! A request to `I` finds `I`'s nearest prompt (through [`State::prompts`], the
//! prompt positions, not a scan of every frame) and moves the frames from it to the
//! top into a one-shot [`Continuation`] with `machine.frames.split_off`. The clause
//! then runs where the prompt was, in the context outside the installation
//! (spec §6.1). An implicit clause ([`ClauseKind::Implicit`]) holds the continuation
//! and puts it back with the clause's value as the answer; an explicit clause
//! (`Op, k => ...`) binds `k` to a [`Resumption`] cell that hands the
//! continuation out once, and the clause's value is the installation's answer. A
//! continuation that is not resumed is dropped when its clause finishes, which
//! deactivates every installation inside it.
//!
//! A request with no installation reaches the host: the frames stay where they are,
//! [`State::pending`] holds the request, and the run returns
//! [`Step::Suspended`](crate::Step) with nothing on the native or Wasm stack.
//!
//! # Seams
//!
//! - **Argument patterns** of clauses are resolved and checked at load by
//!   [`patterns::lower_pattern`] and [`patterns::check_binders`], and matched by
//!   [`patterns::match_all`]; this module never matches patterns itself.
//! - **Machines** (spec §6.5) are a [`HandlerKind`] too. A machine installation is an
//!   [`Installation`] with a state cell; its setup is followed by `initial`
//!   ([`HandlerFrame::Initial`]), and [`handle`] selects a transition (state pattern,
//!   then argument patterns) instead of a clause. The clause runs like an implicit
//!   clause ([`ClauseKind::Transition`]); [`transition`] splits its value into the
//!   next state and the answer, and the cell is written only then, before the answer
//!   is delivered. A failure, defect, cancellation or dropped continuation leaves the
//!   cell as it was. The request path ([`dispatch`]), prompts, continuations, cleanup
//!   and the host boundary are shared with impls. A request to a machine from inside
//!   its own clause finds no prompt and is a defect, the reference's `busy` check.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use telos_core::{Diagnostic, Phase, Span};
use telos_ir::ast::{self, Decl, ExprKind, PatternKind, TypeKind};

use crate::builtins::{BuiltinFrame, Next};
use crate::codes;
use crate::completion::Apply as _;
use crate::completion::{Target, Wrap};
use crate::heap::{Binding, Tracer};
use crate::ir::{Node, NodeId, Stmt, StmtKind};
use crate::lower::{Global, Lowerer};
use crate::machine::{Env, Frame, Machine, Transfer, defect, trace_frame as trace_any_frame};
use crate::patterns::CtorInfo;
use crate::patterns::coverage::{self, format_pattern};
use crate::patterns::{self, Pat};
use crate::scheduler::MailboxId;
use crate::stack::Segments;
use crate::value::{Constructor, Family, Name, Value, Variant, format_value as show};

// --- declarations ---------------------------------------------------------------------

/// An `effect` declaration.
#[derive(Clone, Debug)]
pub(crate) struct EffectDef {
    host_only: bool,
    name: Name,
    /// Its operations, those of included interfaces among them (spec §5.6.5).
    ops: Box<[OpDef]>,
    /// The interfaces it includes, transitively: an installation of it answers their
    /// requests too.
    includes: Box<[Name]>,
    /// The prelude `Wait` (§9.5, provisional): its `Choose` and `Map` are built in.
    prelude_wait: bool,
}

/// One operation of an effect.
#[derive(Clone, Debug)]
struct OpDef {
    name: Name,
    arity: usize,
    /// The declared answer; `None` is `Unit`.
    answer: Option<ast::Type>,
    /// Whether the answer is a `Result`: an implicit clause's value is then wrapped in
    /// `Ok`, and its expected errors become `Err` answers.
    fallible: bool,
    /// Whether the success payload (§8.3.1: aliases expanded, under at most one
    /// `Result`, then at most one `Option`) is `Unit`: a machine transition then
    /// returns the next state alone, whatever the state's shape (spec §6.5).
    unit_payload: bool,
    /// The layers of the answer around a `Unit` payload: a `Unit` transition answers
    /// `()` with them added (`Ok(())`, `Some(())`, `Ok(Some(()))`).
    unit_wrap: Option<Wrap>,
    /// Whether `T` of `Result<T, E>`, else the answer, is itself a `Result` or `Option`.
    wrapper_payload: bool,
}

/// The program's transparent aliases (`type Name<T> = …`, spec §2.3), by name.
type Aliases<'a> = HashMap<&'a str, &'a ast::TypeDecl>;

fn aliases(program: &ast::Program) -> Aliases<'_> {
    program
        .decls
        .iter()
        .filter_map(|d| match d {
            Decl::Type(t) if matches!(t.body, ast::TypeBody::Alias(_)) => {
                Some((t.name.name.as_str(), t))
            }
            _ => None,
        })
        .collect()
}

/// `ty` with the aliases at its head expanded and their parameters substituted. A
/// cycle, which the checker rejects, stops after a bounded number of steps.
fn expand(ty: &ast::Type, aliases: &Aliases<'_>) -> ast::Type {
    let mut ty = ty.clone();
    for _ in 0..64 {
        let TypeKind::Name { name, args } = &ty.kind else { break };
        let Some(decl) = aliases.get(name.as_str()) else { break };
        let ast::TypeBody::Alias(body) = &decl.body else { break };
        if decl.params.len() != args.len() {
            break;
        }
        let params: HashMap<&str, &ast::Type> =
            decl.params.iter().map(|p| p.as_str()).zip(args).collect();
        ty = substitute(body, &params);
    }
    ty
}

/// `ty` with the alias parameters in `params` replaced by their arguments.
fn substitute(ty: &ast::Type, params: &HashMap<&str, &ast::Type>) -> ast::Type {
    let kind = match &ty.kind {
        TypeKind::Name { name, args } if args.is_empty() => match params.get(name.as_str()) {
            Some(arg) => return (*arg).clone(),
            None => ty.kind.clone(),
        },
        TypeKind::Name { name, args } => TypeKind::Name {
            name: name.clone(),
            args: args.iter().map(|a| substitute(a, params)).collect(),
        },
        TypeKind::Tuple(items) => {
            TypeKind::Tuple(items.iter().map(|a| substitute(a, params)).collect())
        }
        TypeKind::Union(items) => {
            TypeKind::Union(items.iter().map(|a| substitute(a, params)).collect())
        }
        other => other.clone(),
    };
    ast::Type { kind, span: ty.span }
}

/// `Name<args>` for a built-in layer `name` (`Result`, `Option`; `T?` is `Option<T>`).
fn layer<'t>(ty: &'t ast::Type, layer: &str) -> Option<&'t [ast::Type]> {
    match &ty.kind {
        TypeKind::Name { name, args } if name.as_str() == layer && !args.is_empty() => Some(args),
        _ => None,
    }
}

impl OpDef {
    /// The operation `c` with its answer's shape (`answerShape`), aliases expanded.
    fn new(c: &ast::OpCase, aliases: &Aliases<'_>) -> Self {
        let answer = c.answer.as_ref().map(|t| expand(t, aliases));
        let result = answer.as_ref().and_then(|t| layer(t, "Result"));
        // `T` of `Result<T, E>`, else the answer; `None` is `Unit`.
        let payload = match (result, &answer) {
            (Some(args), _) => Some(expand(&args[0], aliases)),
            (None, answer) => answer.clone(),
        };
        let wrapper_payload =
            payload.as_ref().is_some_and(|t| layer(t, "Result").or(layer(t, "Option")).is_some());
        // §8.3.1: then at most one `Option`.
        let option = payload.as_ref().and_then(|t| layer(t, "Option"));
        let absent = option.is_some();
        let payload = match option {
            Some(args) => Some(expand(&args[0], aliases)),
            None => payload,
        };
        let unit_payload = payload.as_ref().is_none_or(|t| match &t.kind {
            TypeKind::Name { name, args } => name.as_str() == "Unit" && args.is_empty(),
            TypeKind::Tuple(items) => items.is_empty(),
            _ => false,
        });
        let unit_wrap = match (result.is_some(), absent) {
            (true, true) => Some(Wrap::OkSome),
            (true, false) => Some(Wrap::Ok),
            (false, true) => Some(Wrap::Some),
            (false, false) => None,
        };
        Self {
            name: c.name.as_str().into(),
            arity: c.params.len(),
            answer: c.answer.clone(),
            fallible: result.is_some(),
            unit_payload,
            unit_wrap,
            wrapper_payload,
        }
    }
}

impl EffectDef {
    fn new(decl: &ast::EffectDecl, includes: Box<[Name]>, aliases: &Aliases<'_>) -> Self {
        let ops = decl.cases.iter().map(|c| OpDef::new(c, aliases)).collect();
        Self {
            name: decl.name.as_str().into(),
            ops,
            includes,
            host_only: false,
            prelude_wait: false,
        }
    }

    /// Whether an installation of this effect answers requests of `effect`.
    fn provides(&self, effect: &str) -> bool {
        &*self.name == effect || self.includes.iter().any(|e| &**e == effect)
    }

    fn op(&self, name: &str) -> Option<usize> {
        self.ops.iter().position(|o| &*o.name == name)
    }
}

/// An `impl` or `machine` declaration.
#[derive(Debug)]
pub(crate) struct HandlerDef {
    name: Name,
    effect: Rc<EffectDef>,
    params: Box<[Name]>,
    /// A block of the setup statements ending in [`HandlerNode::Installed`].
    setup: NodeId,
    kind: HandlerKind,
    /// Whether the checker decided completions (§8.3.2): answers are then wrapped
    /// only where it recorded an insertion, never by looking at a value.
    elaborated: bool,
    canonical: bool,
}

/// What selects the response to a request.
#[derive(Debug)]
enum HandlerKind {
    /// Operation clauses, tried in source order, and the completion clause.
    Impl { clauses: Box<[ClauseDef]>, completion: Option<CompletionDef> },
    /// A machine's transitions (spec §6.5).
    Machine(MachineDef),
}

/// A machine: its private state and its transitions, groups already expanded.
#[derive(Debug)]
struct MachineDef {
    /// The state constructors of `state = | A | B(x: T)` with their field counts, or
    /// `None` for `state = T`.
    states: Option<Box<[(Name, usize)]>>,
    /// The family of the state constructors, private to this machine.
    family: Family,
    /// The `initial` expression, evaluated in the setup scope plus the states.
    initial: NodeId,
    /// Where a wrong initial value is reported.
    initial_at: Span,
    transitions: Box<[TransitionDef]>,
}

/// `State, Op(patterns) => body`.
#[derive(Debug)]
struct TransitionDef {
    op: usize,
    state: Pat,
    patterns: Box<[Pat]>,
    body: NodeId,
    /// The body, where a malformed transition value is reported.
    at: Span,
}

impl MachineDef {
    fn is_state(&self, value: &Value) -> bool {
        self.states.is_none() || matches!(value, Value::Variant(v) if *v.family() == self.family)
    }

    /// The scope `initial` and the clauses see: `env` plus the state constructors.
    fn state_scope(&self, m: &mut Machine, env: Env) -> Env {
        let Some(states) = &self.states else { return env };
        let bindings = states
            .iter()
            .map(|(tag, arity)| {
                let value = if *arity == 0 {
                    Value::Variant(Rc::new(Variant::new(
                        self.family.clone(),
                        tag.clone(),
                        Vec::new(),
                    )))
                } else {
                    Value::Constructor(Rc::new(Constructor {
                        family: self.family.clone(),
                        tag: tag.clone(),
                        arity: *arity,
                    }))
                };
                Binding { name: tag.clone(), value, mutable: false }
            })
            .collect();
        Some(m.heap.alloc(env, bindings))
    }
}

/// `Op(patterns), k => body`.
#[derive(Debug)]
struct ClauseDef {
    op: usize,
    patterns: Box<[Pat]>,
    resume: Option<Name>,
    body: NodeId,
}

/// `return(pattern) => body` (provisional syntax for spec §13.1's completion rule):
/// maps the handled expression's value to the installation's answer.
#[derive(Debug)]
struct CompletionDef {
    pattern: Pat,
    body: NodeId,
    /// The clause, where a value its pattern does not match is reported.
    at: Span,
}

impl HandlerDef {
    fn describe(&self) -> String {
        match self.kind {
            HandlerKind::Impl { .. } => format!("impl {}", self.name),
            HandlerKind::Machine(_) => format!("machine {}", self.name),
        }
    }
}

// --- runtime objects ---------------------------------------------------------------------

/// One installation of a handler: a fresh identity with its own setup scope.
#[derive(Debug)]
pub(crate) struct Installation {
    def: Rc<HandlerDef>,
    /// The setup scope; clauses run in a child of it.
    env: Env,
    /// The handler context outside the installation, where its clauses run.
    outer: Ctx,
    active: Cell<bool>,
    /// A machine's state cell: read when a request arrives, written only when the
    /// selected clause completes normally. `None` for an impl.
    state: Option<RefCell<Value>>,
    /// An actor's forwarding capability (§9.4): requests go to the owner's mailbox.
    forward: Option<MailboxId>,
}

/// What runs inside a new installation: the body of `given` `node`, or an actor's
/// service loop (§9.4).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Body {
    With(NodeId),
    Actor(crate::actors::Service),
}

impl Drop for Installation {
    fn drop(&mut self) {
        drop_ctx(self.outer.take());
    }
}

/// The handler context: installations active at an execution site, innermost first.
/// `None` is the root: a default request with no installation goes to the host.
pub(crate) type Ctx = Option<Rc<CtxLink>>;

type RecursiveTarget = Rc<OnceCell<Weak<Installation>>>;

/// One installation in a [`Ctx`].
#[derive(Debug)]
pub(crate) struct CtxLink {
    // A recursive prerequisite is installed before its enclosing canonical
    // binding. The owner frame keeps that binding alive. A weak edge avoids
    // retaining the installation through its own outer context.
    recursive: Option<(Name, RecursiveTarget)>,
    /// Absent for host evidence and recursive prerequisites.
    inst: Option<Rc<Installation>>,
    /// For an elaborated rebinding (spec §5.6.1): the one effect it answers.
    only: Option<Name>,
    parent: Ctx,
}

impl Drop for CtxLink {
    fn drop(&mut self) {
        let mut work = Vec::new();
        take_ctx_children(self, &mut work);
        drain_ctx(work);
    }
}

fn take_ctx_children(link: &mut CtxLink, work: &mut Vec<Rc<CtxLink>>) {
    work.extend(link.parent.take());
    if let Some(inst) = link.inst.as_mut().and_then(Rc::get_mut) {
        work.extend(inst.outer.take());
    }
}

/// Drop contexts without recursion: a context can be as deep as the recursion that
/// installed it, and installations point at their outer contexts.
fn drain_ctx(mut work: Vec<Rc<CtxLink>>) {
    while let Some(rc) = work.pop() {
        if let Ok(mut link) = Rc::try_unwrap(rc) {
            take_ctx_children(&mut link, &mut work);
        }
    }
}

fn drop_ctx(ctx: Ctx) {
    drain_ctx(ctx.into_iter().collect());
}

impl CtxLink {
    fn installation(&self) -> Option<Rc<Installation>> {
        match &self.recursive {
            Some((_, target)) => target.get()?.upgrade(),
            None => self.inst.clone(),
        }
    }
}

fn resolve_default(ctx: &Ctx, effect: &str) -> Option<Rc<Installation>> {
    resolve_link(ctx, effect)?.installation()
}

fn capture_evidence(ctx: &Ctx, effect: &str) -> Option<Repr> {
    let link = resolve_link(ctx, effect)?;
    if let Some((_, target)) = &link.recursive {
        Some(Repr::Deferred(Rc::clone(target)))
    } else {
        link.installation().map(Repr::Installation)
    }
}

fn resolve_link<'a>(mut ctx: &'a Ctx, effect: &str) -> Option<&'a Rc<CtxLink>> {
    while let Some(link) = ctx {
        let offered = match &link.only {
            Some(only) => **only == *effect,
            None => link.inst.as_ref().is_some_and(|i| i.def.effect.provides(effect)),
        };
        if offered {
            return Some(link);
        }
        ctx = &link.parent;
    }
    None
}

/// The rest of a computation up to (and including) an installation's prompt: frames
/// moved off the stack, the prompt positions among them, and the handler context and
/// `capture` flag of the request that captured it. Moving it is the right to resume.
#[derive(Debug, Default)]
pub(crate) struct Continuation {
    frames: Segments,
    prompts: Vec<usize>,
    ctx: Ctx,
    capture: bool,
}

thread_local! {
    /// Continuations being dropped, so that nested ones are freed by one loop.
    static DROPPING: RefCell<Option<Vec<Segments>>> = const { RefCell::new(None) };
}

impl Drop for Continuation {
    /// Continuations nest (a clause frame holds one, and is itself captured by an
    /// outer request) as deeply as a program recurses, so dropping one must not
    /// recurse: the first drop on the stack drains a queue the nested ones join.
    fn drop(&mut self) {
        let frames = std::mem::take(&mut self.frames);
        if frames.is_empty() {
            return;
        }
        let queued = DROPPING.with(|d| match d.borrow_mut().as_mut() {
            Some(queue) => {
                queue.push(frames);
                None
            }
            None => Some(frames),
        });
        let Some(frames) = queued else { return };
        DROPPING.with(|d| *d.borrow_mut() = Some(Vec::new()));
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                DROPPING.with(|d| *d.borrow_mut() = None);
            }
        }
        let _reset = Reset;
        drop(frames);
        while let Some(next) = DROPPING.with(|d| d.borrow_mut().as_mut().and_then(Vec::pop)) {
            drop(next);
        }
    }
}

/// The one-shot right to resume an explicit clause's continuation (spec §7).
#[derive(Debug)]
pub(crate) struct Resumption {
    state: RefCell<ResumeState>,
}

#[derive(Debug)]
enum ResumeState {
    Live(Continuation),
    Resumed,
    /// The clause finished without resuming; the continuation was dropped.
    Discarded,
}

impl Resumption {
    /// The clause finished: take the continuation if it was not resumed. The caller
    /// discards it, with [`discard`] when it has cleanup to run.
    fn take(&self) -> Option<Continuation> {
        let mut state = self.state.borrow_mut();
        if !matches!(*state, ResumeState::Live(_)) {
            return None;
        }
        match std::mem::replace(&mut *state, ResumeState::Discarded) {
            ResumeState::Live(k) => Some(k),
            _ => None,
        }
    }
}

/// Whether discarding `k` must run code: it holds a `bracket` scope or a running
/// release, possibly in a continuation nested in it.
fn has_cleanup(k: &Continuation) -> bool {
    any_frame(
        std::iter::once(&k.frames),
        |f| matches!(f, Frame::Builtin(b) if matches!(**b, BuiltinFrame::Bracket { .. } | BuiltinFrame::Release { .. })),
    )
}

/// Whether a release is running, on the stack or in a continuation a clause on the
/// stack holds: cancellation is then masked until it completes.
pub(crate) fn releasing(m: &Machine) -> bool {
    let is_release =
        |f: &Frame| matches!(f, Frame::Builtin(b) if matches!(**b, BuiltinFrame::Release { .. }));
    if m.frames.iter().any(is_release) {
        return true;
    }
    let nested = m.frames.iter().filter_map(|f| match f {
        Frame::Handler(HandlerFrame::Clause(c)) => match &c.kind {
            ClauseKind::Implicit(k) | ClauseKind::Transition { k, .. } => Some(&k.frames),
            ClauseKind::Explicit { .. } => None,
        },
        _ => None,
    });
    any_frame(nested, is_release)
}

/// Whether a frame in `roots`, or in a continuation an implicit clause frame among
/// them holds, satisfies `test`.
fn any_frame<'a>(roots: impl Iterator<Item = &'a Segments>, test: impl Fn(&Frame) -> bool) -> bool {
    let mut work: Vec<&Segments> = roots.collect();
    while let Some(segments) = work.pop() {
        for frame in segments.iter().flatten() {
            if test(frame) {
                return true;
            }
            if let Frame::Handler(HandlerFrame::Clause(c)) = frame
                && let ClauseKind::Implicit(k) | ClauseKind::Transition { k, .. } = &c.kind
            {
                work.push(&k.frames);
            }
        }
    }
    false
}

/// Discard `k` running its cleanup (§7, spec 10b `discard r -> done`): put it back on
/// the stack above a marker and unwind it to the marker, which continues with `next`.
pub(crate) fn discard(m: &mut Machine, k: Continuation, next: Next) {
    m.push(Frame::Builtin(Box::new(BuiltinFrame::Unwound { next })));
    reinstate(m, k);
    m.transfer(Transfer::Discard);
}

/// Cancel the pending host request (§10, "Cancel"). `true`: the run now unwinds,
/// running its cleanup. `false`: a release is running, so the cancellation waits for
/// it (masking) and the request stays pending.
pub(crate) fn cancel(m: &mut Machine) -> bool {
    if releasing(m) {
        m.cancel_requested = true;
        return false;
    }
    m.handlers.pending = None;
    m.transfer(Transfer::Cancel);
    true
}

/// End the run at its pending request with the defect `d`, unwinding its cleanup.
pub(crate) fn fail(m: &mut Machine, d: Diagnostic) {
    m.handlers.pending = None;
    m.transfer(Transfer::Defect(Box::new(d)));
}

/// A configured implementation, `counting_from(10)`: inert until installed.
#[derive(Debug)]
pub(crate) struct Config {
    def: Rc<HandlerDef>,
    args: Box<[Value]>,
}

/// An operation with parameters before application, `Random.Int` or `rng.Int`.
#[derive(Debug)]
pub(crate) struct OpRef {
    effect: Rc<EffectDef>,
    op: usize,
    /// The installation an explicit receiver selected; `None` resolves at invocation.
    target: Option<Rc<Installation>>,
    /// Under `Effect<F>`: applying it builds a [`Described`] instead of dispatching.
    construct: bool,
}

/// `Effect<F>.Op(args)`: an `Effect<F, A>` request description (spec §5.9).
/// It holds the evaluated arguments and no installation; `Effect.perform` performs it
/// under the evidence current at the invocation, as often as it is invoked.
#[derive(Debug)]
pub(crate) struct Described {
    effect: Rc<EffectDef>,
    op: usize,
    args: Box<[Value]>,
}

/// A value owned by this module.
#[derive(Clone, Debug)]
pub struct HandlerValue(Repr);

#[derive(Clone, Debug)]
enum Repr {
    /// `Counter`.
    Effect(Rc<EffectDef>),
    /// `counting_from`.
    Handler(Rc<HandlerDef>),
    /// `counting_from(10)`.
    Config(Rc<Config>),
    /// The reference `as name` binds.
    Installation(Rc<Installation>),
    /// A prerequisite captured before the enclosing binding exists.
    Deferred(RecursiveTarget),
    /// `Random.Int`.
    Op(Rc<OpRef>),
    /// `resume` in an explicit clause.
    Resume(Rc<Resumption>),
    /// `Effect<Random>.Int(1, 6)`.
    Described(Rc<Described>),
}

fn resolve_deferred(v: Value) -> Result<Value, Diagnostic> {
    if let Value::Handler(HandlerValue(Repr::Deferred(link))) = v {
        let inst = link.get().and_then(Weak::upgrade).ok_or_else(|| {
            defect(codes::INACTIVE_INSTALLATION, "Recursive evidence is no longer active", None)
        })?;
        return Ok(handler_value(Repr::Installation(inst)));
    }
    Ok(v)
}

fn handler_value(repr: Repr) -> Value {
    Value::Handler(HandlerValue(repr))
}

// --- nodes, frames and registers --------------------------------------------------------

/// A lowered handler construct.
#[derive(Debug)]
pub(crate) enum HandlerNode {
    /// `object.name`; on `Effect<F>` it builds a request description.
    Member {
        object: NodeId,
        name: Name,
        construct: bool,
    },
    /// `body with implementation as alias`; `only` restricts an elaborated rebinding
    /// of a live reference to one effect (spec §5.6.1).
    With {
        body: NodeId,
        implementation: NodeId,
        alias: Option<Name>,
        only: Option<Name>,
    },
    /// The installation currently answering requests of `effect`, or unit: evidence
    /// the checker captures to route a request past a nearer installation (§5.6.1).
    Evidence {
        effect: Name,
    },
    Incoming {
        effect: Rc<EffectDef>,
        slot: Name,
    },
    /// The tail of an impl's setup block: install with the setup scope.
    Installed,
}

impl HandlerNode {
    /// The nodes this construct evaluates, for the fast path's analyses.
    pub(crate) fn children(&self, out: &mut Vec<NodeId>) {
        match self {
            Self::Member { object, .. } => out.push(*object),
            Self::With { body, implementation, .. } => out.extend([*body, *implementation]),
            Self::Evidence { .. } | Self::Incoming { .. } | Self::Installed => {}
        }
    }
}

/// A frame owned by this module.
#[derive(Debug)]
pub(crate) enum HandlerFrame {
    /// The object of member `node`.
    Member { node: NodeId },
    /// The implementation of `given` `node`, in the caller's `env`.
    Operand { node: NodeId, env: Env },
    /// The setup of `def` for `given` `node` is running; [`HandlerNode::Installed`]
    /// pops this frame.
    Setup { body: Body, env: Env, def: Rc<HandlerDef> },
    /// A machine's `initial` for `given` `node` is running in `env` (the setup scope
    /// and the states); the body runs in `caller`.
    Initial { body: Body, caller: Env, def: Rc<HandlerDef>, env: Env },
    /// `body given live_reference`: restore `ctx` after the body.
    Rebind { ctx: Ctx },
    /// The installation's lifetime.
    Owner(Owner),
    /// The delimiter of `inst`. `ctx` and `capture` say how its value continues:
    /// outside the `given`, or at the `resume(v)` call that reinstated it.
    Prompt { inst: Rc<Installation>, ctx: Ctx, capture: bool },
    /// A clause of `inst` is running.
    Clause(Box<ClauseFrame>),
    /// The completion clause of an installation is running in the context outside
    /// it; its value continues as the prompt's would have (`capture`).
    Completion { capture: bool },
}

/// Deactivates its installation when popped, unwound or dropped.
#[derive(Debug)]
pub(crate) struct Owner(Rc<Installation>);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.active.set(false);
    }
}

#[derive(Debug)]
pub(crate) struct ClauseFrame {
    inst: Rc<Installation>,
    op: usize,
    /// Where the request was made.
    site: Option<Span>,
    kind: ClauseKind,
}

#[derive(Debug)]
enum ClauseKind {
    /// The clause's value answers the request: resume `k` with it.
    Implicit(Continuation),
    /// The clause's value is the installation's: deliver it as the prompt would have.
    Explicit { cell: Rc<Resumption>, ctx: Ctx, capture: bool },
    /// A machine transition: the clause's value is split into the next state, written
    /// to the cell, and the answer `k` resumes with. `at` is the clause body.
    Transition { k: Continuation, at: Span },
}

/// This module's registers in the machine.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The handler context of the running code.
    pub(crate) ctx: Ctx,
    /// The positions of `Prompt` frames on the stack, ascending.
    prompts: Vec<usize>,
    /// The host request the run is suspended on.
    pending: Option<Pending>,
}

#[derive(Debug)]
struct Pending {
    effect: Rc<EffectDef>,
    op: usize,
    args: Vec<Value>,
    capture: bool,
}

/// An operation that reached the host (spec §10: "Suspend").
#[derive(Clone, Debug)]
pub struct HostRequest {
    /// The effect, e.g. `Approval`.
    pub effect: Name,
    /// The operation, e.g. `Wait`.
    pub op: Name,
    /// The arguments.
    pub args: Vec<Value>,
}

// --- loading ----------------------------------------------------------------------------

fn load_error(code: telos_core::Code, message: String, span: Span) -> Diagnostic {
    Diagnostic::error(Phase::Runtime, code, message).with_span(span)
}

/// The effects a program declares, inline machine effects included, by name.
#[derive(Clone, Default)]
pub(crate) struct Effects(HashMap<Name, Rc<EffectDef>>);

impl Effects {
    pub(crate) fn get(&self, name: &str) -> Option<Rc<EffectDef>> {
        self.0.get(name).cloned()
    }

    /// The request-pattern constructors of the effects declared in `program`, in
    /// declaration order: `Effect.Op`, of the family `Effect/F` (spec §5.9.1), so a
    /// `match` on a description covers it by naming every operation.
    pub(crate) fn request_constructors(&self, program: &ast::Program) -> Vec<(Name, CtorInfo)> {
        let mut out = Vec::new();
        for decl in &program.decls {
            let (Decl::Effect(e) | Decl::Machine(ast::MachineDecl { inline_effect: Some(e), .. })) =
                decl
            else {
                continue;
            };
            let Some(def) = self.0.get(e.name.as_str()) else { continue };
            let family = Family::Named(format!("Effect/{}", def.name).into());
            for op in &def.ops {
                let info = CtorInfo { family: family.clone(), arity: op.arity, union: false };
                out.push((format!("{}.{}", def.name, op.name).into(), info));
            }
        }
        out
    }
}

/// Collect the program's effects; declarations are mutually visible.
pub(crate) fn effects(program: &ast::Program) -> Effects {
    let direct: HashMap<&str, Vec<&str>> = program
        .decls
        .iter()
        .filter_map(|d| match d {
            Decl::Effect(e) => {
                Some((e.name.as_str(), e.includes.iter().map(|i| i.name.as_str()).collect()))
            }
            _ => None,
        })
        .collect();
    let aliases = aliases(program);
    let mut effects = HashMap::new();
    for decl in &program.decls {
        match decl {
            Decl::Effect(e) | Decl::Machine(ast::MachineDecl { inline_effect: Some(e), .. }) => {
                // The transitive inclusions (the checker rejects a cycle).
                let mut includes: Vec<Name> = Vec::new();
                let mut work: Vec<&str> = direct.get(e.name.as_str()).cloned().unwrap_or_default();
                while let Some(next) = work.pop() {
                    if next == e.name.as_str() || includes.iter().any(|n| &**n == next) {
                        continue;
                    }
                    includes.push(next.into());
                    work.extend(direct.get(next).into_iter().flatten());
                }
                let def = EffectDef::new(e, includes.into(), &aliases);
                effects.insert(Name::from(e.name.as_str()), Rc::new(def));
            }
            _ => {}
        }
    }
    // The provisional prelude `Wait` (§9.5), unless the program declares the name.
    if !program.decls.iter().any(|d| d.name().as_str() == "Wait") {
        let mut def = EffectDef::new(telos_ir::prelude::wait(), Box::default(), &Aliases::new());
        let mut ops = def.ops.into_vec();
        for (name, arity) in [("Choose", 1), ("Map", 2)] {
            ops.push(OpDef {
                name: name.into(),
                arity,
                answer: None,
                fallible: false,
                unit_payload: false,
                unit_wrap: None,
                wrapper_payload: false,
            });
        }
        def.ops = ops.into_boxed_slice();
        def.prelude_wait = true;
        effects.insert(Name::from("Wait"), Rc::new(def));
    }
    Effects(effects)
}

/// The prelude globals the program's effects add: `Wait` unless declared.
pub(crate) fn prelude_globals(effects: &Effects) -> Vec<(Name, Global)> {
    effects
        .0
        .values()
        .filter(|d| d.prelude_wait)
        .map(|d| (d.name.clone(), Global::Value(handler_value(Repr::Effect(Rc::clone(d))))))
        .collect()
}

/// A node of a `Wait` request tree (§9.5.1).
pub(crate) enum WaitNode {
    /// `Wait.Choose(requests)`.
    Choose(Value),
    /// `Wait.Map(request, transform)`.
    Map(Value, Value),
    /// A primitive request the host answers.
    Leaf(HostRequest),
}

/// The `Wait` node `request` describes, if it is a description of the prelude `Wait`.
pub(crate) fn wait_node(request: &Value) -> Option<WaitNode> {
    let Value::Handler(HandlerValue(Repr::Described(d))) = request else { return None };
    if !d.effect.prelude_wait {
        return None;
    }
    let op = &d.effect.ops[d.op];
    Some(match (&*op.name, &d.args[..]) {
        ("Choose", [list]) => WaitNode::Choose(list.clone()),
        ("Map", [r, f]) => WaitNode::Map(r.clone(), f.clone()),
        _ => WaitNode::Leaf(HostRequest {
            effect: d.effect.name.clone(),
            op: op.name.clone(),
            args: d.args.to_vec(),
        }),
    })
}

/// Whether the handler context installs an implementation of the prelude `Wait`.
pub(crate) fn wait_installed(m: &Machine) -> bool {
    resolve_default(&m.handlers.ctx, "Wait").is_some()
}

/// Check a host answer to the described primitive `request`.
pub(crate) fn check_described_answer(request: &Value, value: &Value) -> Result<(), Diagnostic> {
    let Value::Handler(HandlerValue(Repr::Described(d))) = request else {
        return Err(host_error("Internal error: not a request description"));
    };
    let decl = &d.effect.ops[d.op];
    let what = format!("answer to {}.{}", d.effect.name, decl.name);
    if value.may_hold_env() {
        return Err(host_error(format!("Expected a data value for {what}, got {}", show(value))));
    }
    check_type(decl.answer.as_ref(), value, &what)
}

/// The globals of an `effect`, `impl` or `machine` declaration, checked when the
/// program loads in declaration order (as the reference's `buildGlobals`).
pub(crate) fn declare(
    lw: &mut Lowerer,
    decl: &Decl,
    effects: &Effects,
) -> Result<Vec<(Name, Global)>, Diagnostic> {
    let effect_global = |name: &str| {
        let effect = Rc::clone(&effects.0[name]);
        (Name::from(name), Global::Value(handler_value(Repr::Effect(effect))))
    };
    Ok(match decl {
        Decl::Effect(e) => vec![effect_global(e.name.as_str())],
        Decl::Machine(d) => {
            let mut out = Vec::new();
            if let Some(e) = &d.inline_effect {
                out.push(effect_global(e.name.as_str()));
            }
            let def = machine_def(lw, d, &effects.0)?;
            out.push((d.name.as_str().into(), Global::Value(handler_value(Repr::Handler(def)))));
            out
        }
        Decl::Impl(d) => {
            let def = impl_def(lw, d, &effects.0)?;
            vec![(d.name.as_str().into(), Global::Value(handler_value(Repr::Handler(def))))]
        }
        Decl::Fn(_) | Decl::Error(_) | Decl::ErrorSet(_) | Decl::Type(_) => Vec::new(),
    })
}

fn impl_def(
    lw: &mut Lowerer,
    d: &ast::ImplDecl,
    effects: &HashMap<Name, Rc<EffectDef>>,
) -> Result<Rc<HandlerDef>, Diagnostic> {
    let Some(effect) = effects.get(d.effect.as_str()) else {
        return Err(load_error(
            codes::UNKNOWN_EFFECT,
            format!("impl {} is for unknown effect {}", d.name.as_str(), d.effect.as_str()),
            d.span,
        ));
    };
    let mut clauses = Vec::with_capacity(d.clauses.len());
    for clause in &d.clauses {
        let Some(op) = effect.op(clause.op.as_str()) else {
            return Err(load_error(
                codes::UNKNOWN_OPERATION,
                format!("{} has no operation {}", effect.name, clause.op.as_str()),
                clause.span,
            ));
        };
        if clause.patterns.len() != effect.ops[op].arity {
            return Err(load_error(
                codes::ARITY_MISMATCH,
                format!(
                    "Clause {} has {} patterns but {}.{} takes {} arguments",
                    clause.op.as_str(),
                    clause.patterns.len(),
                    effect.name,
                    clause.op.as_str(),
                    effect.ops[op].arity
                ),
                clause.span,
            ));
        }
        let patterns = clause
            .patterns
            .iter()
            .map(|p| patterns::lower_pattern(lw, p))
            .collect::<Result<Box<[Pat]>, _>>()?;
        let names =
            patterns::check_binders(&clause.patterns.iter().collect::<Vec<_>>(), clause.span)?;
        if let Some(k) = &clause.resume
            && names.contains(&k.name)
        {
            return Err(load_error(
                codes::PATTERN,
                format!("{} is bound twice in one pattern; use a different name", k.name),
                k.span,
            ));
        }
        let body = lw.tail_expr(&clause.body, Target::Value);
        lw.take_error()?;
        clauses.push(ClauseDef {
            op,
            patterns,
            resume: clause.resume.as_ref().map(|r| r.as_str().into()),
            body,
        });
    }
    let completion = match &d.completion {
        Some(c) => {
            let pattern = patterns::lower_pattern(lw, &c.pattern)?;
            patterns::check_binders(&[&c.pattern], c.span)?;
            patterns::check_irrefutable(lw, &c.pattern, &format!("impl {}", d.name.as_str()))?;
            let body = lw.expr(&c.body);
            lw.take_error()?;
            Some(CompletionDef { pattern, body, at: c.span })
        }
        None => None,
    };
    let setup = setup_block(lw, &d.init, d.span);
    Ok(Rc::new(HandlerDef {
        name: d.name.as_str().into(),
        effect: Rc::clone(effect),
        params: d.params.iter().map(|p| Name::from(p.name.as_str())).collect(),
        setup,
        kind: HandlerKind::Impl { clauses: clauses.into(), completion },
        canonical: d.kind == ast::ImplKind::Canonical,
        elaborated: lw.is_elaborated(),
    }))
}

/// `machine name(params) for Effect { ... }`: checked as the reference's
/// `checkMachine` does, then lowered with the state constructors visible to the
/// patterns and `match`es in its setup, `initial` and clause bodies.
fn machine_def(
    lw: &mut Lowerer,
    d: &ast::MachineDecl,
    effects: &HashMap<Name, Rc<EffectDef>>,
) -> Result<Rc<HandlerDef>, Diagnostic> {
    let name = d.name.as_str();
    let Some(effect) = effects.get(d.effect.as_str()) else {
        return Err(load_error(
            codes::UNKNOWN_EFFECT,
            format!("machine {name} is for unknown effect {}", d.effect.as_str()),
            d.span,
        ));
    };
    let family = Family::Named(format!("machine {name}").into());
    let states: Option<Box<[(Name, usize)]>> = match &d.state {
        ast::MachineState::Cases(cases) => {
            Some(cases.iter().map(|c| (Name::from(c.name.as_str()), c.fields.len())).collect())
        }
        ast::MachineState::Type(_) => None,
    };
    let extra = states
        .iter()
        .flatten()
        .map(|(tag, arity)| {
            (tag.clone(), CtorInfo { family: family.clone(), arity: *arity, union: false })
        })
        .collect();
    lw.with_constructors(extra, |lw| {
        let checked = check_machine(lw, d, effect, states.as_deref())?;
        let setup = setup_block(lw, &d.init, d.span);
        let initial = lw.expr(&d.initial);
        let transitions = d
            .clauses
            .iter()
            .zip(checked)
            .map(|(clause, (op, state, patterns))| TransitionDef {
                op,
                state,
                patterns,
                // The checker records a reply completion at the clause body itself
                // (`completion`): the body's value is one (next state, reply) pair, so
                // its blocks and arms are not separate reply tails.
                body: lw.completed(&clause.body, Target::Reply),
                at: clause.body.anchor(),
            })
            .collect();
        lw.take_error()?;
        Ok(Rc::new(HandlerDef {
            name: name.into(),
            effect: Rc::clone(effect),
            params: d.params.iter().map(|p| Name::from(p.name.as_str())).collect(),
            setup,
            kind: HandlerKind::Machine(MachineDef {
                states,
                family,
                initial,
                initial_at: d.initial.anchor(),
                transitions,
            }),
            canonical: false,
            elaborated: lw.is_elaborated(),
        }))
    })
}

/// How diagnostics name a clause: a grouped clause names its group's head.
fn describe_clause(clause: &ast::MachineClause) -> String {
    match clause.group {
        Some(_) => format!(
            "{} clause in the group {} {{…}}",
            clause.op.as_str(),
            format_pattern(&clause.state)
        ),
        None => format!("{} clause", clause.op.as_str()),
    }
}

/// The top-level alternatives of a state pattern, under any alias.
fn top_alternatives<'a>(p: &'a ast::Pattern, out: &mut Vec<&'a ast::Pattern>) {
    match &p.kind {
        PatternKind::Alias { pattern, .. } => top_alternatives(pattern, out),
        PatternKind::Or(alts) => alts.iter().for_each(|a| top_alternatives(a, out)),
        _ => out.push(p),
    }
}

/// A checked clause: its operation's index, its state pattern, its argument patterns.
type CheckedClause = (usize, Pat, Box<[Pat]>);

/// The reference's `checkMachine`: clauses name real operations and states, bind each
/// name once, and per operation the rows (state, arguments...) pass the usefulness
/// and exhaustiveness checks of §2.3.4. Returns each clause's operation and patterns.
fn check_machine(
    lw: &Lowerer,
    d: &ast::MachineDecl,
    effect: &EffectDef,
    states: Option<&[(Name, usize)]>,
) -> Result<Vec<CheckedClause>, Diagnostic> {
    let name = d.name.as_str();
    let mut out = Vec::with_capacity(d.clauses.len());
    for clause in &d.clauses {
        let op_name = clause.op.as_str();
        let Some(op) = effect.op(op_name) else {
            return Err(load_error(
                codes::UNKNOWN_OPERATION,
                format!("{} has no operation {op_name}", effect.name),
                clause.span,
            ));
        };
        let arity = effect.ops[op].arity;
        if clause.patterns.len() != arity {
            return Err(load_error(
                codes::ARITY_MISMATCH,
                format!(
                    "Clause {op_name} has {} patterns but {}.{op_name} takes {arity} arguments",
                    clause.patterns.len(),
                    effect.name
                ),
                clause.span,
            ));
        }
        let state = patterns::lower_pattern(lw, &clause.state)?;
        let args = clause
            .patterns
            .iter()
            .map(|p| patterns::lower_pattern(lw, p))
            .collect::<Result<Box<[Pat]>, _>>()?;
        if let Some(states) = states {
            let mut alts = Vec::new();
            top_alternatives(&clause.state, &mut alts);
            for p in alts {
                match &p.kind {
                    PatternKind::Wild | PatternKind::Bind(_) => {}
                    PatternKind::Ctor { name: ctor, .. } => {
                        if !states.iter().any(|(tag, _)| **tag == *ctor.name) {
                            return Err(load_error(
                                codes::PATTERN,
                                format!("{} is not a state of machine {name}", ctor.name),
                                clause.span,
                            ));
                        }
                    }
                    _ => {
                        return Err(load_error(
                            codes::PATTERN,
                            format!("machine {name}: a state pattern names a state or is _"),
                            clause.span,
                        ));
                    }
                }
            }
        }
        let mut all = vec![&clause.state];
        all.extend(&clause.patterns);
        patterns::check_binders(&all, clause.span)?;
        out.push((op, state, args));
    }
    for (op, decl) in effect.ops.iter().enumerate() {
        let clauses: Vec<&ast::MachineClause> =
            d.clauses.iter().zip(&out).filter(|(_, c)| c.0 == op).map(|(c, _)| c).collect();
        let Some(first) = clauses.first() else {
            return Err(load_error(
                codes::NO_CLAUSE,
                format!("machine {name} has no clause for {}.{}", effect.name, decl.name),
                d.span,
            ));
        };
        let rows: Vec<Vec<&ast::Pattern>> = clauses
            .iter()
            .map(|c| std::iter::once(&c.state).chain(&c.patterns).collect())
            .collect();
        let result = coverage::analyze(&rows, &[], lw.constructors(), lw.widths(), true)
            .map_err(|message| load_error(codes::PATTERN, message, first.span))?;
        if let Some(&shadowed) = result.unreachable.first() {
            let clause = clauses[shadowed];
            return Err(load_error(
                codes::UNREACHABLE,
                format!(
                    "machine {name}: this {} is unreachable; earlier clauses match first",
                    describe_clause(clause)
                ),
                clause.span,
            ));
        }
        if let Some(missing) = result.missing {
            let mut missing = missing.into_iter();
            let state = missing.next().unwrap_or_else(|| "_".into());
            let args: Vec<String> = missing.collect();
            let request = if args.is_empty() {
                format!("{}.{}", effect.name, decl.name)
            } else {
                format!("{}.{}({})", effect.name, decl.name, args.join(", "))
            };
            return Err(load_error(
                codes::NON_EXHAUSTIVE,
                format!("machine {name} does not handle {request} in state {state}"),
                d.span,
            ));
        }
    }
    Ok(out)
}

/// The setup statements as a block whose final statement, in tail position, is
/// [`HandlerNode::Installed`]: it runs with the scope the statements built.
fn setup_block(lw: &mut Lowerer, init: &[ast::Stmt], span: Span) -> NodeId {
    let block = lw.stmts(init, span);
    let installed = lw.code.add(Node::Handler(HandlerNode::Installed), span);
    if let Node::Block(b) = &mut lw.code.nodes[block as usize] {
        let mut stmts = std::mem::take(&mut b.stmts).into_vec();
        stmts.push(Stmt { kind: StmtKind::Expr(installed), span });
        b.stmts = stmts.into();
    }
    block
}

/// Lower `object.name`.
pub(crate) fn lower_member(lw: &mut Lowerer, object: &ast::Expr, name: &ast::Ident) -> Node {
    let object = lw.expr(object);
    Node::Handler(HandlerNode::Member { object, name: name.as_str().into(), construct: false })
}

/// Lower `Effect<F>.Op(args)` or `Effect<F>.Op` (spec §5.9)
/// to a call of the described operation's constructor: the arguments are
/// evaluated once, in order, and the request is not dispatched. Only a fully supplied
/// operation of a declared effect named through the effect qualifies; an explicit
/// receiver, a hole or any other operand fails the load.
pub(crate) fn lower_request(lw: &mut Lowerer, operand: &ast::Expr, span: Span) -> Node {
    let reject = |lw: &mut Lowerer, message: String| {
        lw.reject(load_error(codes::UNSUPPORTED, message, span));
        Node::Const(Value::Unit)
    };
    let (object, name, args) = match &operand.kind {
        ExprKind::Member { object, name } => (object, name, None),
        ExprKind::Call { callee, args, .. } => match &callee.kind {
            ExprKind::Member { object, name } => (object, name, Some(args)),
            _ => {
                return reject(lw, "Expected a request constructor Effect<F>.Name".into());
            }
        },
        _ => {
            return reject(lw, "Expected a request constructor Effect<F>.Name".into());
        }
    };
    let effect = match &object.kind {
        ExprKind::Var(n) if lw.effect(n).is_some() => {
            lw.effect(ast::row_family(n).0).unwrap_or_else(|| unreachable!())
        }
        ExprKind::Var(n) => {
            return reject(lw, format!("Expected an interface type, found instance {n}"));
        }
        _ => {
            return reject(lw, "Expected an effect interface".into());
        }
    };
    let Some(op) = effect.op(name.as_str()) else {
        return reject(lw, format!("{} has no operation {}", effect.name, name.as_str()));
    };
    let args = args.map_or(&[][..], Vec::as_slice);
    let arity = effect.ops[op].arity;
    if args.len() != arity {
        return reject(
            lw,
            format!(
                "Supply every argument of {}.{}: it takes {arity}, got {}",
                effect.name,
                name.as_str(),
                args.len()
            ),
        );
    }
    let mut nodes = Vec::with_capacity(args.len());
    for arg in args {
        match arg {
            ast::Arg::Expr(e) => nodes.push(Some(lw.expr(e))),
            ast::Arg::Hole(_) => {
                return reject(lw, "A request constructor needs every argument".into());
            }
        }
    }
    let receiver = ast::Expr { span: object.span, kind: ExprKind::Var(effect.name.to_string()) };
    let object = lw.expr(&receiver);
    let member =
        Node::Handler(HandlerNode::Member { object, name: name.as_str().into(), construct: true });
    let callee = lw.code.add(member, operand.anchor());
    Node::Call { callee, args: nodes.into() }
}

/// Lower `body with implementation as alias`. The implementation is evaluated first.
pub(crate) fn lower_with(lw: &mut Lowerer, with: &ast::With) -> Node {
    let implementation = lw.expr(&with.implementation);
    let body = lw.expr(&with.body);
    Node::Handler(HandlerNode::With {
        body,
        implementation,
        alias: with.alias.as_ref().map(|a| a.as_str().into()),
        only: with.only.as_deref().map(Into::into),
    })
}

// Capture a host route explicitly so it bypasses inner defaults.
pub(crate) fn lower_incoming(def: Option<Rc<EffectDef>>, index: usize) -> Node {
    let Some(def) = def else { return Node::Const(Value::Unit) };
    let slot =
        if index == 0 { def.name.clone() } else { format!("{}#slot{index}", def.name).into() };
    let mut effect = (*def).clone();
    effect.host_only = true;
    Node::Handler(HandlerNode::Incoming { effect: Rc::new(effect), slot })
}

pub(crate) fn lower_evidence(effect: &str) -> Node {
    Node::Handler(HandlerNode::Evidence { effect: effect.into() })
}

// --- evaluation ----------------------------------------------------------------------------

fn internal(message: &str) -> Diagnostic {
    defect(codes::INTERNAL, format!("Internal error: {message}"), None)
}

/// Start evaluating `node` in `env`.
pub(crate) fn eval(
    m: &mut Machine,
    node: &HandlerNode,
    id: NodeId,
    env: Env,
) -> Result<(), Diagnostic> {
    match node {
        HandlerNode::Member { object, .. } => {
            m.push(Frame::Handler(HandlerFrame::Member { node: id }));
            m.eval_next(*object, env, false);
        }
        HandlerNode::With { implementation, .. } => {
            m.push(Frame::Handler(HandlerFrame::Operand { node: id, env }));
            m.eval_next(*implementation, env, false);
        }
        HandlerNode::Incoming { effect, slot } => {
            let receiver = capture_evidence(&m.handlers.ctx, slot)
                .unwrap_or_else(|| Repr::Effect(Rc::clone(effect)));
            m.give(handler_value(receiver));
        }
        HandlerNode::Evidence { effect } => {
            let value =
                capture_evidence(&m.handlers.ctx, effect).map_or(Value::Unit, handler_value);
            m.give(value);
        }
        HandlerNode::Installed => {
            let Some(Frame::Handler(HandlerFrame::Setup { body, env: caller, def })) =
                m.frames.pop()
            else {
                return Err(internal("setup finished without its with"));
            };
            match &def.kind {
                HandlerKind::Impl { .. } => activate(m, body, caller, def, env, None)?,
                HandlerKind::Machine(machine) => {
                    // `initial` sees the setup scope and the state constructors.
                    let initial = machine.initial;
                    let env = machine.state_scope(m, env);
                    m.push(Frame::Handler(HandlerFrame::Initial { body, caller, def, env }));
                    m.eval_next(initial, env, false);
                }
            }
        }
    }
    Ok(())
}

/// Install `def` with the setup scope `env` (and a machine's initial `state`), then
/// run the body of `given` `node` in `caller`'s scope.
fn activate(
    m: &mut Machine,
    body: Body,
    caller: Env,
    def: Rc<HandlerDef>,
    env: Env,
    state: Option<Value>,
) -> Result<(), Diagnostic> {
    let inst = Rc::new(Installation {
        def,
        env,
        outer: m.handlers.ctx.clone(),
        active: Cell::new(true),
        state: state.map(RefCell::new),
        forward: None,
    });
    m.push(Frame::Handler(HandlerFrame::Owner(Owner(Rc::clone(&inst)))));
    let ctx = m.handlers.ctx.take();
    push_prompt(m, Rc::clone(&inst), ctx.clone(), true);
    m.handlers.ctx = Some(Rc::new(CtxLink {
        recursive: None,
        inst: Some(Rc::clone(&inst)),
        only: None,
        parent: ctx,
    }));
    enter_body(m, body, caller, inst)
}

/// A machine's `initial` has its value: check it is a state and install.
fn initial(
    m: &mut Machine,
    body: Body,
    caller: Env,
    def: Rc<HandlerDef>,
    env: Env,
    value: Value,
) -> Result<(), Diagnostic> {
    let HandlerKind::Machine(machine) = &def.kind else {
        return Err(internal("initial of an impl"));
    };
    if !machine.is_state(&value) {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!(
                "machine {}: initial must be one of its states, got {}",
                def.name,
                show(&value)
            ),
            Some(machine.initial_at),
        ));
    }
    activate(m, body, caller, def, env, Some(value))
}

fn push_prompt(m: &mut Machine, inst: Rc<Installation>, ctx: Ctx, capture: bool) {
    m.frames.push_segment();
    m.handlers.prompts.push(m.frames.len());
    m.push(Frame::Handler(HandlerFrame::Prompt { inst, ctx, capture }));
}

/// Run the body of `given` `node` in `env`, binding the alias to `inst`; or start an
/// actor's service loop.
fn enter_body(
    m: &mut Machine,
    body: Body,
    env: Env,
    inst: Rc<Installation>,
) -> Result<(), Diagnostic> {
    let node = match body {
        Body::With(node) => node,
        Body::Actor(service) => return crate::actors::ready(m, service),
    };
    let code = Rc::clone(&m.code);
    let Node::Handler(HandlerNode::With { body, alias, .. }) = code.node(node) else {
        return Err(internal("not a with"));
    };
    let env = match alias {
        Some(name) => {
            if inst.def.canonical {
                let mut ctx = &inst.outer;
                while let Some(link) = ctx {
                    if let Some((target, cell)) = &link.recursive
                        && target == name
                        && cell.get().is_none()
                    {
                        let _ = cell.set(Rc::downgrade(&inst));
                    }
                    ctx = &link.parent;
                }
            }
            let value = handler_value(Repr::Installation(inst));
            Some(m.heap.alloc(env, vec![Binding { name: name.clone(), value, mutable: false }]))
        }
        None => env,
    };
    m.eval_next(*body, env, false);
    Ok(())
}

/// Deliver `value` to `frame`, just popped from the stack.
pub(crate) fn resume(m: &mut Machine, frame: HandlerFrame, value: Value) -> Result<(), Diagnostic> {
    match frame {
        HandlerFrame::Member { node } => member(m, node, value),
        HandlerFrame::Operand { node, env } => install(m, Body::With(node), env, value),
        HandlerFrame::Setup { .. } => Err(internal("setup produced a value")),
        HandlerFrame::Initial { body, caller, def, env } => {
            initial(m, body, caller, def, env, value)
        }
        HandlerFrame::Rebind { ctx } => {
            m.handlers.ctx = ctx;
            m.give(value);
            Ok(())
        }
        HandlerFrame::Owner(owner) => {
            drop(owner);
            m.give(value);
            Ok(())
        }
        HandlerFrame::Prompt { inst, ctx, capture } => {
            pop_prompt(m);
            m.handlers.ctx = ctx;
            if let HandlerKind::Impl { completion: Some(c), .. } = &inst.def.kind {
                return complete(m, &inst, c, value, capture);
            }
            m.give_checked(value, capture);
            Ok(())
        }
        HandlerFrame::Completion { capture } => {
            m.give_checked(value, capture);
            Ok(())
        }
        HandlerFrame::Clause(clause) => {
            let ClauseFrame { inst, op, kind, .. } = *clause;
            match kind {
                ClauseKind::Implicit(k) => {
                    let wrap = inst.def.effect.ops[op].fallible
                        && !inst.def.elaborated
                        && !value.is_result();
                    let answer = if wrap { Value::ok(value) } else { value };
                    let capture = reinstate(m, k);
                    m.give_checked(answer, capture);
                }
                ClauseKind::Transition { k, at } => {
                    let (next, answer) = transition(&inst, op, value, at)?;
                    // Commit before the answer is delivered.
                    if let Some(cell) = &inst.state {
                        *cell.borrow_mut() = next;
                    }
                    let capture = reinstate(m, k);
                    m.give_checked(answer, capture);
                }
                ClauseKind::Explicit { cell, ctx, capture } => match cell.take() {
                    Some(k) if has_cleanup(&k) => {
                        discard(m, k, Next::Give { value, capture, ctx });
                    }
                    k => {
                        drop(k);
                        m.handlers.ctx = ctx;
                        m.give_checked(value, capture);
                    }
                },
            }
            Ok(())
        }
    }
}

/// `frame` is left by a control transfer (`break`, `continue`, `return` or a
/// `boundary` exit, §7.1) passing through it. Unlike [`unwind`] nothing recovers: an
/// installation's frames end it and restore the handler context; a running clause
/// abandons its request, dropping the continuation (a machine's state cell keeps the
/// state it had, as for a failed transition). A continuation with cleanup to run is
/// returned instead, for the caller to [`discard`].
pub(crate) fn abandon(m: &mut Machine, frame: HandlerFrame) -> Option<Continuation> {
    match frame {
        HandlerFrame::Member { .. }
        | HandlerFrame::Operand { .. }
        | HandlerFrame::Setup { .. }
        | HandlerFrame::Initial { .. }
        | HandlerFrame::Completion { .. }
        | HandlerFrame::Owner(_) => None,
        HandlerFrame::Rebind { ctx } => {
            m.handlers.ctx = ctx;
            None
        }
        HandlerFrame::Prompt { ctx, .. } => {
            pop_prompt(m);
            m.handlers.ctx = ctx;
            None
        }
        HandlerFrame::Clause(clause) => match clause.kind {
            ClauseKind::Implicit(k) | ClauseKind::Transition { k, .. } if has_cleanup(&k) => {
                Some(k)
            }
            ClauseKind::Implicit(mut k) | ClauseKind::Transition { mut k, .. } => {
                // The frames below ran in the context of the prompt now inside `k`.
                let ctx = match k.frames.first_mut().and_then(|s| s.first_mut()) {
                    Some(Frame::Handler(HandlerFrame::Prompt { ctx, .. })) => ctx.take(),
                    _ => clause.inst.outer.clone(),
                };
                drop(k);
                m.handlers.ctx = ctx;
                None
            }
            ClauseKind::Explicit { cell, ctx, .. } => match cell.take() {
                Some(k) if has_cleanup(&k) => Some(k),
                k => {
                    drop(k);
                    m.handlers.ctx = ctx;
                    None
                }
            },
        },
    }
}

/// The handled expression of `inst` completed normally with `value`: run the
/// completion clause in the context outside the installation (already restored), its
/// pattern bound in a child of the setup scope. Its value is the installation's
/// answer, delivered where the prompt's would have been: outside the `given`, or at
/// the `resume(v)` call that reinstated the prompt.
fn complete(
    m: &mut Machine,
    inst: &Rc<Installation>,
    c: &CompletionDef,
    value: Value,
    capture: bool,
) -> Result<(), Diagnostic> {
    let mut bindings = Vec::new();
    if !patterns::match_all(
        std::slice::from_ref(&c.pattern),
        std::slice::from_ref(&value),
        &mut bindings,
    ) {
        return Err(defect(
            codes::NO_CLAUSE,
            format!(
                "The completion clause of impl {} does not match {}",
                inst.def.name,
                show(&value)
            ),
            Some(c.at),
        ));
    }
    let env = if bindings.is_empty() { inst.env } else { Some(m.heap.alloc(inst.env, bindings)) };
    m.push(Frame::Handler(HandlerFrame::Completion { capture }));
    m.eval_next(c.body, env, false);
    Ok(())
}

fn pop_prompt(m: &mut Machine) {
    let popped = m.handlers.prompts.pop();
    debug_assert_eq!(popped, Some(m.frames.len()), "prompt positions out of sync");
}

/// An expected error is unwinding through `frame`, just popped. `Ok(true)` if an
/// implicit clause took it over as an `Err` answer.
pub(crate) fn unwind(
    m: &mut Machine,
    frame: HandlerFrame,
    error: &Value,
) -> Result<bool, Diagnostic> {
    match frame {
        HandlerFrame::Member { .. }
        | HandlerFrame::Operand { .. }
        | HandlerFrame::Setup { .. }
        | HandlerFrame::Initial { .. }
        | HandlerFrame::Completion { .. }
        | HandlerFrame::Owner(_) => Ok(false),
        HandlerFrame::Rebind { ctx } => {
            m.handlers.ctx = ctx;
            Ok(false)
        }
        HandlerFrame::Prompt { ctx, .. } => {
            pop_prompt(m);
            m.handlers.ctx = ctx;
            Ok(false)
        }
        HandlerFrame::Clause(clause) => {
            let ClauseFrame { inst, op, site, kind } = *clause;
            match kind {
                ClauseKind::Implicit(k) | ClauseKind::Transition { k, .. } => {
                    // A failed transition leaves the state cell as it was.
                    let decl = &inst.def.effect.ops[op];
                    if !decl.fallible {
                        let prefix = match inst.def.kind {
                            HandlerKind::Impl { .. } => "The".to_owned(),
                            HandlerKind::Machine(_) => format!("{}: the", inst.def.name),
                        };
                        return Err(defect(
                            codes::UNDECLARED_ERROR,
                            format!(
                                "{prefix} {op} clause failed with {}, but {op} declares no error",
                                show(error),
                                op = decl.name
                            ),
                            site,
                        ));
                    }
                    let capture = reinstate(m, k);
                    m.give_checked(Value::err(error.clone()), capture);
                    Ok(true)
                }
                ClauseKind::Explicit { cell, ctx, .. } => match cell.take() {
                    Some(k) if has_cleanup(&k) => {
                        discard(m, k, Next::Fail(error.clone()));
                        Ok(true)
                    }
                    k => {
                        drop(k);
                        m.handlers.ctx = ctx;
                        Ok(false)
                    }
                },
            }
        }
    }
}

/// The object of a member is known.
fn member(m: &mut Machine, node: NodeId, object: Value) -> Result<(), Diagnostic> {
    let code = Rc::clone(&m.code);
    let Node::Handler(HandlerNode::Member { name, construct, .. }) = code.node(node) else {
        return Err(internal("not a member"));
    };
    select_member(m, object, name, *construct, Some(code.span(node)))
}

pub(crate) fn select_member(
    m: &mut Machine,
    object: Value,
    name: &str,
    construct: bool,
    span: Option<Span>,
) -> Result<(), Diagnostic> {
    if let Value::Builtin(b) = &object
        && let Some(done) = crate::tasks::member(m, b, name, span)
    {
        return done;
    }
    let object = resolve_deferred(object)?;
    let (effect, target) = match &object {
        Value::Handler(HandlerValue(Repr::Effect(e))) => (Rc::clone(e), None),
        Value::Handler(HandlerValue(Repr::Installation(inst))) => {
            if !inst.active.get() {
                return Err(defect(
                    codes::INACTIVE_INSTALLATION,
                    "Installation is no longer active",
                    span,
                ));
            }
            (Rc::clone(&inst.def.effect), Some(Rc::clone(inst)))
        }
        other => {
            return Err(defect(
                codes::TYPE_MISMATCH,
                format!("Cannot select .{name} from {}", show(other)),
                span,
            ));
        }
    };
    let Some(op) = effect.op(name) else {
        return Err(defect(
            codes::UNKNOWN_OPERATION,
            format!("{} has no operation {name}", effect.name),
            span,
        ));
    };
    if construct && target.is_some() {
        return Err(defect(
            codes::TYPE_MISMATCH,
            "A request constructor requires an interface type",
            span,
        ));
    }
    if effect.ops[op].arity == 0 && !construct {
        // A selected answer is a value even if it is an `error` (the reference
        // checks only call results).
        return dispatch(m, Request { effect, op, args: Vec::new(), target }, span, true);
    }
    m.give(handler_value(Repr::Op(Rc::new(OpRef { effect, op, target, construct }))));
    Ok(())
}

/// The bodies of the clauses of the top-level implementations in `globals`.
pub(crate) fn clause_bodies(globals: &crate::lower::Globals) -> Vec<NodeId> {
    let mut out = Vec::new();
    for g in globals.values() {
        if let crate::lower::Global::Value(Value::Handler(HandlerValue(Repr::Handler(def)))) = g
            && let HandlerKind::Impl { clauses, .. } = &def.kind
        {
            out.extend(clauses.iter().map(|c| c.body));
        }
    }
    out
}

/// `object.name` when selecting it runs nothing: the operation of an effect, as
/// [`select_member`] gives it. `None` when it runs something (a nullary request) or
/// the object is no effect (an installation, a task, a deferred value).
pub(crate) fn member_value(
    object: &Value,
    name: &str,
    construct: bool,
    span: Option<Span>,
) -> Result<Option<Value>, Diagnostic> {
    let Value::Handler(HandlerValue(Repr::Effect(effect))) = object else { return Ok(None) };
    let Some(op) = effect.op(name) else {
        return Err(defect(
            codes::UNKNOWN_OPERATION,
            format!("{} has no operation {name}", effect.name),
            span,
        ));
    };
    if effect.ops[op].arity == 0 && !construct {
        return Ok(None);
    }
    let effect = Rc::clone(effect);
    Ok(Some(handler_value(Repr::Op(Rc::new(OpRef { effect, op, target: None, construct })))))
}

/// The implementation of `given` `node` is known.
fn install(m: &mut Machine, body: Body, env: Env, operand: Value) -> Result<(), Diagnostic> {
    let operand = resolve_deferred(operand)?;
    let span = match body {
        Body::With(node) => Some(m.code.span(node)),
        Body::Actor(_) => None,
    };
    // An explicit rebinding of a host receiver masks inner defaults.
    if let (Value::Handler(HandlerValue(Repr::Effect(e))), Body::With(node)) = (&operand, &body)
        && e.host_only
    {
        let code = Rc::clone(&m.code);
        let Node::Handler(HandlerNode::With { body, alias, only, .. }) = code.node(*node) else {
            return Err(internal("not a with"));
        };
        let ctx = m.handlers.ctx.take();
        m.push(Frame::Handler(HandlerFrame::Rebind { ctx: ctx.clone() }));
        m.handlers.ctx = Some(Rc::new(CtxLink {
            recursive: None,
            inst: None,
            only: Some(only.clone().unwrap_or_else(|| e.name.clone())),
            parent: ctx,
        }));
        let env =
            match alias {
                Some(name) => Some(m.heap.alloc(
                    env,
                    vec![Binding { name: name.clone(), value: operand, mutable: false }],
                )),
                None => env,
            };
        m.eval_next(*body, env, false);
        return Ok(());
    }
    let (def, args) = match &operand {
        Value::Handler(HandlerValue(Repr::Installation(inst))) if matches!(body, Body::With(_)) => {
            if !inst.active.get() {
                return Err(defect(
                    codes::INACTIVE_INSTALLATION,
                    "Installation is no longer active",
                    span,
                ));
            }
            // Rebinding changes the default, not the owner of the continuation.
            let only = match body {
                Body::With(node) => match m.code.node(node) {
                    Node::Handler(HandlerNode::With { only, .. }) => only.clone(),
                    _ => None,
                },
                Body::Actor(_) => None,
            };
            let ctx = m.handlers.ctx.take();
            m.push(Frame::Handler(HandlerFrame::Rebind { ctx: ctx.clone() }));
            m.handlers.ctx = Some(Rc::new(CtxLink {
                recursive: None,
                inst: Some(Rc::clone(inst)),
                only,
                parent: ctx,
            }));
            return enter_body(m, body, env, Rc::clone(inst));
        }
        Value::Handler(HandlerValue(Repr::Handler(def))) if def.params.is_empty() => {
            (Rc::clone(def), Vec::new())
        }
        Value::Handler(HandlerValue(Repr::Config(c))) => (Rc::clone(&c.def), c.args.to_vec()),
        // Unit masks a missing host binding. With a compiler-generated
        // alias it reserves a recursive slot for a later canonical binding.
        Value::Unit
            if matches!(body, Body::With(node) if matches!(
                m.code.node(node),
                Node::Handler(HandlerNode::With { only: Some(_), .. })
            )) =>
        {
            let Body::With(node) = body else { unreachable!() };
            let code = Rc::clone(&m.code);
            let Node::Handler(HandlerNode::With { body, only, alias, .. }) = code.node(node) else {
                unreachable!()
            };
            let ctx = m.handlers.ctx.take();
            m.push(Frame::Handler(HandlerFrame::Rebind { ctx: ctx.clone() }));
            m.handlers.ctx = Some(Rc::new(CtxLink {
                recursive: alias.clone().map(|name| (name, RecursiveTarget::default())),
                inst: None,
                only: only.clone(),
                parent: ctx,
            }));
            m.eval_next(*body, env, false);
            return Ok(());
        }
        _ => {
            return Err(defect(
                codes::TYPE_MISMATCH,
                "given expects a configured implementation or live reference",
                span,
            ));
        }
    };
    // Setup runs once per installation, outside it, in a scope of its parameters.
    let setup = def.setup;
    let scope = (!args.is_empty()).then(|| {
        let bindings = def
            .params
            .iter()
            .zip(args)
            .map(|(name, value)| Binding { name: name.clone(), value, mutable: false })
            .collect();
        m.heap.alloc(None, bindings)
    });
    m.push(Frame::Handler(HandlerFrame::Setup { body, env, def }));
    m.start_block(setup, scope, scope.is_some())
}

// --- requests ----------------------------------------------------------------------------

/// An operation request: `<op Effect.Op(args)>`.
struct Request {
    effect: Rc<EffectDef>,
    op: usize,
    args: Vec<Value>,
    target: Option<Rc<Installation>>,
}

fn describe_request(effect: &EffectDef, op: usize, args: &[Value]) -> String {
    let args: Vec<String> = args.iter().map(show).collect();
    format!("<op {}.{}({})>", effect.name, effect.ops[op].name, args.join(", "))
}

/// Route a request (`dispatch`): to its explicit target, else the nearest
/// installation of its effect in the handler context, else the host.
fn dispatch(
    m: &mut Machine,
    req: Request,
    site: Option<Span>,
    capture: bool,
) -> Result<(), Diagnostic> {
    dispatch_at(m, req, site, capture, None)
}

// A private slot with no local installation explicitly selects the host.
// Falling back to the concrete name could pick up a different key.
fn dispatch_at(
    m: &mut Machine,
    req: Request,
    site: Option<Span>,
    capture: bool,
    slot: Option<&str>,
) -> Result<(), Diagnostic> {
    let selected = match &req.target {
        Some(inst) => Some(Rc::clone(inst)),
        None if req.effect.host_only => None,
        None => resolve_default(&m.handlers.ctx, slot.unwrap_or(&req.effect.name)),
    };
    let Some(inst) = selected else {
        let Request { effect, op, args, .. } = req;
        m.handlers.pending = Some(Pending { effect, op, args, capture });
        return Ok(());
    };
    // A request of an included interface, answered by the including effect's
    // installation: the same operation, by name, in its signature (§5.6.5).
    let mut req = req;
    if inst.def.effect.name != req.effect.name
        && let Some(op) = inst.def.effect.op(&req.effect.ops[req.op].name)
    {
        req.effect = Rc::clone(&inst.def.effect);
        req.op = op;
    }
    if !inst.active.get() {
        // An actor's forwarding capability reached past its wrapper (a task forked
        // into an outer scope): a defect before anything reaches the host (§9.4.2).
        let message = if inst.forward.is_some() {
            format!(
                "The actor serving {} has stopped; its capability cannot be used outside \
                 the actor's callback",
                req.effect.name
            )
        } else {
            format!("Installation of {} is no longer active", inst.def.name)
        };
        return Err(defect(codes::INACTIVE_INSTALLATION, message, site));
    }
    if let Some(calls) = inst.forward {
        let Request { effect, op, args, .. } = req;
        let request = handler_value(Repr::Described(Rc::new(Described {
            effect,
            op,
            args: args.into_boxed_slice(),
        })));
        return crate::actors::call(m, calls, request, site, capture);
    }
    let prompt = m.handlers.prompts.iter().rposition(|&at| {
        matches!(m.frames.get(at), Some(Frame::Handler(HandlerFrame::Prompt { inst: p, .. })) if Rc::ptr_eq(p, &inst))
    });
    let Some(prompt) = prompt else {
        // A forked task's stack holds no prompt of the installations it inherited
        // (§9 rule 2): their clauses run on the requesting task's stack, in place.
        // Canonical evidence has neither explicit continuations nor
        // completion clauses. A recursive dependency runs in place,
        // retaining the original lexical prerequisite bindings.
        if inst.def.canonical || (m.tasks.is_some() && !in_own_clause(m, &inst)) {
            return handle(m, inst, None, req, site, capture);
        }
        // Its prompt is not on the stack: the request comes from inside one of its
        // own clauses (spec §6.5, "Self calls").
        return Err(defect(
            codes::SELF_REQUEST,
            format!(
                "Defect: {} received {} from inside its own clause",
                inst.def.describe(),
                describe_request(&req.effect, req.op, &req.args)
            ),
            site,
        ));
    };
    handle(m, inst, Some(prompt), req, site, capture)
}

/// Whether a clause of `inst` is running on the current stack.
fn in_own_clause(m: &Machine, inst: &Rc<Installation>) -> bool {
    m.frames
        .iter()
        .any(|f| matches!(f, Frame::Handler(HandlerFrame::Clause(c)) if Rc::ptr_eq(&c.inst, inst)))
}

/// Run the response of `inst` to `req`, whose prompt is `prompts[prompt]`; `None`:
/// the prompt is on another task's stack and the clause runs in place.
fn handle(
    m: &mut Machine,
    inst: Rc<Installation>,
    prompt: Option<usize>,
    req: Request,
    site: Option<Span>,
    capture: bool,
) -> Result<(), Diagnostic> {
    let clauses = match &inst.def.kind {
        HandlerKind::Impl { clauses, .. } => clauses,
        HandlerKind::Machine(machine) => {
            return handle_transition(m, &inst, machine, prompt, req, site, capture);
        }
    };
    let selected = {
        let mut saw_op = false;
        let mut selected = None;
        for clause in clauses.iter().filter(|c| c.op == req.op) {
            saw_op = true;
            let mut bindings = Vec::new();
            if patterns::match_all(&clause.patterns, &req.args, &mut bindings) {
                selected = Some((clause.body, clause.resume.clone(), bindings));
                break;
            }
        }
        match selected {
            Some(s) => s,
            None if !saw_op => {
                return Err(defect(
                    codes::NO_CLAUSE,
                    format!(
                        "impl {} has no clause for {}.{}",
                        inst.def.name, req.effect.name, req.effect.ops[req.op].name
                    ),
                    site,
                ));
            }
            None => {
                return Err(defect(
                    codes::NO_CLAUSE,
                    format!(
                        "No clause of impl {} matched {}",
                        inst.def.name,
                        describe_request(&req.effect, req.op, &req.args)
                    ),
                    site,
                ));
            }
        }
    };
    let (body, resume, mut bindings) = selected;
    if prompt.is_none() && resume.is_some() {
        return Err(defect(
            codes::UNSUPPORTED,
            format!(
                "{} resumes explicitly; a forked task cannot use it, since its continuation \
                 would cross tasks (provisional)",
                inst.def.describe()
            ),
            site,
        ));
    }
    let k = capture_continuation(m, prompt, capture);
    let mut abandoned = None;
    let kind = match resume {
        None => ClauseKind::Implicit(k),
        Some(name) => {
            let Some(Frame::Handler(HandlerFrame::Prompt { ctx, capture, .. })) =
                k.frames.first().and_then(|s| s.first())
            else {
                return Err(internal("continuation without its prompt"));
            };
            let (ctx, capture) = (ctx.clone(), *capture);
            let cell = if name.as_ref() == "_" {
                abandoned = Some(k);
                Rc::new(Resumption { state: RefCell::new(ResumeState::Discarded) })
            } else {
                let cell = Rc::new(Resumption { state: RefCell::new(ResumeState::Live(k)) });
                let value = handler_value(Repr::Resume(Rc::clone(&cell)));
                bindings.push(Binding { name, value, mutable: false });
                cell
            };
            ClauseKind::Explicit { cell, ctx, capture }
        }
    };
    let env = if bindings.is_empty() { inst.env } else { Some(m.heap.alloc(inst.env, bindings)) };
    // A clause runs in the context outside its installation (spec §6.1).
    m.handlers.ctx = inst.outer.clone();
    let op = req.op;
    m.push(Frame::Handler(HandlerFrame::Clause(Box::new(ClauseFrame { inst, op, site, kind }))));
    if let Some(k) = abandoned {
        let ctx = m.handlers.ctx.clone();
        discard(m, k, Next::Eval { node: body, env, ctx });
    } else if !crate::fast::enter_clause(m, body, env) {
        m.eval_next(body, env, false);
    }
    Ok(())
}

/// Run the transition of machine `inst` for `req` (`runTransition`): the first clause
/// whose state pattern matches the state cell and whose argument patterns match.
fn handle_transition(
    m: &mut Machine,
    inst: &Rc<Installation>,
    machine: &MachineDef,
    prompt: Option<usize>,
    req: Request,
    site: Option<Span>,
    capture: bool,
) -> Result<(), Diagnostic> {
    let state = inst.state.as_ref().map_or(Value::Unit, |cell| cell.borrow().clone());
    let mut bindings = Vec::new();
    let selected = machine.transitions.iter().filter(|t| t.op == req.op).find(|t| {
        bindings.clear();
        // The state cell is tested before the argument patterns.
        patterns::match_pattern(&t.state, &state, &mut bindings)
            && patterns::match_all(&t.patterns, &req.args, &mut bindings)
    });
    let Some(transition) = selected else {
        return Err(defect(
            codes::NO_CLAUSE,
            format!(
                "machine {} has no transition for {} in state {}",
                inst.def.name,
                describe_request(&req.effect, req.op, &req.args),
                show(&state)
            ),
            site,
        ));
    };
    let (body, at) = (transition.body, transition.at);
    let k = capture_continuation(m, prompt, capture);
    let env = if bindings.is_empty() { inst.env } else { Some(m.heap.alloc(inst.env, bindings)) };
    m.handlers.ctx = inst.outer.clone();
    let kind = ClauseKind::Transition { k, at };
    let clause = ClauseFrame { inst: Rc::clone(inst), op: req.op, site, kind };
    m.push(Frame::Handler(HandlerFrame::Clause(Box::new(clause))));
    m.eval_next(body, env, false);
    Ok(())
}

/// Split a transition clause's value into the next state and the operation's answer
/// (`transition`). The rule keys on the declared success payload ([`OpDef::unit_payload`]),
/// never on the shape of the value: `Unit` means the value is the next state, even a
/// tuple; anything else means `(next state, reply)`. A checked
/// program already completed the reply (§8.3.2); otherwise a fallible answer is
/// wrapped in `Ok` here.
fn transition(
    inst: &Installation,
    op: usize,
    value: Value,
    at: Span,
) -> Result<(Value, Value), Diagnostic> {
    let HandlerKind::Machine(machine) = &inst.def.kind else {
        return Err(internal("transition of an impl"));
    };
    let decl = &inst.def.effect.ops[op];
    let what = format!("{}: the {} clause", inst.def.name, decl.name);
    let fail = |message: String| Err(defect(codes::TYPE_MISMATCH, message, Some(at)));
    if decl.unit_payload {
        if !machine.is_state(&value) {
            return fail(if matches!(value, Value::Tuple(_)) {
                format!("{what} must return the next state, not a pair; {} has no reply", decl.name)
            } else {
                format!("{what} must return the next state, got {}", show(&value))
            });
        }
        let answer = decl.unit_wrap.map_or(Value::Unit, |w| w.apply(Value::Unit));
        return Ok((value, answer));
    }
    let pair = match &value {
        Value::Tuple(t) if t.items().len() == 2 && machine.is_state(&t.items()[0]) => t,
        _ => return fail(format!("{what} must return (next state, reply), got {}", show(&value))),
    };
    let (next, reply) = (pair.items()[0].clone(), pair.items()[1].clone());
    if inst.def.elaborated {
        return Ok((next, reply));
    }
    if reply.is_result() && !decl.wrapper_payload {
        return fail(format!(
            "{what} must write the reply itself, not {}; the answer is wrapped for it",
            show(&reply)
        ));
    }
    Ok((next, if decl.fallible { Value::ok(reply) } else { reply }))
}

/// Move the frames from prompt `prompts[prompt]` to the top into a continuation;
/// `None`: an empty one, for a clause running in place on a forked task.
fn capture_continuation(m: &mut Machine, prompt: Option<usize>, capture: bool) -> Continuation {
    let Some(prompt) = prompt else {
        return Continuation {
            frames: Segments::new(),
            prompts: Vec::new(),
            ctx: m.handlers.ctx.clone(),
            capture,
        };
    };
    let base = m.handlers.prompts[prompt];
    let frames = m.frames.split_off(base);
    let prompts = m.handlers.prompts.split_off(prompt).into_iter().map(|at| at - base).collect();
    Continuation { frames, prompts, ctx: m.handlers.ctx.take(), capture }
}

/// Put `k` back on top of the stack; returns its `capture` flag.
fn reinstate(m: &mut Machine, mut k: Continuation) -> bool {
    let base = m.frames.len();
    m.handlers.prompts.extend(k.prompts.iter().map(|at| at + base));
    m.frames.append(std::mem::take(&mut k.frames));
    m.handlers.ctx = k.ctx.take();
    k.capture
}

/// Call a handler value.
pub(crate) fn apply(
    m: &mut Machine,
    callee: &HandlerValue,
    args: Vec<Value>,
    site: Option<Span>,
    capture: bool,
) -> Result<(), Diagnostic> {
    match &callee.0 {
        Repr::Op(o) => {
            let decl = &o.effect.ops[o.op];
            if args.len() != decl.arity {
                return Err(defect(
                    codes::ARITY_MISMATCH,
                    format!(
                        "{}.{} expects {} argument(s), got {}",
                        o.effect.name,
                        decl.name,
                        decl.arity,
                        args.len()
                    ),
                    site,
                ));
            }
            if o.construct {
                let described =
                    Described { effect: Rc::clone(&o.effect), op: o.op, args: args.into() };
                m.give(handler_value(Repr::Described(Rc::new(described))));
                return Ok(());
            }
            let req =
                Request { effect: Rc::clone(&o.effect), op: o.op, args, target: o.target.clone() };
            dispatch(m, req, site, capture)
        }
        Repr::Handler(def) => {
            if args.len() != def.params.len() {
                return Err(defect(
                    codes::ARITY_MISMATCH,
                    format!("{} expects {} configuration argument(s)", def.name, def.params.len()),
                    site,
                ));
            }
            m.give(handler_value(Repr::Config(Rc::new(Config {
                def: Rc::clone(def),
                args: args.into(),
            }))));
            Ok(())
        }
        Repr::Resume(cell) => {
            if args.len() != 1 {
                return Err(defect(
                    codes::ARITY_MISMATCH,
                    format!("resume expects 1 argument(s), got {}", args.len()),
                    site,
                ));
            }
            let mut k = {
                let mut state = cell.state.borrow_mut();
                match &*state {
                    ResumeState::Live(_) => {}
                    ResumeState::Resumed => {
                        return Err(defect(
                            codes::CONTINUATION_USED,
                            "Continuation already resumed; a continuation is one-shot",
                            site,
                        ));
                    }
                    ResumeState::Discarded => {
                        return Err(defect(
                            codes::CONTINUATION_USED,
                            "Continuation was discarded when its clause finished",
                            site,
                        ));
                    }
                }
                match std::mem::replace(&mut *state, ResumeState::Resumed) {
                    ResumeState::Live(k) => k,
                    _ => return Err(internal("continuation state")),
                }
            };
            // The resumed body's value returns here, to the `resume(v)` call; or,
            // when that call ends its own clause, past the clause.
            let (ctx_after, capture) = match tail_resume(m, cell) {
                Some((ctx, outer)) => (ctx, capture && outer),
                None => (m.handlers.ctx.clone(), capture),
            };
            if let Some(Frame::Handler(HandlerFrame::Prompt { ctx, capture: c, .. })) =
                k.frames.first_mut().and_then(|s| s.first_mut())
            {
                *ctx = ctx_after;
                *c = capture;
            }
            let at_request = reinstate(m, k);
            let answer = args.into_iter().next().unwrap_or(Value::Unit);
            m.give_checked(answer, at_request);
            Ok(())
        }
        Repr::Effect(_)
        | Repr::Config(_)
        | Repr::Deferred(_)
        | Repr::Installation(_)
        | Repr::Described(_) => Err(defect(
            codes::NOT_CALLABLE,
            format!("{} is not callable", show(&Value::Handler(callee.clone()))),
            site,
        )),
    }
}

/// `resume(v)` of `cell` is the last thing its clause does: the clause's frame is on
/// top, and when the resumed body returns it would only restore its context and
/// deliver the value. Pop that frame and return its context and capture flag, for the
/// reinstated prompt to apply instead, so a handler that resumes in tail position
/// runs in constant stack (and the collector does not trace one frame per request).
///
/// The two frames are equivalent once merged: the prompt restores the context the
/// `resume` call ran in and delivers with that call's capture flag, then the clause
/// frame restores its own context and delivers with its flag (its cell is spent, so it
/// discards nothing). Delivering once with both flags fails exactly when one of the two
/// would. A completion clause runs between the two in the prompt's context, so with
/// one the contexts must be the same.
fn tail_resume(m: &mut Machine, cell: &Rc<Resumption>) -> Option<(Ctx, bool)> {
    if !m.fast.shortcuts {
        return None;
    }
    let Some(Frame::Handler(HandlerFrame::Clause(clause))) = m.frames.last() else {
        return None;
    };
    let ClauseKind::Explicit { cell: own, ctx, .. } = &clause.kind else { return None };
    if !Rc::ptr_eq(own, cell) {
        return None;
    }
    let completes = matches!(&clause.inst.def.kind, HandlerKind::Impl { completion: Some(_), .. });
    if completes && !same_ctx(ctx, &m.handlers.ctx) {
        return None;
    }
    let Some(Frame::Handler(HandlerFrame::Clause(clause))) = m.frames.pop() else {
        return None;
    };
    let ClauseKind::Explicit { ctx, capture, .. } = clause.kind else { return None };
    Some((ctx, capture))
}

fn same_ctx(a: &Ctx, b: &Ctx) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// `Effect.perform(request)` (spec §5.9): perform the described operation under the
/// evidence current here, exactly as `Effect.Op(args)` written at this site would,
/// with the arguments evaluated when the description was built.
pub(crate) fn perform(
    m: &mut Machine,
    request: Value,
    site: Option<Span>,
    capture: bool,
) -> Result<(), Diagnostic> {
    invoke_at(m, request, site, capture, None)
}

pub(crate) fn invoke_at(
    m: &mut Machine,
    request: Value,
    site: Option<Span>,
    capture: bool,
    slot: Option<&str>,
) -> Result<(), Diagnostic> {
    let Value::Handler(HandlerValue(Repr::Described(d))) = &request else {
        return Err(defect(
            codes::TYPE_MISMATCH,
            format!("Effect.perform expects a request description, got {}", show(&request)),
            site,
        ));
    };
    if d.effect.prelude_wait && matches!(&*d.effect.ops[d.op].name, "Choose" | "Map") {
        return crate::wait::invoke(m, request, site, capture);
    }
    let req =
        Request { effect: Rc::clone(&d.effect), op: d.op, args: d.args.to_vec(), target: None };
    dispatch_at(m, req, site, capture, slot)
}

/// The effect, operation and arguments of a request description, for request
/// patterns.
pub(crate) fn request_parts(value: &Value) -> Option<(&str, &str, &[Value])> {
    match value {
        Value::Handler(HandlerValue(Repr::Described(d))) => {
            Some((&d.effect.name, &d.effect.ops[d.op].name, &d.args))
        }
        _ => None,
    }
}

/// The number of arguments a handler value takes, for partial application, or `None`
/// if it is not callable.
pub(crate) fn arity(value: &HandlerValue) -> Option<usize> {
    match &value.0 {
        Repr::Op(o) => Some(o.effect.ops[o.op].arity),
        Repr::Handler(def) => Some(def.params.len()),
        Repr::Resume(_) => Some(1),
        Repr::Effect(_)
        | Repr::Config(_)
        | Repr::Deferred(_)
        | Repr::Installation(_)
        | Repr::Described(_) => None,
    }
}

// --- actors (§9.4) ----------------------------------------------------------------------

/// Check that `config` can run as an actor: a configured implementation (or one
/// without parameters) whose clauses return their answers. An explicit `resume`
/// clause could keep or drop the service loop's continuation (§9.4.2, provisional).
pub(crate) fn actor_def(config: &Value, site: Option<Span>) -> Result<(), Diagnostic> {
    let def = match config {
        Value::Handler(HandlerValue(Repr::Config(c))) => &c.def,
        Value::Handler(HandlerValue(Repr::Handler(def))) if def.params.is_empty() => def,
        _ => {
            return Err(defect(
                codes::TYPE_MISMATCH,
                format!("actor expects a configured implementation, got {}", show(config)),
                site,
            ));
        }
    };
    if let HandlerKind::Impl { clauses, completion } = &def.kind
        && (completion.is_some() || clauses.iter().any(|c| c.resume.is_some()))
    {
        return Err(defect(
            codes::UNSUPPORTED,
            format!(
                "actor runs implementations whose clauses return their answers; {} has a \
                 an explicit continuation or completion clause (§9.4.2, provisional)",
                def.describe()
            ),
            site,
        ));
    }
    Ok(())
}

/// Install `config` on an actor's owner fiber: setup, then the service loop.
pub(crate) fn install_actor(
    m: &mut Machine,
    service: crate::actors::Service,
    config: Value,
) -> Result<(), Diagnostic> {
    install(m, Body::Actor(service), None, config)
}

/// The forwarding capability of the actor running `config`, installed in the
/// handler context `outer`.
pub(crate) fn actor_proxy(
    config: &Value,
    calls: MailboxId,
    outer: Ctx,
) -> Option<Rc<Installation>> {
    let def = match config {
        Value::Handler(HandlerValue(Repr::Config(c))) => Rc::clone(&c.def),
        Value::Handler(HandlerValue(Repr::Handler(def))) => Rc::clone(def),
        _ => return None,
    };
    Some(Rc::new(Installation {
        def,
        env: None,
        outer,
        active: Cell::new(true),
        state: None,
        forward: Some(calls),
    }))
}

/// Run the next frames under `proxy`: push a frame restoring the context, then
/// make `proxy` the innermost installation.
pub(crate) fn enter_proxy(m: &mut Machine, proxy: Rc<Installation>) {
    let ctx = m.handlers.ctx.take();
    m.push(Frame::Handler(HandlerFrame::Rebind { ctx: ctx.clone() }));
    m.handlers.ctx =
        Some(Rc::new(CtxLink { recursive: None, inst: Some(proxy), only: None, parent: ctx }));
}

/// The actor shut down: its forwarding capability no longer accepts requests.
pub(crate) fn deactivate(inst: &Installation) {
    inst.active.set(false);
}

/// Report what an installation keeps alive.
pub(crate) fn trace_installation(inst: &Rc<Installation>, t: &mut Tracer) {
    // Most installations a collection meets were traced already: check before
    // allocating the work list.
    if t.visited(Rc::as_ptr(inst)) {
        return;
    }
    trace_installations(vec![Rc::clone(inst)], t);
}

// --- the host boundary ---------------------------------------------------------------------

impl State {
    /// The registers of a task forked with handler context `ctx` (§9 rule 2).
    pub(crate) fn forked(ctx: Ctx) -> Self {
        Self { ctx, prompts: Vec::new(), pending: None }
    }

    /// The host request these registers are suspended on.
    pub(crate) fn request(&self) -> Option<HostRequest> {
        self.pending.as_ref().map(|p| HostRequest {
            effect: p.effect.name.clone(),
            op: p.effect.ops[p.op].name.clone(),
            args: p.args.clone(),
        })
    }

    /// Withdraw the pending host request (the task was cancelled).
    pub(crate) fn withdraw(&mut self) {
        self.pending = None;
    }
}

/// Whether the machine stopped on a host request.
pub(crate) fn is_suspended(m: &Machine) -> bool {
    m.handlers.pending.is_some()
}

/// The host request the machine stopped on, if it did.
pub(crate) fn suspended(m: &Machine) -> Option<HostRequest> {
    m.handlers.request()
}

/// Check a host answer against the pending operation's declared answer (`checkValue`):
/// `Int`, `Float`, `Bool`, `String`, `Unit`, and tuples, `List<T>`s and records of
/// them; other types are accepted.
/// Values that may refer to a run's scopes (functions, handler values) are rejected:
/// they belong to the run that made them.
pub(crate) fn check_answer(m: &Machine, value: &Value) -> Result<(), Diagnostic> {
    check_answer_in(&m.handlers, value)
}

/// [`check_answer`] for the registers of a parked task.
pub(crate) fn check_answer_in(state: &State, value: &Value) -> Result<(), Diagnostic> {
    let Some(p) = &state.pending else {
        return Err(host_error("This run is not waiting for a host answer"));
    };
    let decl = &p.effect.ops[p.op];
    let what = format!("answer to {}.{}", p.effect.name, decl.name);
    if value.may_hold_env() {
        return Err(host_error(format!("Expected a data value for {what}, got {}", show(value))));
    }
    check_type(decl.answer.as_ref(), value, &what)
}

fn host_error(message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(Phase::Host, codes::HOST_CALL, message)
}

fn check_type(ty: Option<&ast::Type>, value: &Value, what: &str) -> Result<(), Diagnostic> {
    let mut work = vec![(ty, value)];
    while let Some((ty, value)) = work.pop() {
        let expected = match ty.map(|t| &t.kind) {
            None => "Unit",
            Some(TypeKind::Tuple(items)) if items.is_empty() => "Unit",
            Some(TypeKind::Tuple(items)) => {
                match value {
                    Value::Tuple(t) if t.items().len() == items.len() => {
                        work.extend(items.iter().map(Some).zip(t.items()));
                    }
                    _ => {
                        return Err(host_error(format!(
                            "Expected a {}-tuple for {what}, got {}",
                            items.len(),
                            show(value)
                        )));
                    }
                }
                continue;
            }
            Some(TypeKind::Name { name, args }) if name.as_str() == "List" && args.len() == 1 => {
                let Value::List(items) = value else {
                    return Err(host_error(format!(
                        "Expected a List for {what}, got {}",
                        show(value)
                    )));
                };
                work.extend(items.items().iter().map(|v| (args.first(), v)));
                continue;
            }
            // As entry arguments are checked: the written fields, and no others
            // without `..R` (§2.3.2).
            Some(TypeKind::Record { fields, rest }) => {
                let Value::Record(r) = value else {
                    return Err(host_error(format!(
                        "Expected a record for {what}, got {}",
                        show(value)
                    )));
                };
                for field in fields {
                    let Some(v) = r.get(field.name.as_str()) else {
                        return Err(host_error(format!(
                            "Expected field {} in {what}, got {}",
                            field.name.as_str(),
                            show(value)
                        )));
                    };
                    work.push((Some(&field.ty), v));
                }
                if rest.is_none()
                    && let Some((extra, _)) = r
                        .fields()
                        .iter()
                        .find(|(n, _)| !fields.iter().any(|f| f.name.as_str() == n.as_ref()))
                {
                    return Err(host_error(format!(
                        "Unexpected field {extra} in {what}, got {}",
                        show(value)
                    )));
                }
                continue;
            }
            Some(TypeKind::Name { name, .. }) => name.as_str(),
            Some(_) => continue,
        };
        let ok = match expected {
            "Int" => matches!(value, Value::Int(_)),
            "Float" => matches!(value, Value::Float(_)),
            "Bool" => matches!(value, Value::Bool(_)),
            "String" => matches!(value, Value::Str(_)),
            "Unit" => matches!(value, Value::Unit),
            _ => true,
        };
        if !ok {
            return Err(host_error(format!("Expected {expected} for {what}, got {}", show(value))));
        }
    }
    Ok(())
}

/// Answer the pending host request with a checked `value`.
pub(crate) fn answer(m: &mut Machine, value: Value) -> Result<(), Diagnostic> {
    let Some(p) = m.handlers.pending.take() else {
        return Err(internal("answered a run that is not suspended"));
    };
    m.give_checked(value, p.capture);
    Ok(())
}

/// Forget the run's handler state once it ended (its frames are already dropped).
pub(crate) fn reset(m: &mut Machine) {
    let state = std::mem::take(&mut m.handlers);
    drop(state);
}

// --- printing and tracing ------------------------------------------------------------------

/// `formatValue` of a handler value.
pub(crate) fn format_value(value: &HandlerValue) -> String {
    match &value.0 {
        Repr::Effect(e) => format!("<effect {}>", e.name),
        Repr::Handler(d) => format!("<impl {}>", d.name),
        Repr::Config(c) => format!("<impl {}(...)>", c.def.name),
        Repr::Deferred(_) => "<recursive evidence>".into(),
        Repr::Installation(i) => format!("<installation {}>", i.def.name),
        Repr::Op(o) => format!("<op constructor {}.{}>", o.effect.name, o.effect.ops[o.op].name),
        Repr::Resume(_) => "<resume>".into(),
        Repr::Described(d) => {
            let args: Vec<String> = d.args.iter().map(show).collect();
            format!("<request {}.{}({})>", d.effect.name, d.effect.ops[d.op].name, args.join(", "))
        }
    }
}

/// Whether the value may keep scopes alive (and must be traced).
pub(crate) fn may_hold_env(value: &HandlerValue) -> bool {
    !matches!(value.0, Repr::Effect(_) | Repr::Handler(_))
}

/// Report the scopes and values `value` keeps alive.
pub(crate) fn trace_value(value: &HandlerValue, t: &mut Tracer) {
    match &value.0 {
        Repr::Effect(_) | Repr::Handler(_) => {}
        Repr::Config(c) => {
            if t.first_visit(Rc::as_ptr(c)) {
                c.args.iter().for_each(|v| t.value(v));
            }
        }
        Repr::Deferred(_) => {}
        Repr::Installation(inst) => trace_installation(inst, t),
        Repr::Op(o) => {
            if let Some(inst) = &o.target {
                trace_installation(inst, t);
            }
        }
        Repr::Resume(cell) => {
            if t.first_visit(Rc::as_ptr(cell))
                && let ResumeState::Live(k) = &*cell.state.borrow()
            {
                trace_continuation(k, t);
            }
        }
        Repr::Described(d) => {
            if t.first_visit(Rc::as_ptr(d)) {
                d.args.iter().for_each(|v| t.value(v));
            }
        }
    }
}

/// Trace installations and the contexts they were installed in, without recursion.
fn trace_installations(mut insts: Vec<Rc<Installation>>, t: &mut Tracer) {
    while let Some(inst) = insts.pop() {
        if !t.first_visit(Rc::as_ptr(&inst)) {
            continue;
        }
        t.env(inst.env);
        if let Some(cell) = &inst.state {
            t.value(&cell.borrow());
        }
        let mut ctx = inst.outer.clone();
        while let Some(link) = ctx {
            if !t.first_visit(Rc::as_ptr(&link)) {
                break;
            }
            insts.extend(link.inst.clone());
            ctx = link.parent.clone();
        }
    }
}

pub(crate) fn trace_ctx(ctx: &Ctx, t: &mut Tracer) {
    if let Some(link) = ctx {
        let mut insts = Vec::new();
        let mut ctx = Some(Rc::clone(link));
        while let Some(link) = ctx {
            if !t.first_visit(Rc::as_ptr(&link)) {
                break;
            }
            insts.extend(link.inst.clone());
            ctx = link.parent.clone();
        }
        trace_installations(insts, t);
    }
}

/// Trace a continuation's frames. Continuations held by clause frames inside it are
/// traced by the same loop.
fn trace_continuation(k: &Continuation, t: &mut Tracer) {
    trace_ctx(&k.ctx, t);
    let mut work: Vec<&Segments> = vec![&k.frames];
    while let Some(segments) = work.pop() {
        for frame in segments.iter().flatten() {
            match frame {
                Frame::Handler(HandlerFrame::Clause(c)) => {
                    trace_clause(c, t);
                    if let ClauseKind::Implicit(k) | ClauseKind::Transition { k, .. } = &c.kind {
                        trace_ctx(&k.ctx, t);
                        work.push(&k.frames);
                    }
                }
                other => trace_any_frame(other, t),
            }
        }
    }
}

/// The parts of a clause frame other than an implicit clause's continuation.
fn trace_clause(c: &ClauseFrame, t: &mut Tracer) {
    trace_installation(&c.inst, t);
    if let ClauseKind::Explicit { cell, ctx, .. } = &c.kind {
        trace_ctx(ctx, t);
        t.value(&handler_value(Repr::Resume(Rc::clone(cell))));
    }
}

/// Report the scopes and values `frame` keeps alive.
pub(crate) fn trace_frame(frame: &HandlerFrame, t: &mut Tracer) {
    match frame {
        HandlerFrame::Member { .. } | HandlerFrame::Completion { .. } => {}
        HandlerFrame::Operand { env, .. } | HandlerFrame::Setup { env, .. } => t.env(*env),
        HandlerFrame::Initial { caller, env, .. } => {
            t.env(*caller);
            t.env(*env);
        }
        HandlerFrame::Rebind { ctx } => trace_ctx(ctx, t),
        HandlerFrame::Owner(owner) => trace_installation(&owner.0, t),
        HandlerFrame::Prompt { inst, ctx, .. } => {
            trace_installation(inst, t);
            trace_ctx(ctx, t);
        }
        HandlerFrame::Clause(c) => {
            trace_clause(c, t);
            if let ClauseKind::Implicit(k) | ClauseKind::Transition { k, .. } = &c.kind {
                trace_continuation(k, t);
            }
        }
    }
}

/// Report the registers' roots: the handler context and a pending request.
pub(crate) fn trace_state(state: &State, t: &mut Tracer) {
    trace_ctx(&state.ctx, t);
    if let Some(p) = &state.pending {
        p.args.iter().for_each(|v| t.value(v));
    }
}
