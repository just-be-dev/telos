//! The capture, lifetime and affine-use walk over one program (§5.2, §6.3–6.4, §7).
//!
//! Every function, closure, `impl`, machine and operation clause body is a frame.
//! Each expression gets a [`Val`]: the roots a retained copy keeps reachable. Values
//! that move somewhere are checked against the destination's lifetime
//! ([`Analyzer::transfer`]): the result of a `given`, a frame's result (also through
//! `return`, `!`, `?` and `*`), a `break` value, a store into a `mut` cell, an
//! operation argument and a retaining callee parameter. Affine roots are consumed
//! along paths ([`super::affine`]).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use telos_core::{Diagnostic, Phase, Severity, Span};
use telos_syntax::ast::{
    Arg, Block, Decl, Else, Expr, ExprKind, FnDecl, ImplDecl, InterpPart, Lambda, LoopKind,
    MachineDecl, Param, Pattern, PatternKind, Program, RecordEntry, Selector, Stmt, StmtKind, Type,
    TypeBody, TypeKind,
};

use super::affine::{Conflict, State};
use super::value::{Callable, Ctx, Path, RootId, RootInfo, RootKind, Val, step};
use super::{OwnedData, codes_for};

/// How many times summaries of mutually recursive functions are recomputed before
/// the last result is used.
const MAX_ROUNDS: usize = 12;

/// The name of the root of a `Fork` result in diagnostics.
const TASK_HANDLE: &str = "a task handle";

/// A name in scope.
#[derive(Clone, Debug)]
enum Binding {
    /// An immutable value.
    Val(Val),
    /// A `mut` location; reading it yields its contents.
    Cell(RootId),
}

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    binding: Binding,
    /// Index of the frame that bound it.
    frame: usize,
}

/// One body being analyzed.
#[derive(Debug)]
struct Frame {
    id: u32,
    params: Vec<RootId>,
    keeps: Vec<(usize, Ctx, Span)>,
    multi: BTreeSet<usize>,
    /// Values leaving through `return`, `!`, `?` and `*`.
    rets: Vec<Val>,
    /// `withs.len()` when the frame started.
    with_base: usize,
    /// Roots of bindings from enclosing frames that the body uses.
    captures: BTreeMap<RootId, Path>,
}

#[derive(Debug)]
struct WithEntry {
    id: u32,
    /// The effect its implementation handles, when known by name.
    effect: Option<String>,
}

#[derive(Debug)]
struct LoopEntry {
    frame: usize,
    ctx: Ctx,
    breaks: Vec<(State, Val)>,
    continues: Vec<State>,
}

/// What the analysis found.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) diagnostics: Vec<Diagnostic>,
}

/// The analyzer.
pub(crate) struct Analyzer<'p> {
    fns: BTreeMap<&'p str, &'p FnDecl>,
    /// `impl` and `machine` names, with the effect they handle.
    handlers: BTreeMap<&'p str, &'p str>,
    /// `impl` names whose setup declares a `mut` (§9.2: such a handler is not shared
    /// across tasks).
    stateful: BTreeSet<&'p str>,
    /// Instance roots of stateful implementations (`with counting_from(1) as c`).
    stateful_instances: BTreeSet<RootId>,
    /// Operation names with no parameters: `c.Next` invokes them without parentheses.
    nullary_ops: BTreeSet<&'p str>,
    effects: BTreeSet<&'p str>,
    /// Type declarations, for plain-data checks and qualified constructors.
    types: BTreeMap<&'p str, &'p TypeBody>,
    /// Error declarations and their field types.
    errors: BTreeMap<&'p str, Vec<&'p Type>>,
    summaries: BTreeMap<String, Rc<Callable>>,
    fn_params: BTreeMap<String, Vec<RootId>>,
    /// For each parameter root invoked in a body, its [`RootKind::ParamResult`] root.
    param_results: BTreeMap<RootId, RootId>,
    roots: Vec<RootInfo>,
    contents: BTreeMap<RootId, Val>,
    scopes: Vec<Entry>,
    frames: Vec<Frame>,
    withs: Vec<WithEntry>,
    provisions: Option<&'p crate::provisions::Plans>,
    owned_data: Option<OwnedData<'p>>,
    loops: Vec<LoopEntry>,
    next_id: u32,
    pub(super) state: State,
    report: bool,
    found: Found,
    seen: BTreeSet<(Span, String)>,
    /// What the first parameter of the lambda about to be walked is: a `boundary`
    /// exit or a `Task.scope` scope.
    lambda_role: Option<Role>,
    /// Parameter roots that are `boundary` exits.
    exit_roots: BTreeSet<RootId>,
    /// Parameter roots that are `Task.scope` scopes.
    scope_roots: BTreeSet<RootId>,
    /// The contexts of the `Task.scope` calls around the code, innermost last: a
    /// child lives until its scope closes (§9 rule 3).
    task_scopes: Vec<Ctx>,
    /// What joining each task handle gives: what its child's callback returns.
    join_results: BTreeMap<RootId, Val>,
}

/// The first parameter of a prelude callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Exit,
    Scope,
}

impl<'p> Analyzer<'p> {
    pub(crate) fn new(program: &'p Program) -> Self {
        let mut a = Self {
            fns: BTreeMap::new(),
            handlers: BTreeMap::new(),
            stateful: BTreeSet::new(),
            stateful_instances: BTreeSet::new(),
            nullary_ops: BTreeSet::new(),
            effects: BTreeSet::new(),
            types: BTreeMap::new(),
            errors: BTreeMap::new(),
            summaries: BTreeMap::new(),
            fn_params: BTreeMap::new(),
            param_results: BTreeMap::new(),
            roots: Vec::new(),
            contents: BTreeMap::new(),
            scopes: Vec::new(),
            frames: Vec::new(),
            withs: Vec::new(),
            provisions: None,
            owned_data: None,
            loops: Vec::new(),
            next_id: 1,
            state: State::default(),
            report: false,
            found: Found::default(),
            seen: BTreeSet::new(),
            lambda_role: None,
            exit_roots: BTreeSet::new(),
            scope_roots: BTreeSet::new(),
            task_scopes: Vec::new(),
            join_results: BTreeMap::new(),
        };
        for decl in &program.decls {
            match decl {
                Decl::Fn(f) => {
                    a.fns.insert(&f.name.name, f);
                }
                Decl::Impl(i) => {
                    a.handlers.insert(&i.name.name, &i.effect.name);
                    if declares_mut(&i.init) {
                        a.stateful.insert(&i.name.name);
                    }
                }
                Decl::Machine(m) => {
                    a.handlers.insert(&m.name.name, &m.effect.name);
                    if let Some(e) = &m.inline_effect {
                        a.effects.insert(&e.name.name);
                        a.nullary_ops.extend(
                            e.cases.iter().filter(|c| c.params.is_empty()).map(|c| c.name.as_str()),
                        );
                    }
                }
                Decl::Effect(e) => {
                    a.effects.insert(&e.name.name);
                    a.nullary_ops.extend(
                        e.cases.iter().filter(|c| c.params.is_empty()).map(|c| c.name.as_str()),
                    );
                }
                Decl::Type(t) => {
                    a.types.insert(&t.name.name, &t.body);
                }
                Decl::Error(e) => {
                    a.errors.insert(
                        &e.name.name,
                        e.fields.iter().filter_map(|p| p.ty.as_ref()).collect(),
                    );
                }
                Decl::ErrorSet(_) => {}
            }
        }
        a
    }

    // --- driver -------------------------------------------------------------------------

    pub(crate) fn with_provisions(mut self, plans: &'p crate::provisions::Plans) -> Self {
        self.provisions = Some(plans);
        self
    }

