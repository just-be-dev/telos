//! Functions, implementations and machines: their scopes, failure boundaries and
//! clause checks.

use telos_core::{Severity, Span};
use telos_syntax::ast::{
    Completion, FnDecl, ImplDecl, ImplKind, MachineDecl, MachineState, Pattern, PatternKind, Stmt,
};

use super::canonical::BodyKind;
use super::coverage::{self, CoverageResult, format_pattern};
use super::{Boundary, Checker, CtorInfo, CtorKind, CtorSig, EffectSig, OpSig, Scope};
use crate::codes;
use crate::report::{Target, Wrap};
use crate::types::{RowId, Ty};

/// Options of a new failure boundary.
#[derive(Default)]
pub(super) struct BoundaryOpts {
    pub(super) no_layer: Option<String>,
    pub(super) dynamic: Option<String>,
    pub(super) row: Option<RowId>,
    pub(super) absence: super::data::Absence,
    pub(super) returns: bool,
    pub(super) capture: bool,
}

impl Checker<'_> {
    pub(super) fn push_boundary(&mut self, opts: BoundaryOpts) {
        let row = opts.row.unwrap_or_else(|| self.store.open_row());
        self.boundaries.push(Boundary {
            expected: None,
            row,
            fallible: false,
            no_layer: opts.no_layer,
            dynamic: opts.dynamic,
            absence: opts.absence,
            absence_sites: Vec::new(),
            reported_dynamic: false,
            tails: Vec::new(),
            returns: opts.returns,
            capture: opts.capture,
        });
    }

    /// Where a `return` or the absence exit of `expr?` goes: the innermost boundary that
    /// is not a capturing block (§8.4).
    pub(super) fn transfer_boundary(&mut self) -> Option<&mut Boundary> {
        self.boundaries.iter_mut().rev().find(|b| !b.capture)
    }

    pub(super) fn pop_boundary(&mut self) -> Boundary {
        self.boundaries.pop().expect("a boundary was pushed")
    }

    /// The failure boundary of a function or closure with an optional declared return type.
    pub(super) fn fn_boundary_opts(&self, name: &str, declared: Option<&Ty>) -> BoundaryOpts {
        let Some(d) = declared.map(|d| self.store.prune(d)) else {
            return BoundaryOpts {
                absence: super::data::Absence::Infer,
                ..BoundaryOpts::default()
            };
        };
        let absence = self.absence_target(&d);
        let opts = match d {
            Ty::Var(_) | Ty::Unknown => BoundaryOpts::default(),
            Ty::Result(_, row) => BoundaryOpts { row: Some(row), ..BoundaryOpts::default() },
            d => {
                let t = self.fmt(&d);
                BoundaryOpts {
                    no_layer: Some(format!(
                        "{name} fails, but its return type {t} has no error layer; declare Result<{t}, …>"
                    )),
                    ..BoundaryOpts::default()
                }
            }
        };
        BoundaryOpts { absence, ..opts }
    }

    pub(super) fn check_fn(&mut self, decl: &FnDecl, sig: &Ty) {
        let Ty::Fn(params, ret, req) = sig else { return };
        self.begin_rows(&decl.name.name, params, *req);
        self.type_params = self.fn_type_params.get(&decl.name.name).cloned().unwrap_or_default();
        self.effect_args_here =
            self.decl_effect_args.get(&decl.name.name).cloned().unwrap_or_default();
        let written = self.effect_args_here.clone();
        let saved_env = self.enter_body(
            &decl.name.name,
            decl.requires.as_ref(),
            &written,
            BodyKind::Fn,
            Some(decl.body.span),
        );
        let saved = std::mem::replace(&mut self.scope, Scope::root());
        self.push_req_frame(*req);
        let param_needs = self.decl_param_needs.get(&decl.name.name).cloned().unwrap_or_default();
        for (i, (p, ty)) in decl.params.iter().zip(params).enumerate() {
            let needs = param_needs.iter().find(|(k, _)| *k == i).map(|(_, n)| n.clone());
            self.define_value(&p.name.name, ty.clone(), needs.map(super::canonical::Needs::Fixed));
        }
        let declared = decl.ret.as_ref().map(|_| (**ret).clone());
        let full = match declared.as_ref().map(|d| self.store.prune(d)) {
            Some(Ty::Full(payload, row)) => Some((*payload, *row)),
            _ => None,
        };
        let opts = self.fn_boundary_opts(&decl.name.name, declared.as_ref());
        self.push_boundary(BoundaryOpts { returns: true, ..opts });
        self.boundaries.last_mut().expect("just pushed a return boundary").expected =
            declared.clone();
        self.current_full = full.as_ref().map(|(_, row)| row.clone());
        self.block(&decl.body, true);
        self.current_full = None;
        let boundary = self.pop_boundary();
        let name = decl.name.name.clone();
        let completed = if let Some((payload, _)) = &full {
            // `-> B ..R` (spec §5.8.1): each tail is a payload; the runtime adds the
            // layers of the call's evidence around it.
            for tail in &boundary.tails {
                let at = if tail.sites.is_empty() { decl.body.span } else { tail.span };
                if !matches!(self.store.prune(&tail.ty), Ty::Never | Ty::Unknown) {
                    let context = format!("{name} returns");
                    self.flow(codes::TYPE_MISMATCH, at, &context, &tail.ty, payload);
                    self.row_tails.push(tail.span);
                }
            }
            (**ret).clone()
        } else {
            self.complete(boundary, declared.as_ref(), &name, Target::Value, Some(decl.body.span))
        };
        if declared.is_none() {
            self.unify(codes::TYPE_MISMATCH, decl.span, "", &completed, ret);
        }
        self.pop_req_frame(&[(**ret).clone()]);
        self.end_rows(sig, decl.span);
        self.scope = saved;
        self.site_env = saved_env;
        self.type_params.clear();
        self.effect_args_here.clear();
    }

    // --- implementations -----------------------------------------------------------------------

    fn handler_scope(&mut self, params: &[telos_syntax::ast::Param], sig: &Ty) -> Scope {
        let mut scope = Scope::root();
        if let Ty::Handler(h) = sig {
            for (p, ty) in params.iter().zip(&h.params) {
                scope.define(&p.name.name, ty.clone(), false);
            }
        }
        scope
    }

    /// The setup statements of an `impl` or machine. Their failures go to the function
    /// that installs it (§6.1.8: installation can fail; §6.5: a failure in setup or
    /// `initial` skips the left operand), so they are collected in the declaration's
    /// setup failure set, which each `given` raises at its installation.
    fn setup(&mut self, stmts: &[Stmt], name: &str) {
        let row = self.setup_fails.get(name).copied();
        self.push_boundary(BoundaryOpts { row, ..BoundaryOpts::default() });
        for stmt in stmts {
            self.stmt(stmt, false);
        }
        self.pop_boundary();
    }

    fn effect_of(&mut self, kind: &str, name: &str, effect: &str, span: Span) -> Option<EffectSig> {
        let found = self.effect_here(effect, span);
        if found.is_none() {
            let message = format!("{kind} {name} is for unknown effect {effect}");
            self.error(codes::UNKNOWN_EFFECT, message, span);
        }
        found
    }

    fn clause_op(
        &mut self,
        effect: &EffectSig,
        op: &str,
        patterns: usize,
        span: Span,
    ) -> Option<OpSig> {
        let Some(sig) = effect.op(op).cloned() else {
            let message = format!("{} has no operation {op}", effect.name);
            self.error(codes::UNKNOWN_OPERATION, message, span);
            return None;
        };
        if patterns != sig.params.len() {
            let message = format!(
                "Clause {op} has {patterns} patterns but {}.{op} takes {} arguments",
                effect.name,
                sig.params.len()
            );
            self.error(codes::ARITY, message, span);
            return None;
        }
        Some(sig)
    }

    /// The failure boundary of a returning clause for `op`.
    fn clause_boundary(&self, op: &OpSig, owner: &str) -> BoundaryOpts {
        match self.store.prune(&op.answer) {
            Ty::Result(_, row) => BoundaryOpts { row: Some(row), ..BoundaryOpts::default() },
            _ => BoundaryOpts {
                no_layer: Some(format!(
                    "The {} clause of {owner} fails, but {} declares no error",
                    op.name, op.name
                )),
                ..BoundaryOpts::default()
            },
        }
    }

    pub(super) fn check_impl(&mut self, decl: &ImplDecl, sig: &Ty) {
        let name = decl.name.name.clone();
        self.type_params = self.fn_type_params.get(&name).cloned().unwrap_or_default();
        self.effect_args_here = self.decl_effect_args.get(&name).cloned().unwrap_or_default();
        let fresh_scope = self.handler_scope(&decl.params, sig);
        let saved = std::mem::replace(&mut self.scope, fresh_scope);
        self.push_req_frame(handler_deps(sig));
        let mut answers = Vec::new();
        if decl.row.is_some()
            && let Some((_, args)) = self.effect_args_here.first()
            && let [arg] = args.as_slice()
            && let Ty::Interface(n, keys) = self.store.prune(arg)
        {
            self.selected_effect = Some((n, keys));
        }
        // Clause patterns use the head even when the prerequisites have the same interface.
        let all = self.effect_args_here.clone();
        self.effect_args_here.truncate(1);
        let effect = self.effect_of("impl", &name, &decl.effect.name, decl.span);
        self.effect_args_here = all;
        // The header's own arguments are first; in the clauses a request of the same
        // effect goes to the prerequisite (the clauses run outside the installation).
        let mut prereqs = self.effect_args_here.clone();
        if !prereqs.is_empty() {
            prereqs.remove(0);
        }
        let infer_members =
            decl.row.as_ref().is_some_and(|r| r.member != telos_syntax::ast::RowMember::Field)
                && telos_syntax::ast::Requires::bound(decl.requires.as_ref()).is_none();
        if !self.effect_args_here.is_empty()
            && (infer_members || prereqs.iter().any(|(e, _)| *e == decl.effect.name))
        {
            self.effect_args_here.remove(0);
        }
        // An implementation without `requires` infers its dependencies; its requests are
        // resolved where it is checked, like a function's body.
        let kind = if decl.kind == ImplKind::Canonical {
            BodyKind::Canonical
        } else {
            BodyKind::Installer
        };
        let saved_env = self.enter_body(&name, decl.requires.as_ref(), &prereqs, kind, None);
        if infer_members {
            self.site_env.inferred_owner = Some(name.clone());
        }
        self.setup(&decl.init, &name);
        if let Some(effect) = effect {
            answers = self.impl_clauses(decl, sig, &effect);
        }
        self.selected_effect = None;
        self.site_env.entry = None;
        if let Some(completion) = &decl.completion {
            answers.push(self.completion_clause(completion, sig, &name));
        }
        self.site_env = saved_env;
        self.pop_req_frame(&answers);
        self.scope = saved;
        self.type_params.clear();
        self.effect_args_here.clear();
    }

    /// `return(pattern) => body`: the pattern takes the handled expression's value
    /// (the handler's `input`) and must be irrefutable; the body is the installation's
    /// answer. Runs once, after the handled expression completes normally and outside
    /// the handler's own evidence, so a failure in it propagates to the installer.
    fn completion_clause(&mut self, c: &Completion, sig: &Ty, name: &str) -> Ty {
        let (input, answer) = match sig {
            Ty::Handler(h) => (
                h.input.clone().unwrap_or_else(|| self.store.fresh()),
                h.answer.clone().unwrap_or_else(|| self.store.fresh()),
            ),
            _ => (self.store.fresh(), self.store.fresh()),
        };
        self.scope.push();
        let ok = self.pattern(&c.pattern, &input);
        if self.check_binders(std::slice::from_ref(&c.pattern), c.span) && ok {
            self.irrefutable(&c.pattern, &input, &format!("The completion pattern of impl {name}"));
        }
        self.push_boundary(BoundaryOpts {
            dynamic: Some(format!(
                "A failure in the completion clause of {name} propagates to the function that installs it; that destination is not checked"
            )),
            ..BoundaryOpts::default()
        });
        self.context = self.literal_context(&answer);
        let body = self.expr(&c.body);
        self.pop_boundary();
        let context = format!("The completion clause of {name}");
        self.flow(codes::TYPE_MISMATCH, c.body.anchor(), &context, &body, &answer);
        self.scope.pop();
        body
    }

    /// Check the clauses; returns the types of the values they answer with.
    fn impl_clauses(&mut self, decl: &ImplDecl, sig: &Ty, effect: &EffectSig) -> Vec<Ty> {
        let mut answers = Vec::new();
        let name = &decl.name.name;
        let answer = match sig {
            Ty::Handler(h) => h.answer.clone(),
            _ => None,
        };
        let mut by_op: Vec<(String, Vec<usize>, bool)> = Vec::new();
        for (i, clause) in decl.clauses.iter().enumerate() {
            let Some(op) =
                self.clause_op(effect, &clause.op.name, clause.patterns.len(), clause.span)
            else {
                continue;
            };
            self.scope.push();
            // Incoming evidence of a clause is captured where its body starts.
            self.site_env.entry = Some(clause.body.span);
            let mut ok = true;
            for (p, ty) in clause.patterns.iter().zip(&op.params) {
                ok &= self.pattern(p, ty);
            }
            let mut binders = clause.patterns.clone();
            if let Some(k) = &clause.resume
                && k.name != "_"
            {
                binders.push(telos_syntax::ast::Pattern {
                    kind: telos_syntax::ast::PatternKind::Bind(k.clone()),
                    span: k.span,
                });
            }
            self.check_binders(&binders, clause.span);
            if let Some(resume) = &clause.resume {
                let result = answer.clone().unwrap_or_else(|| self.store.fresh());
                let continuation = self.store.pure_fn(vec![op.answer.clone()], result.clone());
                if resume.name != "_" {
                    self.scope.define(&resume.name, continuation, false);
                }
                self.push_boundary(BoundaryOpts {
                    dynamic: Some(format!(
                        "A failure in the {} clause with an explicit continuation propagates to the function that installs {name}; that destination is not checked",
                        op.name
                    )),
                    ..BoundaryOpts::default()
                });
                self.context = self.literal_context(&result);
                let body = self.expr(&clause.body);
                self.pop_boundary();
                let context = format!("The {} clause", op.name);
                self.flow(codes::TYPE_MISMATCH, clause.body.anchor(), &context, &body, &result);
                answers.push(body);
            } else {
                let opts = self.clause_boundary(&op, &format!("impl {name}"));
                self.push_boundary(opts);
                self.boundaries.last_mut().expect("just pushed a clause boundary").expected =
                    self.literal_context(&op.answer);
                self.tail(&clause.body);
                let boundary = self.pop_boundary();
                let what = format!("The {} clause of impl {name} answers", op.name);
                self.complete(boundary, Some(&op.answer), &what, Target::Value, None);
                answers.push(op.answer.clone());
            }
            self.scope.pop();
            match by_op.iter_mut().find(|(n, ..)| *n == op.name) {
                Some((_, rows, all_ok)) => {
                    rows.push(i);
                    *all_ok &= ok;
                }
                None => by_op.push((op.name.clone(), vec![i], ok)),
            }
        }
        for op in &effect.ops {
            let Some((_, rows, ok)) = by_op.iter().find(|(n, ..)| *n == op.name) else {
                if !decl.clauses.iter().any(|c| c.op.name == op.name) {
                    let message = format!(
                        "impl {name} has no clause for {}.{}; performing it under this implementation fails at run time",
                        effect.name, op.name
                    );
                    self.error(codes::HANDLER, message, decl.span);
                }
                continue;
            };
            if !ok {
                continue;
            }
            let rows: Vec<Vec<&Pattern>> =
                rows.iter().map(|&i| decl.clauses[i].patterns.iter().collect()).collect();
            let spans: Vec<Span> =
                rows_spans(decl, rows.len(), by_op.iter().find(|(n, ..)| *n == op.name));
            self.impl_coverage(
                &rows,
                &op.params,
                &spans,
                &format!("impl {name}"),
                &format!("{}.{}", effect.name, op.name),
                decl.span,
            );
        }
        answers
    }

    /// Report `pattern` unless it matches every value of `ty`.
    pub(super) fn irrefutable(&mut self, pattern: &Pattern, ty: &Ty, place: &str) {
        let rows = vec![vec![pattern]];
        let known = self.known_rows(std::slice::from_ref(ty));
        let columns = std::slice::from_ref(ty);
        match self.exhaustiveness(&rows, &[], columns, pattern.span, &known, false, &[]) {
            Ok(r) => {
                if let Some(missing) = r.missing {
                    let message = format!(
                        "{place} must be irrefutable, but {} does not match {}",
                        format_pattern(pattern),
                        missing.join(", ")
                    );
                    self.error(codes::PATTERN, message, pattern.span);
                }
            }
            Err(reason) => self.error(codes::PATTERN, reason, pattern.span),
        }
    }

    /// Usefulness and exhaustiveness of one operation's clauses (§2.3.4). `Int` and
    /// `String` literals that leave values uncovered are a warning: they fail at dispatch.
    fn impl_coverage(
        &mut self,
        rows: &[Vec<&Pattern>],
        columns: &[Ty],
        spans: &[Span],
        place: &str,
        request: &str,
        span: Span,
    ) {
        let known = self.known_rows(columns);
        let strict = match self.exhaustiveness(rows, &[], columns, span, &known, false, &[]) {
            Ok(r) => r,
            Err(reason) => return self.error(codes::PATTERN, reason, span),
        };
        if let Some(&first) = strict.unreachable.first() {
            let message =
                format!("{place}: this clause is unreachable; earlier clauses match first");
            self.error(codes::UNREACHABLE, message, spans.get(first).copied().unwrap_or(span));
        }
        let Some(missing) = strict.missing else { return };
        let args =
            if missing.is_empty() { String::new() } else { format!("({})", missing.join(", ")) };
        let lenient: Result<CoverageResult, String> =
            self.exhaustiveness(rows, &[], columns, span, &known, true, &[]);
        if lenient.is_ok_and(|r| r.missing.is_some()) {
            self.error(
                codes::NON_EXHAUSTIVE,
                format!("{place} does not handle {request}{args}"),
                span,
            );
        } else {
            let message = format!(
                "{place} does not handle {request}{args}; literal patterns leave values to fail at dispatch"
            );
            self.report(codes::NON_EXHAUSTIVE, Severity::Warning, message, Some(span));
        }
    }

    // --- machines --------------------------------------------------------------------------------

    pub(super) fn check_machine(&mut self, decl: &MachineDecl, sig: &Ty) {
        let name = decl.name.name.clone();
        let fresh_scope = self.handler_scope(&decl.params, sig);
        let saved_scope = std::mem::replace(&mut self.scope, fresh_scope);
        let saved_env =
            self.enter_body(&name, decl.requires.as_ref(), &[], BodyKind::Installer, None);
        self.push_req_frame(handler_deps(sig));
        self.setup(&decl.init, &name);
        let state = match &decl.state {
            MachineState::Cases(_) => Ty::State(name.clone()),
            MachineState::Type(t) => self.at_site(decl.span, |c| c.resolve(t)),
        };
        let mut ctors = self.base.clone();
        let mut states = Vec::new();
        if let MachineState::Cases(cases) = &decl.state {
            for c in cases {
                let fields = self.at_site(decl.span, |this| this.param_types(&c.fields));
                if c.fields.iter().any(|f| f.ty.is_none()) {
                    let message = format!(
                        "State {} of machine {name}: every field needs a type",
                        c.name.name
                    );
                    self.error(codes::UNKNOWN_TYPE, message, c.span);
                }
                let info = CtorInfo { family: format!("machine {name}"), arity: fields.len() };
                let value = if fields.is_empty() {
                    state.clone()
                } else {
                    self.store.pure_fn(fields.clone(), state.clone())
                };
                self.scope.define(&c.name.name, value, false);
                ctors.retain(|(n, _)| *n != c.name.name);
                let kind = CtorKind::State { fields, state: state.clone() };
                ctors.push((c.name.name.clone(), CtorSig { info, kind }));
                states.push(c.name.name.clone());
            }
        }
        let saved_ctors = std::mem::replace(&mut self.ctors, ctors);
        let row = self.setup_fails.get(&name).copied();
        self.push_boundary(BoundaryOpts { row, ..BoundaryOpts::default() });
        self.context = self.literal_context(&state);
        let initial = self.expr(&decl.initial);
        self.pop_boundary();
        let context = format!("machine {name}: initial");
        self.flow(codes::MACHINE, decl.initial.anchor(), &context, &initial, &state);
        if let Some(effect) = self.effect_of("machine", &name, &decl.effect.name, decl.span) {
            self.machine_clauses(decl, &effect, &state, &states);
        }
        // Replies are declared operation answers; the state stays inside the machine.
        self.pop_req_frame(&[]);
        self.ctors = saved_ctors;
        self.scope = saved_scope;
        self.site_env = saved_env;
    }

    fn machine_clauses(
        &mut self,
        decl: &MachineDecl,
        effect: &EffectSig,
        state: &Ty,
        states: &[String],
    ) {
        let name = &decl.name.name;
        let where_ = format!("machine {name}");
        let mut structural_ok = true;
        let mut ops: Vec<Option<OpSig>> = Vec::new();
        for clause in &decl.clauses {
            let op = self.clause_op(effect, &clause.op.name, clause.patterns.len(), clause.span);
            ops.push(op.clone());
            let Some(op) = op else {
                structural_ok = false;
                continue;
            };
            self.scope.push();
            let mut ok = self.pattern(&clause.state, state);
            for (p, ty) in clause.patterns.iter().zip(&op.params) {
                ok &= self.pattern(p, ty);
            }
            if !states.is_empty() {
                for alt in coverage::top_alternatives(&clause.state) {
                    match &alt.kind {
                        // An unknown constructor was reported by the pattern check.
                        PatternKind::Ctor { name: ctor, .. }
                            if !states.contains(&ctor.name)
                                && super::find_ctor(&self.ctors, &ctor.name).is_some() =>
                        {
                            let message = format!("{} is not a state of {where_}", ctor.name);
                            self.error(codes::MACHINE, message, clause.span);
                            ok = false;
                        }
                        PatternKind::Ctor { .. } | PatternKind::Wild | PatternKind::Bind(_) => {}
                        _ => {
                            let message =
                                format!("{where_}: a state pattern names a state or is _");
                            self.error(codes::MACHINE, message, clause.span);
                            ok = false;
                        }
                    }
                }
            }
            let all: Vec<Pattern> = std::iter::once(clause.state.clone())
                .chain(clause.patterns.iter().cloned())
                .collect();
            ok &= self.check_binders_as(codes::MACHINE, &all, clause.span);
            structural_ok &= ok;
            let opts = self.clause_boundary(&op, &where_);
            self.push_boundary(opts);
            self.context = self.transition_context(&op, state);
            let body = self.expr(&clause.body);
            self.pop_boundary();
            self.transition(name, &op, state, &body, clause.body.span, clause.body.anchor());
            self.scope.pop();
        }
        if !structural_ok {
            return;
        }
        for op in &effect.ops {
            let clauses: Vec<usize> = decl
                .clauses
                .iter()
                .enumerate()
                .filter(|(i, c)| c.op.name == op.name && ops[*i].is_some())
                .map(|(i, _)| i)
                .collect();
            if clauses.is_empty() {
                let message = format!("{where_} has no clause for {}.{}", effect.name, op.name);
                self.error(codes::NON_EXHAUSTIVE, message, decl.span);
                continue;
            }
            let rows: Vec<Vec<&Pattern>> = clauses
                .iter()
                .map(|&i| {
                    let c = &decl.clauses[i];
                    std::iter::once(&c.state).chain(c.patterns.iter()).collect()
                })
                .collect();
            let ctors = self.ctor_infos(&self.ctors.clone());
            let result = match coverage::analyze(&rows, &[], &ctors, &self.widths, true) {
                Ok(r) => r,
                Err(reason) => {
                    self.error(codes::PATTERN, reason, decl.clauses[clauses[0]].span);
                    continue;
                }
            };
            if let Some(&first) = result.unreachable.first() {
                let clause = &decl.clauses[clauses[first]];
                let described = if clause.group.is_some() {
                    format!(
                        "{} clause in the group {} {{…}}",
                        clause.op.name,
                        format_pattern(&clause.state)
                    )
                } else {
                    format!("{} clause", clause.op.name)
                };
                let message = format!(
                    "{where_}: this {described} is unreachable; earlier clauses match first"
                );
                self.error(codes::UNREACHABLE, message, clause.span);
            }
            if let Some(missing) = result.missing {
                let mut parts = missing.into_iter();
                let state = parts.next().unwrap_or_else(|| "_".into());
                let args: Vec<String> = parts.collect();
                let request = if args.is_empty() {
                    format!("{}.{}", effect.name, op.name)
                } else {
                    format!("{}.{}({})", effect.name, op.name, args.join(", "))
                };
                let message = format!("{where_} does not handle {request} in state {state}");
                self.error(codes::NON_EXHAUSTIVE, message, decl.span);
            }
        }
    }

    /// §6.5: a clause's value is the next state when the declared success payload
    /// (§8.3.1: under at most one `Result`, then at most one `Option`) is `Unit`, and
    /// `(next state, reply)` otherwise. The rule keys on the declaration, never on the
    /// shape of the value, so a state that is itself a tuple is still just the state.
    /// The reply completes the answer as a return does (§8.3.2).
    fn transition(
        &mut self,
        machine: &str,
        op: &OpSig,
        state: &Ty,
        body: &Ty,
        span: Span,
        at: Span,
    ) {
        let answer = self.store.prune(&op.answer);
        let mut payload = match &answer {
            Ty::Result(ok, _) => self.store.prune(ok),
            other => other.clone(),
        };
        if let Ty::Option(item) = &payload {
            payload = self.store.prune(item);
        }
        let what = format!("{machine}: the {} clause", op.name);
        let b = self.store.prune(body);
        if matches!(b, Ty::Never | Ty::Unknown) {
            return;
        }
        if matches!(payload, Ty::Unit) {
            // Ordinary compatibility with the state type decides; the trial store keeps
            // a failed attempt from binding anything.
            let mut trial = self.store.clone();
            if trial.flow(body, state).is_ok() {
                self.store = trial;
                return;
            }
            // A pair whose first item is a state reads as `(next state, reply)` written
            // for an operation without a reply: say so rather than report the mismatch.
            if let Ty::Tuple(items) = &b
                && let [first, _] = items.as_slice()
                && self.store.clone().flow(first, state).is_ok()
            {
                let message = format!(
                    "{what} must return the next state, not a pair; {} has no reply",
                    op.name
                );
                self.error(codes::MACHINE, message, at);
                return;
            }
            self.flow(
                codes::MACHINE,
                at,
                &format!("{what} must return the next state"),
                body,
                state,
            );
            return;
        }
        let next = self.store.fresh();
        let reply = self.store.fresh();
        let pair = Ty::tuple(vec![next.clone(), reply.clone()]);
        // A bare state where a pair is required: name the missing reply rather than
        // report a mismatch inside a state that happens to be a tuple.
        let mut trial = self.store.clone();
        let pairs = trial.unify(body, &pair).is_ok() && trial.flow(&next, state).is_ok();
        if !pairs
            && (!matches!(b, Ty::Tuple(_) | Ty::Var(_))
                || self.store.clone().flow(body, state).is_ok())
        {
            let message = format!("{what} must return (next state, reply), got {}", self.fmt(&b));
            self.error(codes::MACHINE, message, at);
            return;
        }
        if !self.unify(
            codes::MACHINE,
            at,
            &format!("{what} must return (next state, reply)"),
            body,
            &pair,
        ) {
            return;
        }
        self.flow(codes::MACHINE, at, &format!("{what}: the next state"), &next, state);
        self.reply(&what, &answer, &reply, span, at);
    }

    /// §6.5: the reply is the plain success payload `T` of the declared answer (§8.3.1),
    /// and the clause's `Ok`/`Some` layers are inserted for it. The rule keys on the
    /// declaration, so an already wrapped `Ok(…)` or `Some(…)` is not a reply unless `T`
    /// itself is a result or option.
    fn reply(&mut self, what: &str, answer: &Ty, reply: &Ty, span: Span, at: Span) {
        let (payload, wrap) = match self.store.prune(answer) {
            Ty::Result(ok, _) => match self.store.prune(&ok) {
                Ty::Option(item) => ((*item).clone(), Some(Wrap::OkSome)),
                ok => (ok, Some(Wrap::Ok)),
            },
            Ty::Option(item) => ((*item).clone(), Some(Wrap::Some)),
            other => (other, None),
        };
        let r = self.store.prune(reply);
        let p = self.store.prune(&payload);
        let wrapped = match (&r, &p) {
            (Ty::Result(..), Ty::Result(..) | Ty::Var(_)) => None,
            (Ty::Result(..), _) => Some("Ok(…)"),
            (Ty::Option(..), Ty::Option(..) | Ty::Var(_)) => None,
            (Ty::Option(..), _) => Some("Some(…) or None"),
            _ => None,
        };
        if let Some(layer) = wrapped {
            let message = format!(
                "{what} must write the reply itself, not {layer}; the answer is wrapped for it"
            );
            self.error(codes::TYPE_MISMATCH, message, at);
            return;
        }
        if self.flow(codes::TYPE_MISMATCH, at, &format!("{what}: the reply"), reply, &payload)
            && let Some(wrap) = wrap
        {
            self.insert(span, wrap, Target::Reply);
        }
    }
}

/// The row of what a handler's setup and clauses require.
fn handler_deps(sig: &Ty) -> crate::requirements::ReqId {
    match sig {
        Ty::Handler(h) => h.deps,
        _ => unreachable!("handlers have handler types"),
    }
}

/// The spans of an operation's clauses, in the order of `rows`.
fn rows_spans(decl: &ImplDecl, n: usize, entry: Option<&(String, Vec<usize>, bool)>) -> Vec<Span> {
    entry.map_or_else(
        || vec![decl.span; n],
        |(_, rows, _)| rows.iter().map(|&i| decl.clauses[i].span).collect(),
    )
}
