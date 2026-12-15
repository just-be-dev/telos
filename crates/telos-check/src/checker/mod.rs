//! The checker: a port of `src/check/checker.ts`, split by concern.
//!
//! - this module: state, diagnostics, declarations, annotations and declaration groups;
//! - [`body`]: functions, implementations and machines;
//! - [`expr`]: statements and expressions;
//! - [`complete`]: the completions of §8.3.2 and return-type inference of §8.3.3;
//! - [`pattern`]: pattern typing and binders;
//! - [`coverage`]: usefulness and exhaustiveness (§2.3.4);
//! - [`data`]: type declarations, records, tagged unions and absence (§2.3).
//!
//! Typing is Hindley–Milner with let-generalization of top-level functions, `impl`s and
//! machines, checked in dependency order one strongly connected group at a time, plus
//! error rows for `Result` and failures (§8).

mod body;
mod complete;
mod coverage;
mod data;
mod expr;
mod pattern;
mod rows;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use telos_core::{Code, Diagnostic, Phase, Severity, Span};
use telos_syntax::ast::{
    Decl, EffectDecl, ErrorDecl, ErrorSetDecl, Expr, ExprKind, FnDecl, ImplDecl, MachineDecl,
    OpCase, Param, Program, Stmt, StmtKind, Type, TypeDecl, TypeKind,
};

use crate::codes;
use crate::report::{CheckReport, DeclKind, Elaboration, Insertion, Signature, Status};
use crate::requirements::{HEAP, Origin, ReqId};
use crate::types::{HandlerTy, Mismatch, RowId, Scheme, Store, Ty};

// --- scopes ------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Binding {
    ty: Ty,
    mutable: bool,
    /// The cell token (`Heap#n`) of a `mut` binding.
    cell: Option<String>,
    /// The function nesting depth of the binding: a closure deeper than its cell
    /// captures it.
    depth: usize,
}

/// Lexical scopes as a stack of frames. A function or handler body starts a new stack.
#[derive(Debug, Default)]
struct Scope {
    frames: Vec<HashMap<String, Binding>>,
    /// The closure nesting depth here: 0 in a declaration's body.
    depth: usize,
}

impl Scope {
    fn root() -> Self {
        Self { frames: vec![HashMap::new()], depth: 0 }
    }

    fn lookup(&self, name: &str) -> Option<&Binding> {
        self.frames.iter().rev().find_map(|f| f.get(name))
    }

    fn define(&mut self, name: &str, ty: Ty, mutable: bool) {
        if name == "_" {
            return;
        }
        self.bind(name, Binding { ty, mutable, cell: None, depth: self.depth });
    }

    fn bind(&mut self, name: &str, binding: Binding) {
        if name == "_" {
            return;
        }
        if let Some(frame) = self.frames.last_mut() {
            frame.insert(name.to_owned(), binding);
        }
    }

    fn push(&mut self) {
        self.frames.push(HashMap::new());
    }

    fn pop(&mut self) {
        self.frames.pop();
    }
}

// --- constructors ----------------------------------------------------------------------------

/// The structural family a constructor belongs to, for coverage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CtorInfo {
    pub(crate) family: String,
    pub(crate) arity: usize,
}

pub(crate) const RESULT_FAMILY: &str = "Result";
pub(crate) const OPTION_FAMILY: &str = "Option";
pub(crate) const ERROR_FAMILY: &str = "error";

#[derive(Clone, Debug)]
enum CtorKind {
    Ok,
    Err,
    Some,
    None,
    /// A declared error: matched against error rows.
    Error(String),
    /// A constructor of a declared tagged union: its identity.
    Union {
        owner: String,
        name: String,
    },
    /// A machine state with its field types and the state type.
    State {
        fields: Vec<Ty>,
        state: Ty,
    },
}

/// A constructor usable in patterns.
#[derive(Clone, Debug)]
struct CtorSig {
    info: CtorInfo,
    kind: CtorKind,
}

type Ctors = Vec<(String, CtorSig)>;

fn find_ctor<'a>(ctors: &'a Ctors, name: &str) -> Option<&'a CtorSig> {
    ctors.iter().find(|(n, _)| n == name).map(|(_, s)| s)
}

// --- boundaries --------------------------------------------------------------------------------

/// A normally completing tail of a completion destination (§8.3.2).
#[derive(Clone, Debug)]
struct Tail {
    span: Span,
    ty: Ty,
    /// The tail `if`s and `match` arms it is a branch of, outermost first.
    sites: Vec<TailSite>,
}

/// A branching expression in return position that a tail passes through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TailSite {
    /// The `if` or `match` (identifies the site).
    key: Span,
    /// Where a disagreement between its branches is reported: the `if`, or the arm's
    /// body.
    at: Span,
    kind: SiteKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SiteKind {
    If,
    Arm,
}

/// Where a failure (a bare error or the failure path of `!`) goes: the nearest
/// function, closure or returning operation clause (§8.1).
#[derive(Debug)]
struct Boundary {
    row: RowId,
    fallible: bool,
    /// Set when failing here is an error: the destination has no error layer.
    no_layer: Option<String>,
    /// Set when the destination is only known at run time (setup, `initial`, `with resume`).
    dynamic: Option<String>,
    reported_dynamic: bool,
    /// Whether `expr?` may exit here with absence (§2.3.1).
    absence: data::Absence,
    /// The tails collected for completion; only destinations collect them.
    tails: Vec<Tail>,
    /// A `return` here completes the body like a tail: a function, closure or
    /// returning clause body.
    returns: bool,
}