    pub(crate) fn with_types(mut self, owned_data: Option<OwnedData<'p>>) -> Self {
        self.owned_data = owned_data;
        self
    }

    /// Summarize every function to a fixed point, then analyze every declaration once
    /// more and report.
    pub(crate) fn run(mut self, program: &'p Program) -> Found {
        let fns: Vec<&FnDecl> = self.fns.values().copied().collect();
        for f in &fns {
            let params: Vec<RootId> = f
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    self.new_root(RootKind::Param(i), &p.name.name, p.span, Ctx::default())
                })
                .collect();
            self.summaries.insert(
                f.name.name.clone(),
                Rc::new(Callable { params: params.clone(), ..Callable::default() }),
            );
            self.fn_params.insert(f.name.name.clone(), params);
        }
        for _ in 0..MAX_ROUNDS {
            let mut changed = false;
            for f in &fns {
                let summary = self.fn_decl(f);
                let old = &self.summaries[&f.name.name];
                let key =
                    |c: &Rc<Callable>| Val { call: Some(c.clone()), ..Val::default() }.shape_key();
                if key(old) != key(&summary) {
                    changed = true;
                }
                self.summaries.insert(f.name.name.clone(), summary);
            }
            if !changed {
                break;
            }
        }
        self.report = true;
        for decl in &program.decls {
            match decl {
                Decl::Fn(f) => {
                    self.fn_decl(f);
                }
                Decl::Impl(i) => self.impl_decl(i),
                Decl::Machine(m) => self.machine_decl(m),
                _ => {}
            }
        }
        self.found
    }

    // --- roots, frames and scopes -------------------------------------------------------

    fn fresh_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    fn new_root(&mut self, kind: RootKind, name: &str, intro: Span, ctx: Ctx) -> RootId {
        let id = RootId(u32::try_from(self.roots.len()).unwrap_or(u32::MAX));
        self.roots.push(RootInfo { kind, name: name.to_owned(), intro, ctx });
        id
    }

    fn info(&self, r: RootId) -> &RootInfo {
        &self.roots[r.0 as usize]
    }

    /// The context here.
    pub(super) fn ctx(&self) -> Ctx {
        Ctx {
            frames: self.frames.iter().map(|f| f.id).collect(),
            withs: self.withs.iter().map(|w| w.id).collect(),
        }
    }

    /// The context just outside the innermost frame.
    fn outside_frame(&self) -> Ctx {
        let Some(top) = self.frames.last() else { return Ctx::default() };
        Ctx {
            frames: self.frames[..self.frames.len() - 1].iter().map(|f| f.id).collect(),
            withs: self.withs[..top.with_base].iter().map(|w| w.id).collect(),
        }
    }

    fn push_frame(&mut self) -> usize {
        let id = self.fresh_id();
        self.frames.push(Frame {
            id,
            params: Vec::new(),
            keeps: Vec::new(),
            multi: BTreeSet::new(),
            rets: Vec::new(),
            with_base: self.withs.len(),
            captures: BTreeMap::new(),
        });
        self.frames.len() - 1
    }

    fn bind(&mut self, name: &str, binding: Binding) {
        if name == "_" {
            return;
        }
        let frame = self.frames.len().saturating_sub(1);
        self.scopes.push(Entry { name: name.to_owned(), binding, frame });
    }

    fn lookup(&mut self, name: &str) -> Option<Binding> {
        let i = self.scopes.iter().rposition(|e| e.name == name)?;
        let entry = self.scopes[i].clone();
        let here = self.frames.len().saturating_sub(1);
        if entry.frame < here {
            // Every frame between the binding and here captures it (§6.4).
            let roots: Vec<(RootId, Path)> = match &entry.binding {
                Binding::Cell(r) => vec![(*r, Rc::new(Vec::new()))],
                Binding::Val(v) => v.roots.iter().map(|(r, p)| (*r, p.clone())).collect(),
            };
            let label = format!("a closure capturing `{name}`");
            for f in &mut self.frames[entry.frame + 1..] {
                for (r, p) in &roots {
                    f.captures.entry(*r).or_insert_with(|| step(label.clone(), p));
                }
            }
        }
        Some(entry.binding)
    }

    // --- diagnostics --------------------------------------------------------------------

    fn diag(&mut self, kind: &str, message: String, span: Span) {
        if !self.report || !self.seen.insert((span, message.clone())) {
            return;
        }
        let d = Diagnostic::new(Phase::Check, Severity::Error, codes_for(kind), message)
            .with_span(span);
        self.found.diagnostics.push(d);
    }

    fn render_path(path: &Path) -> String {
        if path.is_empty() { String::new() } else { format!(" (through {})", path.join(", then ")) }
    }

    // --- transfers ----------------------------------------------------------------------

    /// Every root `v` keeps reachable, also through the contents of cells it retains.
    pub(super) fn reach(&self, v: &Val) -> BTreeMap<RootId, Path> {
        let mut out: BTreeMap<RootId, Path> = BTreeMap::new();
        let mut work: Vec<(RootId, Path)> = v.roots.iter().map(|(r, p)| (*r, p.clone())).collect();
        while let Some((r, p)) = work.pop() {
            if out.contains_key(&r) {
                continue;
            }
            out.insert(r, p.clone());
            if let Some(c) = self.contents.get(&r) {
                let label = format!("the value held by `{}`", self.info(r).name);
                for (r2, p2) in &c.roots {
                    let mut joined: Vec<String> = p.iter().cloned().collect();
                    joined.push(label.clone());
                    joined.extend(p2.iter().cloned());
                    work.push((*r2, Rc::new(joined)));
                }
            }
        }
        out
    }

    /// `v` moves where it must stay valid throughout `dest` (§6.4.2). `what` names the
    /// destination for diagnostics at `site`.
    /// Returns the roots reported, so a caller can drop them and not report the same
    /// escape again further out.
    pub(super) fn transfer(
        &mut self,
        v: &Val,
        dest: &Ctx,
        site: Span,
        what: &str,
    ) -> BTreeSet<RootId> {
        let what = &capitalize(what);
        let mut reported = BTreeSet::new();
        for (r, path) in self.reach(v) {
            let info = self.info(r).clone();
            if !info.outlived_by(dest) {
                continue;
            }
            if matches!(
                info.kind,
                RootKind::Incoming
                    | RootKind::Instance
                    | RootKind::Handle
                    | RootKind::Continuation
                    | RootKind::Cell
            ) {
                reported.insert(r);
            }
            let via = Self::render_path(&path);
            match info.kind {
                RootKind::Incoming=> self.diag("capture",format!("{what} retains the incoming requirement {} beyond this call",info.name),site),
RootKind::Instance => self.diag(
                    "capture",
                    format!(
                        "{what} retains `{}`{via}, but `{}` is valid only inside its installation `given ... as {}` (§6.3)",
                        info.name, info.name, info.name
                    ),
                    site,
                ),
                RootKind::Handle => {
                    let held = if info.name == TASK_HANDLE {
                        format!("{TASK_HANDLE}{via}, which")
                    } else {
                        format!("the task scope `{}`{via}, which", info.name)
                    };
                    self.diag(
                        "capture",
                        format!("{what} retains {held} is valid only inside its `Task.scope` call (§9)"),
                        site,
                    );
                }
                RootKind::Continuation => self.diag(
                    "affine",
                    format!(
                        "{what} retains the continuation `{}`{via} beyond its clause; a continuation may only be resumed or discarded there (§7)",
                        info.name
                    ),
                    site,
                ),
                RootKind::Cell => self.diag("capture", format!("{what} retains a local mutable binding `{}`{via}, which cannot escape its declaring frame (§5.2); use an explicit scoped state implementation", info.name), site),
                RootKind::Param(i) => {
                    if let Some(f) = self.frames.iter_mut().rev().find(|f| f.id == info.frame()) {
                        f.keeps.push((i, dest.clone(), site));
                    }
                }
                // Checked at each call, where it stands for a real result.
                RootKind::ParamResult(_) => {}
            }
        }
        reported
    }

    /// A frame's result leaves it: a parameter in it is not kept by the frame but
    /// returned, which its summary's result says.
    fn transfer_result(&mut self, v: &Val, dest: &Ctx, site: Span, what: &str) -> BTreeSet<RootId> {
        let keeps = self.frames.last().map_or(0, |f| f.keeps.len());
        let reported = self.transfer(v, dest, site, what);
        if let Some(f) = self.frames.last_mut() {
            f.keeps.truncate(keeps);
        }
        reported
    }

    /// Consume the affine roots `v` reaches at `at` (§7).
    pub(super) fn consume(&mut self, v: &Val, at: Span, how: &str) {
        for (r, _) in self.reach(v) {
            let info = self.info(r).clone();
            let (RootKind::Continuation | RootKind::Param(_)) = info.kind else { continue };
            let Some(conflict) = self.state.consume(r, at) else { continue };
            match info.kind {
                RootKind::Continuation => {
                    let message = match conflict {
                        Conflict::Twice(_) => format!(
                            "{how} uses the one-shot continuation `{}` again: it was already resumed or moved on this path (§7)",
                            info.name
                        ),
                        Conflict::Possibly(_) => format!(
                            "{how} uses the one-shot continuation `{}`, which may already have been resumed or moved on another path (§7)",
                            info.name
                        ),
                    };
                    self.diag("affine", message, at);
                }
                RootKind::Param(i) => self.mark_multi(&info, i),
                _ => {}
            }
        }
    }

    fn mark_multi(&mut self, info: &RootInfo, i: usize) {
        if let Some(f) = self.frames.iter_mut().rev().find(|f| f.id == info.frame()) {
            f.multi.insert(i);
        }
    }

    /// `v` goes to a callee that may use it more than once.
    fn reuse(&mut self, v: &Val, at: Span, callee: &str) {
        for (r, _) in self.reach(v) {
            let info = self.info(r).clone();
            match info.kind {
                RootKind::Continuation => self.diag(
                    "affine",
                    format!(
                        "{callee} may use the one-shot continuation `{}` more than once (§7, §6.4.2)",
                        info.name
                    ),
                    at,
                ),
                RootKind::Param(i) => self.mark_multi(&info, i),
                _ => {}
            }
        }
    }

    // --- declarations -------------------------------------------------------------------

    fn fn_decl(&mut self, f: &'p FnDecl) -> Rc<Callable> {
        let saved = std::mem::take(&mut self.state);
        let fi = self.push_frame();
        let params = self.fn_params[&f.name.name].clone();
        self.frames[fi].params = params.clone();
        // Parameter roots are made before their frame: they live in this one.
        let ctx = self.ctx();
        for r in &params {
            self.roots[r.0 as usize].ctx = ctx.clone();
        }
        let base = self.scopes.len();
        for (p, r) in f.params.iter().zip(&params) {
            let v = self.param_val(p, *r);
            self.bind(&p.name.name, Binding::Val(v));
        }
        let body = self.block(&f.body);
        let summary = self.finish_frame(body, f.body.span, "the result of this function");
        self.scopes.truncate(base);
        self.state = saved;
        summary
    }

    /// A parameter: its root, and when its declared type is a callback whose result is
    /// plain data, a contract saying invocations retain nothing.
    fn param_val(&self, p: &Param, r: RootId) -> Val {
        let mut v = Val::root(r, Rc::new(Vec::new()));
        if let Some(Type { kind: TypeKind::Fn { params, ret, .. }, .. }) = &p.ty {
            let plain = ret.as_deref().is_none_or(|t| self.plain(t, 0));
            if plain {
                v.call = Some(Rc::new(Callable {
                    params: Vec::new(),
                    ret: Val::owned(),
                    keeps: Vec::new(),
                    multi: (0..params.len()).collect(),
                }));
            }
        }
        v
    }

    /// End the innermost frame whose body produced `body`: check what leaves it and
    /// summarize it.
    fn finish_frame(&mut self, body: Val, span: Span, what: &str) -> Rc<Callable> {
        let dest = self.outside_frame();
        let reported = self.transfer_result(&body, &dest, span, what);
        let body = body.without(&reported);
        let frame = self.frames.pop().expect("a frame was pushed");
        let tail = (!self.state.diverged).then_some(&body);
        let ret = Val::join_all(tail.into_iter().chain(&frame.rets));
        let mut flat = ret.clone();
        flat.roots = self.reach(&ret);
        Rc::new(Callable {
            params: frame.params,
            ret: flat,
            keeps: frame.keeps,
            multi: frame.multi,
        })
    }

    fn impl_decl(&mut self, i: &'p ImplDecl) {
        self.state = State::default();
        let fi = self.push_frame();
        let base = self.scopes.len();
        self.handler_params(fi, &i.params);
        for s in &i.init {
            self.stmt(s);
        }
        let answers = self.outside_frame();
        for c in &i.clauses {
            let saved = std::mem::take(&mut self.state);
            self.push_frame();
            let cbase = self.scopes.len();
            for p in &c.patterns {
                self.bind_pattern(p, &Val::owned());
            }
            if let Some(k) = &c.resume
                && k.name != "_"
            {
                let ctx = self.ctx();
                let r = self.new_root(RootKind::Continuation, &k.name, k.span, ctx);
                self.bind(&k.name, Binding::Val(Val::root(r, Rc::new(Vec::new()))));
            }
            let v = self.expr(&c.body);
            self.transfer(&v, &answers, c.body.span, "the answer of this clause");
            for r in std::mem::take(&mut self.frames.last_mut().expect("clause frame").rets) {
                self.transfer(&r, &answers, c.body.span, "the answer of this clause");
            }
            self.frames.pop();
            self.scopes.truncate(cbase);
            self.state = saved;
        }
        if let Some(c) = &i.completion {
            self.push_frame();
            let cbase = self.scopes.len();
            self.bind_pattern(&c.pattern, &Val::owned());
            let v = self.expr(&c.body);
            self.transfer(&v, &answers, c.body.span, "the answer of the completion clause");
            self.frames.pop();
            self.scopes.truncate(cbase);
        }
        self.frames.pop();
        self.scopes.truncate(base);
    }

    fn machine_decl(&mut self, m: &'p MachineDecl) {
        self.state = State::default();
        let fi = self.push_frame();
        let base = self.scopes.len();
        self.handler_params(fi, &m.params);
        for s in &m.init {
            self.stmt(s);
        }
        let answers = self.outside_frame();
        let v = self.expr(&m.initial);
        self.transfer(&v, &answers, m.initial.span, "the initial state");
        for c in &m.clauses {
            let saved = std::mem::take(&mut self.state);
            self.push_frame();
            let cbase = self.scopes.len();
            self.bind_pattern(&c.state, &Val::owned());
            for p in &c.patterns {
                self.bind_pattern(p, &Val::owned());
            }
            let v = self.expr(&c.body);
            self.transfer(&v, &answers, c.body.span, "the result of this clause");
            self.frames.pop();
            self.scopes.truncate(cbase);
            self.state = saved;
        }
        self.frames.pop();
        self.scopes.truncate(base);
    }

    fn handler_params(&mut self, fi: usize, params: &[Param]) {
        for (n, p) in params.iter().enumerate() {
            let ctx = self.ctx();
            let r = self.new_root(RootKind::Param(n), &p.name.name, p.span, ctx);
            self.frames[fi].params.push(r);
            let v = self.param_val(p, r);
            self.bind(&p.name.name, Binding::Val(v));
        }
    }

    // --- statements and blocks ----------------------------------------------------------

    pub(super) fn block(&mut self, b: &Block) -> Val {
        let base = self.scopes.len();
        let mut last = Val::owned();
        for (i, s) in b.stmts.iter().enumerate() {
            let v = self.stmt(s);
            if i + 1 == b.stmts.len() {
                last = v;
            }
        }
        self.scopes.truncate(base);
        last
    }

    /// A statement; an expression statement yields its value.
    fn stmt(&mut self, s: &Stmt) -> Val {
        match &s.kind {
            StmtKind::Let { name, mutable, init, .. } => {
                let v = self.expr(init);
                if *mutable {
                    let ctx = self.ctx();
                    let r = self.new_root(RootKind::Cell, &name.name, name.span, ctx);
                    self.contents.insert(r, v);
                    self.bind(&name.name, Binding::Cell(r));
                } else {
                    self.bind(&name.name, Binding::Val(v));
                }
                Val::owned()
            }
            StmtKind::LetPattern { pattern, init } => {
                let v = self.expr(init);
                self.bind_pattern(pattern, &v);
                Val::owned()
            }
            StmtKind::Assign { name, value } => {
                let v = self.expr(value);
                self.store(&name.name, &v, s.span);
                Val::owned()
            }
            StmtKind::SetField { root, path, value } => {
                for selector in path {
                    if let Selector::Index { index, .. } = selector {
                        self.expr(index);
                    }
                }
                let v = self.expr(value);
                // A field update does not replace the entire cell.
                self.store(&root.name, &v.opaque(), s.span);
                Val::owned()
            }
            StmtKind::Expr(e) => self.expr(e),
        }
    }

    /// A write to the cell `name` (§6.4.1 "Mutation"): every write must satisfy the
    /// cell's retention bound; reads see every write.
    fn store(&mut self, name: &str, v: &Val, at: Span) {
        let Some(Binding::Cell(r)) = self.lookup(name) else { return };
        let info = self.info(r).clone();
        self.consume(v, at, "This assignment");
        self.transfer(v, &info.ctx, at, &format!("The value stored in `{name}`"));
        let old = self.contents.remove(&r).unwrap_or_default();
        self.contents.insert(r, old.join(v));
    }

    fn bind_pattern(&mut self, p: &Pattern, v: &Val) {
        match &p.kind {
            PatternKind::Wild | PatternKind::Lit(_) | PatternKind::Range { .. } => {}
            PatternKind::Bind(name) => self.bind(&name.name, Binding::Val(v.clone())),
            PatternKind::Tuple(items) => {
                for (i, item) in items.iter().enumerate() {
                    let part = v.project(&i.to_string(), &format!("position {i}"));
                    self.bind_pattern(item, &part);
                }
            }
            PatternKind::Record { fields, rest } => {
                for f in fields {
                    let part = v.project(&f.name.name, &format!("field `{}`", f.name.name));
                    match &f.pattern {
                        Some(p) => self.bind_pattern(p, &part),
                        None => self.bind(&f.name.name, Binding::Val(part)),
                    }
                }
                if let Some(rest) = rest {
                    self.bind(&rest.name, Binding::Val(v.clone()));
                }
            }
            PatternKind::Ctor { name, args } => {
                let payload = v.opaque().via(&format!("the payload of `{}`", name.name));
                for a in args {
                    self.bind_pattern(a, &payload);
                }
            }
            PatternKind::Request { args, .. } => {
                for a in args {
                    self.bind_pattern(a, &Val::owned());
                }
            }
            PatternKind::Alias { pattern, name, .. } => {
                self.bind_pattern(pattern, v);
                self.bind(&name.name, Binding::Val(v.clone()));
            }
            PatternKind::Or(alts) => {
                if let Some(first) = alts.first() {
                    self.bind_pattern(first, &v.opaque());
                }
            }
        }
    }

    // --- expressions --------------------------------------------------------------------

    /// The value of `e`. Summaries are untyped, so a generic callee seems to return
    /// whatever its arguments hold; the checked type settles that owned data retains
    /// no `mut` cell (§5.2: "the value is owned").
    pub(super) fn expr(&mut self, e: &Expr) -> Val {
        let v = self.expr_val(e);
        let cells: BTreeSet<RootId> =
            v.roots.keys().copied().filter(|r| self.info(*r).kind == RootKind::Cell).collect();
        if !cells.is_empty() && self.owned_data.is_some_and(|owned| owned(e)) {
            return v.without(&cells);
        }
        v
    }

    #[allow(clippy::too_many_lines)]
    fn expr_val(&mut self, e: &Expr) -> Val {
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::TypePath(..)
            | ExprKind::Unit => Val::owned(),
            ExprKind::Interp(parts) => {
                for p in parts {
                    if let InterpPart::Expr(x) = p {
                        self.expr(x);
                    }
                }
                Val::owned()
            }
            ExprKind::List(items) | ExprKind::Provision(items) => {
                let vals: Vec<Val> = items.iter().map(|i| self.expr(i).opaque()).collect();
                Val::join_all(&vals).via("an item").opaque()
            }
            ExprKind::Tuple(items) => {
                let parts: BTreeMap<String, Val> =
                    items.iter().enumerate().map(|(i, x)| (i.to_string(), self.expr(x))).collect();
                Val::composite(parts, |k| format!("position {k}"))
            }
            ExprKind::Record(entries) => self.record(entries),
            ExprKind::Var(name) => self.var(name),
            ExprKind::Block(b) => self.block(b),
            ExprKind::Lambda(l) => self.lambda(l, e.span),
            // `lift` replaces implementation expressions before any analysis runs.
            ExprKind::Impl(_) => Val::owned(),
            ExprKind::If(i) => self.if_expr(i),
            ExprKind::Negate(x) => {
                self.expr(x);
                Val::owned()
            }
            ExprKind::Binary { op, left, right, .. } => {
                use telos_syntax::ast::BinaryOp;
                self.expr(left);
                if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    let before = self.state.clone();
                    self.expr(right);
                    self.state = before.join(&self.state);
                } else {
                    self.expr(right);
                }
                Val::owned()
            }
            ExprKind::Member { object, name } => self.member(object, &name.name, e.span),
            ExprKind::Catch { operand, arms, .. } => {
                let before = self.state.clone();
                let v = self.expr(operand);
                let entry = before.join(&self.state);
                let mut out = vec![(self.state.clone(), v.clone())];
                for arm in arms {
                    self.state = entry.clone();
                    let base = self.scopes.len();
                    self.bind_pattern(&arm.pattern, &v.opaque());
                    if let Some(g) = &arm.guard {
                        self.expr(g);
                    }
                    let r = self.expr(&arm.body);
                    self.scopes.truncate(base);
                    out.push((self.state.clone(), r));
                }
                self.join_paths(out)
            }
            ExprKind::CausedBy { error, cause, .. } => {
                let a = self.expr(error);
                let b = self.expr(cause).via("a diagnostic cause");
                a.join(&b).opaque()
            }
            ExprKind::Propagate { operand, bang: at } | ExprKind::Forward { operand, star: at } => {
                let v = self.expr(operand);
                self.leave_frame(&v, *at, "The error propagated here");
                v
            }
            ExprKind::Absent { operand, .. } => self.expr(operand),
            ExprKind::Call { callee, args, open } => self.call(callee, args, *open, e.span),
            // An element carries what its list carries (lists are opaque).
            ExprKind::Index { object, index, .. } => {
                let v = self.expr(object);
                self.expr(index);
                v.opaque()
            }
            ExprKind::With(w) => self.with(w),
            ExprKind::Match(m) => {
                let v = self.expr(&m.scrutinee);
                let entry = self.state.clone();
                let mut out = Vec::new();
                for arm in &m.arms {
                    self.state = entry.clone();
                    let base = self.scopes.len();
                    self.bind_pattern(&arm.pattern, &v);
                    if let Some(g) = &arm.guard {
                        self.expr(g);
                    }
                    let r = self.expr(&arm.body);
                    self.scopes.truncate(base);
                    out.push((self.state.clone(), r));
                }
                self.join_paths(out)
            }
            ExprKind::OptionalMember { object, name, .. } => {
                let v = self.expr(object);
                v.project(&name.name, &format!("field `{}`", name.name))
            }
            ExprKind::Coalesce { value, fallback, .. } => {
                let v = self.expr(value);
                let before = self.state.clone();
                let f = self.expr(fallback);
                self.state = before.join(&self.state);
                v.opaque().join(&f)
            }
            ExprKind::Loop(l) => self.loop_expr(l),
            ExprKind::Break(value) => {
                let v = value.as_ref().map_or_else(Val::owned, |x| self.expr(x));
                if let Some(l) = self.loops.last()
                    && l.frame + 1 == self.frames.len()
                {
                    let dest = l.ctx.clone();
                    self.transfer(&v, &dest, e.span, "The `break` value");
                    let state = self.state.clone();
                    if let Some(l) = self.loops.last_mut() {
                        l.breaks.push((state, v));
                    }
                }
                self.state = State::unreachable();
                Val::owned()
            }
            ExprKind::Continue => {
                let state = self.state.clone();
                if let Some(l) = self.loops.last_mut() {
                    l.continues.push(state);
                }
                self.state = State::unreachable();
                Val::owned()
            }
            ExprKind::Return(value) => {
                let v = value.as_ref().map_or_else(Val::owned, |x| self.expr(x));
                self.leave_frame(&v, e.span, "The returned value");
                self.state = State::unreachable();
                Val::owned()
            }
            ExprKind::Request(x, _) => self.request(x),
            ExprKind::Evidence(_) => Val::owned(),
            ExprKind::Incoming { effect, .. } => {
                let r = self.new_root(RootKind::Incoming, &effect.name, e.span, self.ctx());
                Val::root(r, Rc::new(Vec::new()))
            }
        }
    }

    /// `v` leaves the innermost frame early (`return`, `!`, `?`, `*`).
    fn leave_frame(&mut self, v: &Val, at: Span, what: &str) {
        let dest = self.outside_frame();
        self.consume(v, at, what);
        let reported = self.transfer_result(v, &dest, at, what);
        let v = v.without(&reported);
        if let Some(f) = self.frames.last_mut() {
            f.rets.push(v);
        }
    }

    /// Join branch results; the state continues from every reaching branch.
    fn join_paths(&mut self, out: Vec<(State, Val)>) -> Val {
        let mut state: Option<State> = None;
        let mut vals = Vec::new();
        for (s, v) in out {
            if !s.diverged {
                vals.push(v);
            }
            state = Some(match state {
                None => s,
                Some(acc) => acc.join(&s),
            });
        }
        self.state = state.unwrap_or_default();
        Val::join_all(&vals)
    }

    fn record(&mut self, entries: &[RecordEntry]) -> Val {
        let mut parts: BTreeMap<String, Val> = BTreeMap::new();
        let mut opaque: Option<Val> = None;
        for entry in entries {
            match entry {
                RecordEntry::Field { name, value } => {
                    let v = self.expr(value);
                    parts.insert(name.name.clone(), v);
                }
                RecordEntry::Spread(x) => {
                    let v = self.expr(x);
                    match &v.parts {
                        Some(p) => {
                            for (k, pv) in p {
                                parts.entry(k.clone()).or_insert_with(|| pv.clone());
                            }
                        }
                        None => {
                            let o = v.opaque().via("a spread record");
                            opaque = Some(opaque.map_or(o.clone(), |a| a.join(&o)));
                        }
                    }
                }
            }
        }
        let v = Val::composite(parts, |k| format!("field `{k}`"));
        match opaque {
            Some(o) => v.opaque().join(&o),
            None => v,
        }
    }

    fn var(&mut self, name: &str) -> Val {
        match self.lookup(name) {
            Some(Binding::Val(v)) => v,
            Some(Binding::Cell(r)) => {
                let contents = self.contents.get(&r).cloned().unwrap_or_default();
                // A nested frame can execute after a later write to the cell.
                // It cannot rely on the callable contract seen at creation.
                if self.frames.last().is_some_and(|f| f.id != self.info(r).frame()) {
                    contents.opaque()
                } else {
                    contents
                }
            }
            None => match self.summaries.get(name) {
                Some(s) => Val { call: Some(s.clone()), ..Val::default() },
                None => Val::owned(),
            },
        }
    }

    fn lambda(&mut self, l: &Lambda, span: Span) -> Val {
        let saved = std::mem::take(&mut self.state);
        let role = self.lambda_role.take();
        let fi = self.push_frame();
        let base = self.scopes.len();
        for (i, p) in l.params.iter().enumerate() {
            let ctx = self.ctx();
            let r = self.new_root(RootKind::Param(i), &p.name.name, p.span, ctx);
            match role {
                Some(Role::Exit) if i == 0 => {
                    self.exit_roots.insert(r);
                }
                _ => {}
            }
            self.frames[fi].params.push(r);
            let v = if role == Some(Role::Scope) && i == 0 {
                // The scope lives in the `Task.scope` call, outside this frame.
                let ctx = self.outside_frame();
                let h = self.new_root(RootKind::Handle, &p.name.name, p.span, ctx);
                self.scope_roots.insert(h);
                Val::root(h, Rc::new(Vec::new()))
            } else {
                self.param_val(p, r)
            };
            self.bind(&p.name.name, Binding::Val(v));
        }
        let loops = std::mem::take(&mut self.loops);
        let body = self.block(&l.body);
        self.loops = loops;
        let captures = self.frames[fi].captures.clone();
        let call = self.finish_frame(body, span, "the result of this closure");
        self.scopes.truncate(base);
        self.state = saved;
        Val { roots: captures, parts: None, call: Some(call) }
    }

    fn if_expr(&mut self, i: &telos_syntax::ast::If) -> Val {
        self.expr(&i.cond);
        let entry = self.state.clone();
        let then = self.block(&i.then);
        let mut out = vec![(self.state.clone(), then)];
        self.state = entry.clone();
        match &i.otherwise {
            Some(Else::Block(b)) => {
                let v = self.block(b);
                out.push((self.state.clone(), v));
            }
            Some(Else::If(nested)) => {
                let v = self.if_expr(nested);
                out.push((self.state.clone(), v));
            }
            None => out.push((entry, Val::owned())),
        }
        self.join_paths(out)
    }

    fn loop_expr(&mut self, l: &telos_syntax::ast::Loop) -> Val {
        let base = self.scopes.len();
        let item = match &l.kind {
            LoopKind::For { items, .. } => Some(self.expr(items).opaque().via("an item")),
            LoopKind::While(_) | LoopKind::Loop => None,
        };
        let entry = self.state.clone();
        let ctx = self.ctx();
        let frame = self.frames.len().saturating_sub(1);
        self.loops.push(LoopEntry { frame, ctx, breaks: Vec::new(), continues: Vec::new() });
        // Two passes: the second starts from every state that can begin an iteration,
        // so a use in one iteration conflicts with a use in the next.
        let mut start = entry.clone();
        for _ in 0..2 {
            self.state = start.clone();
            if let LoopKind::While(c) = &l.kind {
                self.expr(c);
            }
            if let (LoopKind::For { binder, .. }, Some(v)) = (&l.kind, &item) {
                match &binder.kind {
                    PatternKind::Bind(name) => self.bind(&name.name, Binding::Val(v.clone())),
                    PatternKind::Wild => self.bind("_", Binding::Val(v.clone())),
                    _ => self.bind_pattern(binder, v),
                }
            }
            self.block(&l.body);
            self.scopes.truncate(base);
            let mut next = start.join(&self.state);
            for c in &self.loops.last().expect("loop").continues {
                next = next.join(c);
            }
            start = next;
        }
        let entry_loop = self.loops.pop().expect("loop");
        let mut out: Vec<(State, Val)> = entry_loop.breaks;
        if !matches!(l.kind, LoopKind::Loop) {
            out.push((start, Val::owned()));
        } else if out.is_empty() {
            out.push((State::unreachable(), Val::owned()));
        }
        self.join_paths(out)
    }

    fn with(&mut self, w: &telos_syntax::ast::With) -> Val {
        if let ExprKind::Provision(entries) = &w.implementation.kind {
            for entry in entries {
                self.expr(entry);
            }
            let outside = self.ctx();
            let base = self.withs.len();
            let effects: Vec<_> =
                if let Some(plan) = self.provisions.and_then(|p| p.get(&w.implementation.span)) {
                    plan.effects.iter().cloned().map(Some).collect()
                } else {
                    entries
                        .iter()
                        .map(|entry| {
                            handler_name(entry)
                                .and_then(|n| self.handlers.get(n))
                                .map(|e| (*e).to_owned())
                        })
                        .collect()
                };
            for effect in effects {
                let id = self.fresh_id();
                self.withs.push(WithEntry { id, effect });
            }
            let v = self.expr(&w.body);
            self.withs.truncate(base);
            let reported = self.transfer(&v, &outside, w.with_span, "The result of this `given`");
            return v.without(&reported);
        }
        let handler = self.expr(&w.implementation);
        let effect = handler_name(&w.implementation)
            .and_then(|n| self.handlers.get(n))
            .map(|e| (*e).to_owned());
        let outside = self.ctx();
        let id = self.fresh_id();
        self.withs.push(WithEntry { id, effect });
        let base = self.scopes.len();
        if let Some(alias) = &w.alias {
            let ctx = self.ctx();
            let r = self.new_root(RootKind::Instance, &alias.name, alias.span, ctx);
            if handler_name(&w.implementation).is_some_and(|n| self.stateful.contains(n)) {
                self.stateful_instances.insert(r);
            }
            self.bind(&alias.name, Binding::Val(Val::root(r, Rc::new(Vec::new()))));
        }
        let v = self.expr(&w.body);
        self.scopes.truncate(base);
        self.withs.pop();
        let reported = self.transfer(&v, &outside, w.with_span, "The result of this `given`");
        let _ = handler;
        v.without(&reported)
    }

    // Lowercase operations share syntax with record fields. Inspect the binding
    // without recording a capture until we evaluate the receiver.
    fn operation_receiver(&self, object: &Expr) -> bool {
        let ExprKind::Var(n) = &object.kind else { return false };
        match self.scopes.iter().rev().find(|e| e.name == *n).map(|e| &e.binding) {
            Some(Binding::Val(v)) => v.roots.keys().any(|r| {
                matches!(self.info(*r).kind, RootKind::Incoming | RootKind::Instance)
                    && v.roots[r].is_empty()
            }),
            Some(_) => false,
            None => self.effects.contains(n.as_str()),
        }
    }

    fn member(&mut self, object: &Expr, name: &str, span: Span) -> Val {
        if is_upper(name) || self.operation_receiver(object) {
            // `c.Next`, `Counter.Next`: invoked when nullary, else a first-class
            // operation retaining its receiver (§6.1.3).
            let receiver = self.receiver(object);
            if self.nullary_ops.contains(name) {
                return Val::owned();
            }
            // `handle.Join` gives the child's result, not the handle; that result may
            // itself retain a handle or the scope (checked where it goes).
            let handles: Vec<RootId> = receiver
                .roots
                .keys()
                .copied()
                .filter(|r| self.info(*r).kind == RootKind::Handle)
                .collect();
            if name == "Join" && !handles.is_empty() {
                let results: Vec<Val> =
                    handles.iter().filter_map(|h| self.join_results.get(h).cloned()).collect();
                return Val::join_all(&results).via("the result of `Join`");
            }
            let _ = span;
            // Invoking it answers like a request (owned, see `operation`); the value
            // itself retains the receiver.
            let mut op = receiver.via(&format!("the operation `{name}`"));
            op.call = Some(Rc::new(Callable::default()));
            return op;
        }
        let v = self.expr(object);
        v.project(name, &format!("field `{name}`"))
    }

    /// The value of an operation receiver: a local instance, or nothing for an effect,
    /// type or prelude name.
    fn receiver(&mut self, object: &Expr) -> Val {
        match &object.kind {
            ExprKind::Var(n) if self.scopes.iter().any(|e| &e.name == n) => self.expr(object),
            ExprKind::Var(_) => Val::owned(),
            _ => self.expr(object),
        }
    }

    fn request(&mut self, x: &Expr) -> Val {
        let (callee, args) = match &x.kind {
            ExprKind::Call { callee, args, .. } => (callee.as_ref(), args.as_slice()),
            _ => (x, &[][..]),
        };
        let mut v = match &callee.kind {
            ExprKind::Member { object, .. } => {
                self.receiver(object).via("the description's receiver")
            }
            _ => Val::owned(),
        };
        for a in args {
            if let Arg::Expr(a) = a {
                let av = self.expr(a).via("a described argument");
                v = v.join(&av);
            }
        }
        v.opaque()
    }

    // --- calls --------------------------------------------------------------------------

    fn call(&mut self, callee: &Expr, args: &[Arg], open: Span, span: Span) -> Val {
        // Prelude `List` and `Effect`, operations, qualified constructors.
        if let ExprKind::Member { object, name } = &callee.kind {
            let object_name = match &object.kind {
                ExprKind::Var(n) if !self.scopes.iter().any(|e| &e.name == n) => Some(n.as_str()),
                _ => None,
            };
            if name.name == "Fork" && self.is_task_scope(object, object_name) {
                return self.fork(args, open);
            }
            match object_name {
                Some("Task") if !self.fns.contains_key("Task") && name.name == "scope" => {
                    return self.task_scope(callee, args, open);
                }
                Some("List") if !self.fns.contains_key("List") => {
                    return self.list_call(&name.name, args, open);
                }
                // Traversal views (§2.3.8) hold only their source's data.
                Some("Range" | "String") => {
                    self.args(args);
                    return Val::owned();
                }
                Some("Effect") if name.name == "perform" => {
                    for a in args {
                        if let Arg::Expr(a) = a {
                            let v = self.expr(a);
                            self.consume(&v, a.span, "Invoking this description");
                        }
                    }
                    return Val::owned();
                }
                Some(n) if self.types.contains_key(n) => {
                    return self.construct(&name.name, args);
                }
                _ => {}
            }
            if is_upper(&name.name) || self.operation_receiver(object) {
                return self.operation(object, &name.name, args, span);
            }
        }
        if let ExprKind::Var(n) = &callee.kind
            && !self.scopes.iter().any(|e| &e.name == n)
        {
            if n == "bracket"
                && !self.fns.contains_key("bracket")
                && let [Arg::Expr(_), Arg::Expr(_), Arg::Expr(_)] = args
            {
                // Acquisition, use and release execute locally. The bracket returns
                // their completion, not the callbacks themselves (which can borrow
                // local cells for cleanup). Track the callback results and retention.
                let vals = self.args(args);
                let acquire = vals[0].clone().unwrap_or_default();
                let release = vals[1].clone().unwrap_or_default();
                let body = vals[2].clone().unwrap_or_default();
                let acquired = self.apply(
                    &acquire,
                    acquire.call.as_deref(),
                    &[],
                    &[],
                    open,
                    "bracket acquire",
                );
                let supplied = [Some(acquired.clone())];
                let result = self.apply(
                    &body,
                    body.call.as_deref(),
                    &supplied,
                    &args[..1],
                    open,
                    "bracket body",
                );
                let cleanup = self.apply(
                    &release,
                    release.call.as_deref(),
                    &supplied,
                    &args[..1],
                    open,
                    "bracket release",
                );
                return result.join(&cleanup).join(&acquired).opaque();
            }
            if n == "boundary"
                && !self.fns.contains_key("boundary")
                && let [Arg::Expr(f)] = args
                && matches!(f.kind, ExprKind::Lambda(_))
            {
                self.lambda_role = Some(Role::Exit);
            }
            if let Some(summary) = self.summaries.get(n.as_str()).cloned() {
                let vals = self.args(args);
                return self.apply(
                    &Val::owned(),
                    Some(&summary),
                    &vals,
                    args,
                    open,
                    &format!("`{n}`"),
                );
            }
            if self.handlers.contains_key(n.as_str()) || is_upper(n) {
                // Configuring an implementation or constructing data retains the
                // arguments.
                return self.construct(n, args);
            }
        }
        let cv = self.expr(callee);
        let vals = self.args(args);
        let contract = cv.call.clone();
        self.apply(&cv, contract.as_deref(), &vals, args, open, "this callee")
    }

    /// Whether `object.Fork` forks a task: `Task.Fork`, or `tasks.Fork` on the
    /// parameter of a `Task.scope` callback.
    fn is_task_scope(&mut self, object: &Expr, prelude: Option<&str>) -> bool {
        if prelude == Some("Task") {
            return !self.fns.contains_key("Task") && !self.effects.contains("Task");
        }
        let ExprKind::Var(n) = &object.kind else { return false };
        match self.lookup(n) {
            Some(Binding::Val(v)) => v.roots.keys().any(|r| self.scope_roots.contains(r)),
            _ => false,
        }
    }

    /// `Task.scope(f)`: children forked inside live until the call completes.
    /// The scope and the handles of its children are valid only inside the call:
    /// it is a `given` of no effect for the lifetime checks.
    fn task_scope(&mut self, callee: &Expr, args: &[Arg], open: Span) -> Val {
        let outside = self.ctx();
        if let [Arg::Expr(f)] = args
            && matches!(&f.kind, ExprKind::Lambda(l) if l.params.len() == 1)
        {
            self.lambda_role = Some(Role::Scope);
        }
        let id = self.fresh_id();
        self.withs.push(WithEntry { id, effect: None });
        let ctx = self.ctx();
        self.task_scopes.push(ctx);
        let vals = self.args(args);
        self.task_scopes.pop();
        self.withs.pop();
        let mut out = Val::owned();
        for v in vals.iter().flatten() {
            if let Some(c) = &v.call {
                out = out.join(&c.ret);
            }
        }
        let _ = open;
        let reported = self.transfer(&out, &outside, callee.span, "The result of `Task.scope`");
        out.without(&reported).opaque()
    }

    /// `Task.Fork(f)` or `tasks.Fork(f)`: the child runs on another task until its
    /// scope closes (§9). It may not capture a `mut` of its parent (§9.2: it gets a
    /// snapshot only through an immutable binding) or a `boundary` exit (§7.1: the
    /// exit's frame is on another task's stack); what it retains must outlive the
    /// scope (§9 rule 3, §6.3).
    fn fork(&mut self, args: &[Arg], open: Span) -> Val {
        let dest = self.task_scopes.last().cloned().unwrap_or_default();
        // The child body belongs to no enclosing scope of this task.
        let scopes = std::mem::take(&mut self.task_scopes);
        let vals = self.args(args);
        self.task_scopes = scopes;
        let result = vals.first().cloned().flatten().map(|v| self.invoked(&v)).unwrap_or_default();
        for (v, a) in vals.iter().zip(args) {
            let (Some(v), Arg::Expr(x)) = (v, a) else { continue };
            for (r, path) in self.reach(v) {
                let info = self.info(r).clone();
                let via = Self::render_path(&path);
                if self.stateful_instances.contains(&r) {
                    self.diag(
                        "capture",
                        format!(
                            "A forked task cannot use `{}`{via}: its implementation keeps `mut` state of the parent task; give the child its own installation or use an actor (§9.2, §9.4)",
                            info.name
                        ),
                        x.span,
                    );
                } else if info.kind == RootKind::Cell {
                    self.diag(
                        "capture",
                        format!(
                            "A forked task cannot use `{}`{via}, a `mut` of its parent; bind a snapshot with `let` before forking (§9.2)",
                            info.name
                        ),
                        x.span,
                    );
                } else if self.exit_roots.contains(&r) {
                    self.diag(
                        "capture",
                        format!(
                            "A forked task cannot call the exit `{}`{via}: its `boundary` is on the parent task's stack (§7.1, §9)",
                            info.name
                        ),
                        x.span,
                    );
                }
            }
            self.consume(v, x.span, "Forking this callback");
            self.transfer(v, &dest, x.span, "The callback of `Fork`");
        }
        // The handle is valid inside the scope; joining it gives the child's result.
        let r = self.new_root(RootKind::Handle, TASK_HANDLE, open, dest);
        self.join_results.insert(r, result);
        Val::root(r, Rc::new(Vec::new()))
    }

    fn args(&mut self, args: &[Arg]) -> Vec<Option<Val>> {
        args.iter()
            .map(|a| match a {
                Arg::Expr(x) => Some(self.expr(x)),
                Arg::Hole(_) => None,
            })
            .collect()
    }

    fn construct(&mut self, name: &str, args: &[Arg]) -> Val {
        let vals = self.args(args);
        let label = format!("the payload of `{name}`");
        let parts: Vec<Val> = vals.into_iter().flatten().map(|v| v.via(&label)).collect();
        Val::join_all(&parts).opaque()
    }

    /// Call a value with a contract (a known function or closure) or without one.
    fn apply(
        &mut self,
        cv: &Val,
        contract: Option<&Callable>,
        vals: &[Option<Val>],
        args: &[Arg],
        open: Span,
        who: &str,
    ) -> Val {
        // Calling consumes what the callee owns (a closure over a continuation, §7).
        self.consume(cv, open, "This call");
        let partial = vals.iter().any(Option::is_none);
        let mut map = BTreeMap::new();
        for (i, (v, a)) in vals.iter().zip(args).enumerate() {
            let Some(v) = v else { continue };
            let at = match a {
                Arg::Expr(x) => x.span,
                Arg::Hole(s) => *s,
            };
            match contract {
                Some(c) if !partial && !c.multi.contains(&i) && i < c.params.len().max(1) => {
                    self.consume(v, at, "Passing this argument");
                }
                Some(c) if !partial && !c.multi.contains(&i) && c.params.is_empty() => {
                    self.consume(v, at, "Passing this argument");
                }
                Some(_) if !partial => self.reuse(v, at, who),
                _ => self.reuse(v, at, &format!("{who} (not known to use it once)")),
            }
            if let Some(c) = contract
                && let Some(p) = c.params.get(i)
            {
                map.insert(*p, v.clone());
                if let Some(res) = self.param_results.get(p) {
                    let invoked = self.invoked(v);
                    map.insert(*res, invoked);
                }
            }
        }
        match contract {
            Some(c) if !partial => {
                for (i, dest, _) in &c.keeps {
                    if let Some(Some(v)) = vals.get(*i) {
                        let dest = dest.clone();
                        self.transfer(v, &dest, open, &format!("An argument kept by {who}"));
                    }
                }
                if c.params.is_empty() {
                    // A contract without parameter roots (an annotated callback).
                    return c.ret.clone();
                }
                c.ret.substitute(&map).via(&format!("the result of {who}"))
            }
            _ => {
                // Unknown: the result may retain the callee and every argument. A
                // resumed continuation is consumed: the answer cannot retain it. Calling
                // a parameter returns what invoking the argument returns.
                let mut out = cv.opaque();
                out.roots.retain(|r, _| {
                    !matches!(self.info(*r).kind, RootKind::Continuation | RootKind::Param(_))
                });
                for r in cv.roots.keys() {
                    let info = self.info(*r).clone();
                    if let RootKind::Param(i) = info.kind {
                        let res = self.param_result(*r, i, &info);
                        out.roots.insert(res, Rc::new(Vec::new()));
                    }
                }
                for v in vals.iter().flatten() {
                    out = out.join(&v.opaque());
                }
                out.via(&format!("the result of {who}"))
            }
        }
    }

    /// The root standing for what invoking parameter root `p` returns.
    fn param_result(&mut self, p: RootId, i: usize, info: &RootInfo) -> RootId {
        if let Some(r) = self.param_results.get(&p) {
            return *r;
        }
        let r = self.new_root(RootKind::ParamResult(i), &info.name, info.intro, info.ctx.clone());
        self.param_results.insert(p, r);
        r
    }

    /// What invoking a value returns, as far as known: its contract's result, or else
    /// anything it retains except a continuation (consumed by the call).
    fn invoked(&self, v: &Val) -> Val {
        match &v.call {
            Some(c) => c.ret.clone(),
            None => {
                let mut out = v.opaque();
                out.roots.retain(|r, _| self.info(*r).kind != RootKind::Continuation);
                out
            }
        }
    }

    fn list_call(&mut self, name: &str, args: &[Arg], open: Span) -> Val {
        let vals = self.args(args);
        let list = vals.first().cloned().flatten().unwrap_or_default();
        let f = vals.get(1).cloned().flatten().unwrap_or_default();
        // The callback runs once per item.
        if let Some(Arg::Expr(x)) = args.get(1) {
            self.reuse(&f, x.span, &format!("`List.{name}`"));
        }
        let _ = open;
        match name {
            "map" => {
                let item = list.opaque().via("an item");
                let result = match &f.call {
                    Some(c) if !c.params.is_empty() => {
                        let map = BTreeMap::from([(c.params[0], item)]);
                        c.ret.substitute(&map)
                    }
                    Some(c) => c.ret.clone(),
                    None => f.opaque().join(&item),
                };
                result.via("an item of the mapped list").opaque()
            }
            _ => Val::owned(),
        }
    }

    /// `receiver.Op(args)`: arguments move to the handler, which may retain them while
    /// it is installed (§6.4.2 "operation arguments"). The answer is owned.
    fn operation(&mut self, object: &Expr, op: &str, args: &[Arg], span: Span) -> Val {
        let receiver = self.receiver(object);
        let dest = self.handler_ctx(object, &receiver);
        // A placeholder makes this a partial application (§3.1): a closure retaining
        // the receiver and the supplied arguments, not a request.
        let partial = args.iter().any(|a| matches!(a, Arg::Hole(_)));
        let label = format!("the partial application of `{op}`");
        let mut out = if partial { receiver.via(&label).opaque() } else { Val::owned() };
        for a in args {
            if let Arg::Expr(x) = a {
                let v = self.expr(x);
                if partial {
                    self.reuse(&v, x.span, &label);
                    out = out.join(&v.opaque().via(&label));
                } else {
                    self.consume(&v, x.span, "Passing this operation argument");
                    self.transfer(&v, &dest, x.span, &format!("An argument of `{op}`"));
                }
            }
        }
        let _ = span;
        if partial {
            // Completing it is the request, whose answer is owned.
            out.call = Some(Rc::new(Callable::default()));
        }
        out
    }

    /// The context a handler for this receiver lives in: the installation of a local
    /// instance, or of a local `given` handling the effect; otherwise a handler outside
    /// the current function, which may outlive anything.
    fn handler_ctx(&self, object: &Expr, receiver: &Val) -> Ctx {
        for r in receiver.roots.keys() {
            let info = self.info(*r);
            if info.kind == RootKind::Instance {
                // The instance's state lives as long as its installation.
                return info.ctx.clone();
            }
        }
        if let ExprKind::Var(effect) = &object.kind {
            let base = self.frames.last().map_or(0, |f| f.with_base);
            for i in (base..self.withs.len()).rev() {
                if self.withs[i].effect.as_deref() == Some(effect.as_str()) {
                    let mut ctx = self.ctx();
                    ctx.withs.truncate(i + 1);
                    return ctx;
                }
            }
        }
        Ctx::default()
    }

    // --- plain data ---------------------------------------------------------------------

    /// Whether every value of `t` is owned data that cannot retain a tracked root.
    fn plain(&self, t: &Type, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        match &t.kind {
            TypeKind::Tuple(items) => items.iter().all(|t| self.plain(t, depth + 1)),
            TypeKind::Record { fields, rest } => {
                rest.is_none() && fields.iter().all(|f| self.plain(&f.ty, depth + 1))
            }
            TypeKind::Union(items) => items.iter().all(|t| self.plain(t, depth + 1)),
            TypeKind::Name { name, args } => match name.name.as_str() {
                "Int" | "Float" | "Bool" | "String" | "Unit" | "Never" | "Range" | "Stepped"
                | "Scalars" => true,
                "List" | "Option" | "Result" => args.iter().all(|t| self.plain(t, depth + 1)),
                n => {
                    if let Some(fields) = self.errors.get(n) {
                        return fields.iter().all(|t| self.plain(t, depth + 1));
                    }
                    match self.types.get(n) {
                        Some(TypeBody::Alias(body)) => {
                            args.is_empty() && self.plain(body, depth + 1)
                        }
                        Some(TypeBody::Union(alts)) => {
                            args.is_empty()
                                && alts.iter().all(|a| match a {
                                    telos_syntax::ast::Alternative::Ctor { fields, .. } => {
                                        fields.iter().all(|f| self.plain(&f.ty, depth + 1))
                                    }
                                    telos_syntax::ast::Alternative::Spread(t) => {
                                        self.plain(t, depth + 1)
                                    }
                                })
                        }
                        None => false,
                    }
                }
            },
            TypeKind::Hole | TypeKind::Fn { .. } | TypeKind::Spread(_) | TypeKind::Full { .. } => {
                false
            }
        }
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

fn is_upper(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
}

/// The declaration an implementation expression names: `counting_from(1)` or `log`.
fn handler_name(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Var(n) => Some(n),
        ExprKind::Call { callee, .. } => handler_name(callee),
        _ => None,
    }
}

/// Whether setup statements declare a `mut` (directly; nested blocks are expressions).
fn declares_mut(init: &[Stmt]) -> bool {
    init.iter().any(|s| matches!(&s.kind, StmtKind::Let { mutable: true, .. }))
}