// --- signatures ----------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct OpSig {
    name: String,
    params: Vec<Ty>,
    answer: Ty,
}

#[derive(Clone, Debug)]
struct EffectSig {
    name: String,
    ops: Vec<OpSig>,
}

impl EffectSig {
    fn op(&self, name: &str) -> Option<&OpSig> {
        self.ops.iter().find(|o| o.name == name)
    }
}

/// A declaration checked in a group.
#[derive(Clone, Copy)]
enum Checked<'p> {
    Fn(&'p FnDecl),
    Impl(&'p ImplDecl),
    Machine(&'p MachineDecl),
}

impl<'p> Checked<'p> {
    fn name(self) -> &'p str {
        match self {
            Self::Fn(d) => &d.name.name,
            Self::Impl(d) => &d.name.name,
            Self::Machine(d) => &d.name.name,
        }
    }

    fn span(self) -> Span {
        match self {
            Self::Fn(d) => d.span,
            Self::Impl(d) => d.span,
            Self::Machine(d) => d.span,
        }
    }

    fn params(self) -> &'p [Param] {
        match self {
            Self::Fn(d) => &d.params,
            Self::Impl(d) => &d.params,
            Self::Machine(d) => &d.params,
        }
    }
}

/// A declaration that names a global.
#[derive(Clone, Copy)]
enum Global<'p> {
    Effect(&'p EffectDecl),
    Error(&'p ErrorDecl),
    /// A named error set (§8.5): a transparent alias, neither a value nor a pattern.
    ErrorSet(&'p ErrorSetDecl),
    Checked(Checked<'p>),
}

/// The declarations that name globals: the source declarations, with an inline machine
/// effect placed just before its machine.
fn declarations_in_scope(program: &Program) -> Vec<(&str, Span, Global<'_>)> {
    let mut out = Vec::new();
    for decl in &program.decls {
        let global = match decl {
            Decl::Effect(d) => Global::Effect(d),
            Decl::Error(d) => Global::Error(d),
            Decl::ErrorSet(d) => Global::ErrorSet(d),
            Decl::Fn(d) => Global::Checked(Checked::Fn(d)),
            Decl::Impl(d) => Global::Checked(Checked::Impl(d)),
            // Types live in their own namespace ([`Checker::declare_types`]).
            Decl::Type(_) => continue,
            Decl::Machine(d) => {
                if let Some(inline) = &d.inline_effect {
                    out.push((inline.name.as_str(), inline.span, Global::Effect(inline)));
                }
                Global::Checked(Checked::Machine(d))
            }
        };
        out.push((decl.name().as_str(), decl.span(), global));
    }
    out
}

// --- the checker -----------------------------------------------------------------------------------

pub(crate) struct Checker<'p> {
    program: &'p Program,
    store: Store,
    diags: Vec<Diagnostic>,
    seen: HashSet<(Code, Severity, String, Option<Span>)>,
    decls: BTreeMap<String, Global<'p>>,
    /// Declaration order of `decls`, for deterministic iteration.
    order: Vec<String>,
    effects: BTreeMap<String, EffectSig>,
    errors: BTreeMap<String, Vec<Ty>>,
    globals: BTreeMap<String, Scheme>,
    /// `Ok`, `Err`, `Some`, `None` and declared errors.
    base: Ctors,
    /// The constructors patterns can use here: `base`, plus states inside a machine.
    ctors: Ctors,
    scope: Scope,
    boundaries: Vec<Boundary>,
    /// Comparisons of values whose type was still unknown; checked at the end of a group.
    deferred_compare: Vec<(Ty, Span)>,
    /// Completions decided for a tail of a type variable (§8.3.3), checked at the end
    /// of the group: they stand only if the variable is still generic there.
    deferred_generic: Vec<Deferred>,
    /// `.Op` selections on a receiver of unknown effect, checked at the end of the group.
    deferred_receivers: Vec<Deferred>,
    /// The failures of each `impl`'s or machine's setup (and machine `initial`), by
    /// declaration name: they propagate to the function that installs it (§6.1.8, §6.5).
    setup_fails: HashMap<String, RowId>,
    /// Installations checked against a setup failure set that was still open (the
    /// declaration is in the same group); re-checked at the end of the group.
    deferred_setup: Vec<DeferredSetup>,
    insertions: Vec<Insertion>,
    /// Named error sets (§8.5), expanded to their member errors.
    error_sets: BTreeMap<String, Vec<String>>,
    /// The failure rows of the block `catch`es being checked, innermost last, with the
    /// number of boundaries outside each: a failure goes to the innermost one inside
    /// the current boundary (§8.4).
    catches: Vec<(usize, RowId)>,
    /// The requirement frames of the bodies being checked, innermost last.
    req_frames: Vec<rows::ReqFrame>,
    /// Numbers cell tokens.
    cells: usize,
    /// Where diagnostics about the annotation being resolved are located: the
    /// declaration, operation case, statement or closure that writes it (see
    /// [`Checker::at_site`]).
    type_site: Option<Span>,
    /// The tail sites around the expression being checked in return position.
    tail_sites: Vec<TailSite>,
    /// `type` declarations by name.
    types: BTreeMap<String, &'p TypeDecl>,
    /// The parameters of the type declaration being resolved.
    type_params: HashMap<String, Ty>,
    /// The aliases being expanded, to reject cycles.
    expanding: Vec<String>,
    /// The loops around the expression being checked, innermost last; a closure body
    /// starts with none (§2.2: a transfer does not cross a function).
    loops: Vec<LoopCtx>,
    /// The expected type of the lambda about to be checked, from the parameter of the
    /// function it is passed to: its unannotated parameters take theirs.
    lambda_hint: Option<Ty>,
}

/// A decision taken while a type variable was undetermined, re-examined when its
/// declaration group is generalized.
struct Deferred {
    ty: Ty,
    message: String,
    at: Span,
}

/// An installation whose setup failures were taken as `names` while the set could
/// still grow.
struct DeferredSetup {
    row: RowId,
    names: BTreeSet<String>,
    message: String,
    at: Span,
}

/// A loop a `break` or `continue` can target.
struct LoopCtx {
    /// `loop`, whose `break` may carry a value; `while` and `for` complete with `()`.
    carries_value: bool,
    /// The join of the break values so far, `Never` before the first.
    ty: Ty,
}

impl<'p> Checker<'p> {
    pub(crate) fn new(program: &'p Program) -> Self {
        Self {
            program,
            store: Store::default(),
            diags: Vec::new(),
            seen: HashSet::new(),
            decls: BTreeMap::new(),
            order: Vec::new(),
            effects: BTreeMap::new(),
            errors: BTreeMap::new(),
            globals: BTreeMap::new(),
            base: Vec::new(),
            ctors: Vec::new(),
            scope: Scope::root(),
            boundaries: Vec::new(),
            deferred_compare: Vec::new(),
            deferred_generic: Vec::new(),
            deferred_receivers: Vec::new(),
            setup_fails: HashMap::new(),
            deferred_setup: Vec::new(),
            insertions: Vec::new(),
            error_sets: BTreeMap::new(),
            catches: Vec::new(),
            req_frames: Vec::new(),
            cells: 0,
            type_site: None,
            tail_sites: Vec::new(),
            types: BTreeMap::new(),
            type_params: HashMap::new(),
            expanding: Vec::new(),
            loops: Vec::new(),
            lambda_hint: None,
        }
    }

    pub(crate) fn run(mut self) -> CheckReport {
        self.declare();
        self.check_requires();
        self.check_groups();
        let mut types = BTreeMap::new();
        let mut signatures = BTreeMap::new();
        let has_error = self.diags.iter().any(|d| d.severity == Severity::Error);
        for name in self.order.clone() {
            let Some(Global::Checked(decl)) = self.decls.get(&name).copied() else { continue };
            let Some(scheme) = self.globals.get(&name) else { continue };
            let ty = scheme.ty.clone();
            // A safety net: an unknown part left by an error already reported adds nothing.
            if self.store.has_unknown(&ty) && !has_error {
                self.incomplete(format!("The type of {name} is only partly known"), decl.span());
            }
            let formatted = self.store.format(&ty);
            signatures.insert(name.clone(), self.interface(decl, &ty, formatted.clone()));
            types.insert(name, formatted);
        }
        let mut diagnostics = self.diags;
        diagnostics.sort_by_key(|d| d.span.map(|s| (s.start, s.end)));
        let mut insertions = self.insertions;
        insertions.sort_by_key(|i| (i.span.start, i.span.end));
        insertions.dedup();
        CheckReport {
            status: Status::of(&diagnostics),
            diagnostics,
            types,
            signatures,
            elaboration: Elaboration { insertions },
        }
    }

    // --- diagnostics ----------------------------------------------------------------------------

    fn report(&mut self, code: Code, severity: Severity, message: String, span: Option<Span>) {
        if !self.seen.insert((code, severity, message.clone(), span)) {
            return;
        }
        let mut d = Diagnostic::new(Phase::Check, severity, code, message);
        if let Some(span) = span {
            d = d.with_span(span);
        }
        self.diags.push(d);
    }

    fn error(&mut self, code: Code, message: impl Into<String>, span: Span) {
        self.report(code, Severity::Error, message.into(), Some(span));
    }

    fn incomplete(&mut self, message: impl Into<String>, span: Span) {
        self.report(codes::UNCHECKED, Severity::Incomplete, message.into(), Some(span));
    }

    /// Turn a failed constraint into a diagnostic at `span`. A mismatch of error sets
    /// in a `type-mismatch` position is reported as `undeclared-error`.
    fn check(&mut self, code: Code, span: Span, context: &str, r: Result<(), Mismatch>) -> bool {
        match r {
            Ok(()) => true,
            Err(m) => {
                let code = if m.row
                    && code == codes::TYPE_MISMATCH
                    && m.message.contains("declared error set")
                {
                    codes::UNDECLARED_ERROR
                } else {
                    code
                };
                let message = if context.is_empty() {
                    m.message
                } else {
                    format!("{context}: {}", m.message)
                };
                self.error(code, message, span);
                false
            }
        }
    }

    fn flow(&mut self, code: Code, span: Span, context: &str, actual: &Ty, expected: &Ty) -> bool {
        let r = self.store.flow(actual, expected);
        self.check(code, span, context, r)
    }

    fn unify(&mut self, code: Code, span: Span, context: &str, a: &Ty, b: &Ty) -> bool {
        let r = self.store.unify(a, b);
        self.check(code, span, context, r)
    }

    fn fmt(&self, t: &Ty) -> String {
        self.store.format(t)
    }

    // --- declarations ---------------------------------------------------------------------------

    fn declare(&mut self) {
        let program = self.program;
        for (name, span, global) in declarations_in_scope(program) {
            if self.decls.contains_key(name) {
                self.error(
                    codes::DUPLICATE_DECLARATION,
                    format!("Duplicate declaration {name}"),
                    span,
                );
                continue;
            }
            self.decls.insert(name.to_owned(), global);
            self.order.push(name.to_owned());
        }
        self.declare_types();
        let error_decls: Vec<&ErrorDecl> = self
            .order
            .iter()
            .filter_map(|n| match self.decls.get(n) {
                Some(Global::Error(d)) => Some(*d),
                _ => None,
            })
            .collect();
        for decl in &error_decls {
            self.errors.insert(decl.name.name.clone(), Vec::new());
        }
        // Error payloads and operation signatures may name each other's types.
        for decl in &error_decls {
            let mut fields = Vec::new();
            for f in &decl.fields {
                let ty = if let Some(ty) = &f.ty {
                    self.at_site(decl.span, |c| c.resolve(ty))
                } else {
                    let message =
                        format!("Field {} of error {} needs a type", f.name.name, decl.name.name);
                    self.error(codes::UNKNOWN_TYPE, message, f.span);
                    Ty::Unknown
                };
                fields.push(ty);
            }
            self.errors.insert(decl.name.name.clone(), fields);
        }
        self.declare_error_sets();
        let effect_decls: Vec<&EffectDecl> = self
            .order
            .iter()
            .filter_map(|n| match self.decls.get(n) {
                Some(Global::Effect(d)) => Some(*d),
                _ => None,
            })
            .collect();
        for decl in effect_decls {
            let mut ops: Vec<OpSig> = Vec::new();
            for c in &decl.cases {
                if ops.iter().any(|o| o.name == c.name.name) {
                    let message = format!("{} declares {} twice", decl.name.name, c.name.name);
                    self.error(codes::DUPLICATE_DECLARATION, message, c.span);
                    continue;
                }
                ops.push(self.op_sig(c));
            }
            self.effects
                .insert(decl.name.name.clone(), EffectSig { name: decl.name.name.clone(), ops });
        }
        // Pattern constructors every scope sees: Ok, Err, Some, None and declared errors.
        let prelude = [
            ("Ok", RESULT_FAMILY, CtorKind::Ok),
            ("Err", RESULT_FAMILY, CtorKind::Err),
            ("Some", OPTION_FAMILY, CtorKind::Some),
            ("None", OPTION_FAMILY, CtorKind::None),
        ];
        for (name, family, kind) in prelude {
            let arity = usize::from(!matches!(kind, CtorKind::None));
            let info = CtorInfo { family: family.into(), arity };
            self.base.push((name.into(), CtorSig { info, kind }));
        }
        for decl in &error_decls {
            let name = decl.name.name.clone();
            let info = CtorInfo { family: ERROR_FAMILY.into(), arity: decl.fields.len() };
            self.base.retain(|(n, _)| *n != name);
            self.base.push((name.clone(), CtorSig { info, kind: CtorKind::Error(name) }));
        }
        self.declare_ctors();
        self.ctors = self.base.clone();
    }

    fn op_sig(&mut self, c: &OpCase) -> OpSig {
        let (params, answer) = self.at_site(c.span, |this| {
            let params = c.params.iter().map(|p| this.resolve(&p.ty)).collect();
            let answer = c.answer.as_ref().map_or(Ty::Unit, |t| this.resolve(t));
            (params, answer)
        });
        OpSig { name: c.name.name.clone(), params, answer }
    }

    /// `requires` names effects (or the built-in `Heap`). The rows are inferred in
    /// [`rows`].
    fn check_requires(&mut self) {
        let program = self.program;
        let mut lists = Vec::new();
        for decl in &program.decls {
            match decl {
                Decl::Fn(d) => lists.push(d.requires.as_ref()),
                Decl::Machine(d) => lists.push(d.requires.as_ref()),
                _ => {}
            }
        }
        for requires in lists.into_iter().flatten() {
            for name in requires.effects.iter().flatten() {
                if name.name != HEAP
                    && !matches!(self.decls.get(&name.name), Some(Global::Effect(_)))
                {
                    let message = format!("requires names {}, which is not an effect", name.name);
                    self.error(codes::REQUIREMENTS, message, name.span);
                }
            }
        }
    }

    // --- type annotations -----------------------------------------------------------------------

    /// Run `f` with annotation diagnostics located at `site`, the construct that writes
    /// the annotation (a declaration, an operation case, a `let`, a closure), as the
    /// reference checker locates them; the message names the type.
    pub(super) fn at_site<T>(&mut self, site: Span, f: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.type_site.replace(site);
        let out = f(self);
        self.type_site = outer;
        out
    }

    /// Where a diagnostic about the annotation node at `span` goes.
    fn type_at(&self, span: Span) -> Span {
        self.type_site.unwrap_or(span)
    }

    fn resolve(&mut self, node: &Type) -> Ty {
        match &node.kind {
            TypeKind::Hole => self.store.fresh(),
            TypeKind::Tuple(items) => {
                let items = items.iter().map(|t| self.resolve(t)).collect();
                Ty::tuple(items)
            }
            TypeKind::Union(_) => {
                let at = self.type_at(node.span);
                self.error(
                    codes::ERROR_TYPE_POSITION,
                    "A union of types is only allowed as the error set of a Result",
                    at,
                );
                Ty::Unknown
            }
            TypeKind::Name { name, args } => self.resolve_name(&name.name, args, node.span),
            TypeKind::Record { fields, rest } => {
                self.resolve_record(fields, rest.as_ref(), node.span)
            }
        }
    }

    fn resolve_name(&mut self, name: &str, args: &[Type], span: Span) -> Ty {
        let span = self.type_at(span);
        let arity = |this: &mut Self, n: usize| {
            if args.len() == n {
                return true;
            }
            this.error(codes::UNKNOWN_TYPE, format!("{name} takes {n} type argument(s)"), span);
            false
        };
        let simple = match name {
            "Int" => Some(Ty::Int),
            "Float" => Some(Ty::Float),
            "String" => Some(Ty::Str),
            "Bool" => Some(Ty::Bool),
            "Unit" => Some(Ty::Unit),
            "Never" => Some(Ty::Never),
            _ => None,
        };
        if let Some(ty) = simple {
            return if arity(self, 0) { ty } else { Ty::Unknown };
        }
        match name {
            "Option" => {
                if !arity(self, 1) {
                    return Ty::Unknown;
                }
                return Ty::option(self.resolve(&args[0]));
            }
            "List" => {
                if !arity(self, 1) {
                    return Ty::Unknown;
                }
                return Ty::list(self.resolve(&args[0]));
            }
            "Result" => {
                if args.is_empty() || args.len() > 2 {
                    self.error(
                        codes::UNKNOWN_TYPE,
                        "Result takes a success type and an error set",
                        span,
                    );
                    return Ty::Unknown;
                }
                let ok = self.resolve(&args[0]);
                let row = self.error_row(args.get(1));
                return Ty::result(ok, row);
            }
            _ => {}
        }
        if let Some(t) = self.type_params.get(name).cloned() {
            return if arity(self, 0) { t } else { Ty::Unknown };
        }
        if let Some(decl) = self.types.get(name).copied() {
            return self.resolve_declared(decl, args, span);
        }
        match self.decls.get(name) {
            Some(Global::Effect(_)) if args.is_empty() => Ty::Live(name.to_owned()),
            Some(Global::Error(_) | Global::ErrorSet(_)) => {
                let message = format!(
                    "{name} is an error; it can only appear in the error set of a Result (§8.1)"
                );
                self.error(codes::ERROR_TYPE_POSITION, message, span);
                Ty::Unknown
            }
            _ => {
                self.error(codes::UNKNOWN_TYPE, format!("Unknown type {name}"), span);
                Ty::Unknown
            }
        }
    }

    /// The error set of `Result<T, E>`: error names, `A | B`, or `Never`.
    fn error_row(&mut self, node: Option<&Type>) -> RowId {
        let mut names = Vec::new();
        if let Some(node) = node {
            self.visit_error_set(node, &mut names);
        }
        self.store.row(names, true)
    }

    fn visit_error_set(&mut self, t: &Type, names: &mut Vec<String>) {
        match &t.kind {
            TypeKind::Union(items) => {
                for item in items {
                    self.visit_error_set(item, names);
                }
            }
            TypeKind::Name { name, args } if args.is_empty() && name.name == "Never" => {}
            TypeKind::Name { name, args }
                if args.is_empty() && self.errors.contains_key(&name.name) =>
            {
                names.push(name.name.clone());
            }
            TypeKind::Name { name, args } if args.is_empty() => {
                if let Some(members) = self.error_sets.get(&name.name) {
                    names.extend(members.iter().cloned());
                } else {
                    let message = format!(
                        "The error set of a Result names declared errors; {} is not an error",
                        name.name
                    );
                    let at = self.type_at(t.span);
                    self.error(codes::ERROR_TYPE_POSITION, message, at);
                }
            }
            kind => {
                let what = match kind {
                    TypeKind::Name { name, .. } => name.name.as_str(),
                    _ => "this type",
                };
                let message = format!(
                    "The error set of a Result names declared errors; {what} is not an error"
                );
                let at = self.type_at(t.span);
                self.error(codes::ERROR_TYPE_POSITION, message, at);
            }
        }
    }

    /// Expand each named error set (§8.5) into its member errors: `..Name` expands
    /// another set, repeated identities merge. A member must be a declared error or,
    /// spread, a set; sets may not expand themselves.
    fn declare_error_sets(&mut self) {
        let sets: Vec<&'p ErrorSetDecl> = self
            .order
            .iter()
            .filter_map(|n| match self.decls.get(n) {
                Some(Global::ErrorSet(d)) => Some(*d),
                _ => None,
            })
            .collect();
        for set in &sets {
            let mut members = Vec::new();
            let mut visiting = vec![set.name.name.clone()];
            self.expand_error_set(set, &mut visiting, &mut members);
            self.error_sets.insert(set.name.name.clone(), members);
        }
    }

    fn expand_error_set(
        &mut self,
        set: &'p ErrorSetDecl,
        visiting: &mut Vec<String>,
        out: &mut Vec<String>,
    ) {
        for member in &set.members {
            let name = &member.name.name;
            match (member.spread, self.decls.get(name).copied()) {
                (false, Some(Global::Error(_))) => {
                    if !out.contains(name) {
                        out.push(name.clone());
                    }
                }
                (true, Some(Global::ErrorSet(inner))) => {
                    if visiting.contains(name) {
                        let message = format!("The error set {name} expands itself");
                        self.error(codes::ERROR_TYPE_POSITION, message, member.name.span);
                        continue;
                    }
                    visiting.push(name.clone());
                    self.expand_error_set(inner, visiting, out);
                    visiting.pop();
                }
                (false, Some(Global::ErrorSet(_))) => {
                    let message = format!("{name} is an error set; expand it with ..{name}");
                    self.error(codes::ERROR_TYPE_POSITION, message, member.name.span);
                }
                (true, Some(Global::Error(_))) => {
                    let message = format!("{name} is an error, not a set; write it without ..");
                    self.error(codes::ERROR_TYPE_POSITION, message, member.name.span);
                }
                _ => {
                    let message = format!(
                        "The error set {} names {name}, which is not a declared error",
                        set.name.name
                    );
                    self.error(codes::ERROR_TYPE_POSITION, message, member.name.span);
                }
            }
        }
    }

    // --- declaration groups ---------------------------------------------------------------------

    /// Check functions and handlers in dependency order, generalizing each group.
    fn check_groups(&mut self) {
        let nodes: Vec<Checked<'p>> = self
            .order
            .iter()
            .filter_map(|n| match self.decls.get(n) {
                Some(Global::Checked(c)) => Some(*c),
                _ => None,
            })
            .collect();
        let index: HashMap<&str, usize> =
            nodes.iter().enumerate().map(|(i, d)| (d.name(), i)).collect();
        let edges: Vec<Vec<usize>> = nodes
            .iter()
            .map(|d| {
                let mut out: Vec<usize> =
                    mentions(*d).iter().filter_map(|n| index.get(n.as_str()).copied()).collect();
                out.sort_unstable();
                out.dedup();
                out
            })
            .collect();
        for group in strongly_connected(nodes.len(), &edges) {
            let group: Vec<Checked<'p>> = group.into_iter().map(|i| nodes[i]).collect();
            self.check_group(&group);
        }
    }

    fn check_group(&mut self, group: &[Checked<'p>]) {
        self.store.level = 1;
        self.deferred_compare.clear();
        self.deferred_generic.clear();
        self.deferred_receivers.clear();
        self.deferred_setup.clear();
        let mut sigs = Vec::new();
        for decl in group {
            let sig = self.signature(*decl);
            self.globals.insert(decl.name().to_owned(), Scheme::mono(sig.clone()));
            sigs.push(sig);
        }
        for (decl, sig) in group.iter().zip(&sigs) {
            match decl {
                Checked::Fn(d) => self.check_fn(d, sig),
                Checked::Impl(d) => self.check_impl(d, sig),
                Checked::Machine(d) => self.check_machine(d, sig),
            }
        }
        for (ty, span) in std::mem::take(&mut self.deferred_compare) {
            if let Some(bad) = self.store.incomparable(&ty) {
                let message = format!("{} values cannot be compared with == or !=", self.fmt(&bad));
                self.error(codes::NOT_COMPARABLE, message, span);
            } else if matches!(self.store.prune(&ty), Ty::Var(_)) {
                self.incomplete(
                    "Comparison of a value whose type is generic here; that it is comparable is not checked",
                    span,
                );
            }
        }
        self.check_deferred();
        self.report_violations();
        self.store.level = 0;
        for (decl, sig) in group.iter().zip(sigs) {
            self.globals.insert(decl.name().to_owned(), Scheme { level: 0, ty: sig });
        }
    }

    /// Re-examine, before the group is generalized, the decisions taken while a type or
    /// failure set was still open.
    fn check_deferred(&mut self) {
        // §8.3.3: forwarding and insertion are decided at the generic definition with
        // rigid parameters. A tail of a variable that stays generic is a payload (a rigid
        // parameter is never itself a `Result` or option); one that the rest of the group
        // determined could have been either, so the decision is not established.
        for d in std::mem::take(&mut self.deferred_generic) {
            if !matches!(self.store.prune(&d.ty), Ty::Var(_)) {
                self.incomplete(d.message, d.at);
            }
        }
        // §5 (inference 3): a receiver whose effect nothing in the group determines is
        // genuinely ambiguous: rejected at its source. One determined later in the group
        // was not checked against it.
        for d in std::mem::take(&mut self.deferred_receivers) {
            if matches!(self.store.prune(&d.ty), Ty::Var(_)) {
                self.error(codes::AMBIGUOUS, d.message, d.at);
            } else {
                self.incomplete(d.message, d.at);
            }
        }
        for d in std::mem::take(&mut self.deferred_setup) {
            if *self.store.row_names(d.row) != d.names {
                self.incomplete(d.message, d.at);
            }
        }
    }

    fn resolve_or_fresh(&mut self, node: Option<&Type>) -> Ty {
        match node {
            Some(t) => self.resolve(t),
            None => self.store.fresh(),
        }
    }

    fn param_types(&mut self, params: &[Param]) -> Vec<Ty> {
        params.iter().map(|p| self.resolve_or_fresh(p.ty.as_ref())).collect()
    }

    fn signature(&mut self, decl: Checked<'p>) -> Ty {
        self.at_site(decl.span(), |this| this.signature_at(decl))
    }

    fn signature_at(&mut self, decl: Checked<'p>) -> Ty {
        let params = self.param_types(decl.params());
        match decl {
            Checked::Fn(d) => {
                let ret = self.resolve_or_fresh(d.ret.as_ref());
                let owner = d.name.name.clone();
                let req = self.declared_row(d.requires.as_ref(), owner, d.span);
                Ty::func(params, ret, req)
            }
            Checked::Impl(d) => {
                let fails = self.store.open_row();
                self.setup_fails.insert(d.name.name.clone(), fails);
                let resumes = d.clauses.iter().any(|c| c.resume.is_some());
                let answer = resumes.then(|| self.store.fresh());
                let deps = self.store.req();
                Ty::Handler(Box::new(HandlerTy {
                    name: d.name.name.clone(),
                    effect: d.effect.name.clone(),
                    params,
                    answer,
                    deps,
                }))
            }
            Checked::Machine(d) => {
                let fails = self.store.open_row();
                self.setup_fails.insert(d.name.name.clone(), fails);
                let owner = format!("machine {}", d.name.name);
                let deps = self.declared_row(d.requires.as_ref(), owner, d.span);
                Ty::Handler(Box::new(HandlerTy {
                    name: d.name.name.clone(),
                    effect: d.effect.name.clone(),
                    params,
                    answer: None,
                    deps,
                }))
            }
        }
    }

    /// The requirement row of a declaration or closure: bounded by its `requires`
    /// clause when one is written (§5 "Inference and interfaces").
    fn declared_row(
        &mut self,
        requires: Option<&telos_syntax::ast::Requires>,
        owner: String,
        span: Span,
    ) -> ReqId {
        match telos_syntax::ast::Requires::bound(requires) {
            Some(names) => {
                let names = names.iter().map(|n| n.name.clone()).collect();
                let level = self.store.level;
                self.store.reqs.bounded(names, Origin { span, owner }, level)
            }
            None => self.store.req(),
        }
    }

    /// The interface of a checked declaration for [`CheckReport::signatures`].
    fn interface(&self, decl: Checked<'p>, ty: &Ty, formatted: String) -> Signature {
        let declared = match decl {
            Checked::Fn(d) => telos_syntax::ast::Requires::bound(d.requires.as_ref()),
            Checked::Machine(d) => telos_syntax::ast::Requires::bound(d.requires.as_ref()),
            Checked::Impl(_) => None,
        }
        .map(|names| names.iter().map(|n| n.name.clone()).collect());
        let kind = match decl {
            Checked::Fn(_) => DeclKind::Function,
            Checked::Impl(_) => DeclKind::Implementation,
            Checked::Machine(_) => DeclKind::Machine,
        };
        let pruned = self.store.prune(ty);
        let (params, result, effect, req) = match &pruned {
            Ty::Fn(params, ret, q) => {
                let mut all = params.clone();
                all.push((**ret).clone());
                let mut names = self.store.format_many(&all);
                let result = names.pop();
                (names, result, None, Some(*q))
            }
            Ty::Handler(h) => {
                (self.store.format_many(&h.params), None, Some(h.effect.clone()), Some(h.deps))
            }
            _ => (Vec::new(), None, None, None),
        };
        let requires = req.map(|q| self.store.reqs.effects(q)).unwrap_or_default();
        let callback_params = match (&pruned, req) {
            (Ty::Fn(params, ..), Some(q)) => params
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    let mut rows = Vec::new();
                    self.store.req_rows(p, &mut rows);
                    rows.iter().any(|r| self.store.reqs.reaches(*r, q))
                })
                .map(|(i, _)| i)
                .collect(),
            _ => Vec::new(),
        };
        Signature {
            kind,
            ty: formatted,
            params,
            result,
            effect,
            requires,
            declared,
            callback_params,
        }
    }
}

// --- dependencies ----------------------------------------------------------------------------------

/// Names a declaration's bodies mention (an over-approximation of its global dependencies).
fn mentions(decl: Checked<'_>) -> HashSet<String> {
    let mut out = HashSet::new();
    match decl {
        Checked::Fn(d) => mention_stmts(&d.body.stmts, &mut out),
        Checked::Impl(d) => {
            mention_stmts(&d.init, &mut out);
            for c in &d.clauses {
                mention_expr(&c.body, &mut out);
            }
        }
        Checked::Machine(d) => {
            mention_stmts(&d.init, &mut out);
            mention_expr(&d.initial, &mut out);
            for c in &d.clauses {
                mention_expr(&c.body, &mut out);
            }
        }
    }
    out
}

fn mention_stmts(stmts: &[Stmt], out: &mut HashSet<String>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Let { init, .. } => mention_expr(init, out),
            StmtKind::Assign { value, .. } | StmtKind::SetField { value, .. } => {
                mention_expr(value, out);
            }
            StmtKind::LetPattern { init, .. } => mention_expr(init, out),
            StmtKind::Expr(e) => mention_expr(e, out),
        }
    }
}

fn mention_expr(e: &Expr, out: &mut HashSet<String>) {
    use telos_syntax::ast::{Arg, Else, LoopKind};
    match &e.kind {
        ExprKind::Var(name) => {
            out.insert(name.clone());
        }
        ExprKind::Tuple(items) => items.iter().for_each(|i| mention_expr(i, out)),
        ExprKind::Block(b) => mention_stmts(&b.stmts, out),
        ExprKind::Lambda(l) => mention_stmts(&l.body.stmts, out),
        ExprKind::If(i) => {
            let mut next = Some(&**i);
            while let Some(i) = next.take() {
                mention_expr(&i.cond, out);
                mention_stmts(&i.then.stmts, out);
                match &i.otherwise {
                    Some(Else::Block(b)) => mention_stmts(&b.stmts, out),
                    Some(Else::If(inner)) => next = Some(inner),
                    None => {}
                }
            }
        }
        ExprKind::Negate(x) => mention_expr(x, out),
        ExprKind::Propagate { operand, .. } => mention_expr(operand, out),
        ExprKind::Binary { left, right, .. } => {
            mention_expr(left, out);
            mention_expr(right, out);
        }
        ExprKind::Member { object, .. } => mention_expr(object, out),
        ExprKind::Call { callee, args, .. } => {
            mention_expr(callee, out);
            for a in args {
                if let Arg::Expr(a) = a {
                    mention_expr(a, out);
                }
            }
        }
        ExprKind::With(w) => {
            mention_expr(&w.body, out);
            mention_expr(&w.implementation, out);
        }
        ExprKind::Match(m) => {
            mention_expr(&m.scrutinee, out);
            for arm in &m.arms {
                arm.guard.iter().for_each(|g| mention_expr(g, out));
                mention_expr(&arm.body, out);
            }
        }
        ExprKind::Catch { operand, arms, .. } => {
            mention_expr(operand, out);
            for arm in arms {
                arm.guard.iter().for_each(|g| mention_expr(g, out));
                mention_expr(&arm.body, out);
            }
        }
        ExprKind::CausedBy { error, cause, .. } => {
            mention_expr(error, out);
            mention_expr(cause, out);
        }
        ExprKind::Record(entries) => {
            for entry in entries {
                match entry {
                    telos_syntax::ast::RecordEntry::Field { value, .. } => mention_expr(value, out),
                    telos_syntax::ast::RecordEntry::Spread(e) => mention_expr(e, out),
                }
            }
        }
        ExprKind::Absent { operand, .. } => mention_expr(operand, out),
        ExprKind::OptionalMember { object, .. } => mention_expr(object, out),
        ExprKind::Coalesce { value, fallback, .. } => {
            mention_expr(value, out);
            mention_expr(fallback, out);
        }
        ExprKind::List(items) => items.iter().for_each(|i| mention_expr(i, out)),
        ExprKind::Interp(parts) => {
            for part in parts {
                if let telos_syntax::ast::InterpPart::Expr(e) = part {
                    mention_expr(e, out);
                }
            }
        }
        ExprKind::Loop(l) => {
            match &l.kind {
                LoopKind::Loop => {}
                LoopKind::While(cond) => mention_expr(cond, out),
                LoopKind::For { items, .. } => mention_expr(items, out),
            }
            mention_stmts(&l.body.stmts, out);
        }
        ExprKind::Break(value) | ExprKind::Return(value) => {
            if let Some(value) = value {
                mention_expr(value, out);
            }
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Continue => {}
    }
}

/// Tarjan's algorithm: groups in dependency order (a group after every group it uses).
fn strongly_connected(n: usize, edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    struct State<'a> {
        edges: &'a [Vec<usize>],
        index: Vec<Option<usize>>,
        low: Vec<usize>,
        stack: Vec<usize>,
        on_stack: Vec<bool>,
        next: usize,
        out: Vec<Vec<usize>>,
    }
    fn visit(s: &mut State<'_>, v: usize) {
        s.index[v] = Some(s.next);
        s.low[v] = s.next;
        s.next += 1;
        s.stack.push(v);
        s.on_stack[v] = true;
        for &w in &s.edges[v] {
            match s.index[w] {
                None => {
                    visit(s, w);
                    s.low[v] = s.low[v].min(s.low[w]);
                }
                Some(iw) if s.on_stack[w] => s.low[v] = s.low[v].min(iw),
                Some(_) => {}
            }
        }
        if Some(s.low[v]) == s.index[v] {
            let mut group = Vec::new();
            while let Some(w) = s.stack.pop() {
                s.on_stack[w] = false;
                group.push(w);
                if w == v {
                    break;
                }
            }
            group.sort_unstable();
            s.out.push(group);
        }
    }
    let mut s = State {
        edges,
        index: vec![None; n],
        low: vec![0; n],
        stack: Vec::new(),
        on_stack: vec![false; n],
        next: 0,
        out: Vec::new(),
    };
    for v in 0..n {
        if s.index[v].is_none() {
            visit(&mut s, v);
        }
    }
    s.out
}

#[cfg(test)]
mod tests {
    use super::strongly_connected;

    #[test]
    fn groups_come_after_their_dependencies() {
        // 0 -> 1 -> 2 -> 1, 3 alone
        let edges = vec![vec![1], vec![2], vec![1], vec![]];
        assert_eq!(strongly_connected(4, &edges), vec![vec![1, 2], vec![0], vec![3]]);
    }
}
