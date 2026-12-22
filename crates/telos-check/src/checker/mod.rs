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
mod canonical;
mod complete;
mod conditional;
mod coverage;
mod data;
mod export;
mod expr;
mod kinds;
pub(crate) mod members;
mod pattern;
mod rows;
mod task;
mod wait;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use telos_core::{Code, Diagnostic, Phase, Severity, Span};
use telos_syntax::ast::{
    Decl, EffectDecl, ErrorDecl, ErrorSetDecl, Expr, ExprKind, FnDecl, Ident, ImplDecl,
    MachineDecl, OpCase, Param, Program, Stmt, StmtKind, Type, TypeDecl, TypeKind,
};

use crate::codes;
use crate::report::{CheckReport, DeclKind, Elaboration, Insertion, Signature, Status};
use crate::requirements::{Origin, ReqId};
use crate::types::{HandlerTy, Mismatch, RowId, Scheme, Store, Ty, ViewTy};

/// Identifies an expression to a later pass: its span and its kind, since an
/// expression can cover exactly the text of one it wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ExprKey(Span, std::mem::Discriminant<ExprKind>);

impl ExprKey {
    fn of(e: &Expr) -> Self {
        Self(e.span, std::mem::discriminant(&e.kind))
    }
}

// --- scopes ------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Binding {
    ty: Ty,
    mutable: bool,
    /// The internal cell token of a `mut` binding.
    cell: Option<String>,
    /// The function nesting depth of the binding: a closure deeper than its cell
    /// captures it.
    depth: usize,
    /// For a function value whose generic requirements are followed to its calls:
    /// the instances it needs (spec §5.6.1).
    needs: Option<canonical::Needs>,
    /// For a `with ... as` alias of a generic effect: the instance's type arguments
    /// (spec §5.6), which a live reference's type does not carry.
    instance: Option<Vec<Ty>>,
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
        self.bind(
            name,
            Binding { ty, mutable, cell: None, depth: self.depth, needs: None, instance: None },
        );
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
    /// A request pattern `Effect.Op(..)` over `Effect<F, A>` (spec §5.9.1); its key
    /// is `Effect.Op`, its family `Effect/F`.
    Request {
        effect: String,
        op: String,
    },
}

/// The coverage family of the request descriptions of `effect`.
pub(crate) fn request_family(effect: &str) -> String {
    format!("Effect/{effect}")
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
    /// The local type equations of the request-pattern arms the tail is in: it is
    /// checked against the destination under them (spec §5.9.1).
    equations: Vec<(crate::types::VarId, Ty)>,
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
    expected: Option<Ty>,
    row: RowId,
    fallible: bool,
    /// Set when failing here is an error: the destination has no error layer.
    no_layer: Option<String>,
    /// Set when the destination is only known at run time (setup, `initial`, explicit continuation clauses).
    dynamic: Option<String>,
    reported_dynamic: bool,
    /// Whether `expr?` may exit here with absence (§2.3.1).
    absence: data::Absence,
    /// Inferred `?` exits awaiting the outer result layer.
    absence_sites: Vec<Span>,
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
pub(super) struct EffectSig {
    name: String,
    ops: Vec<OpSig>,
    /// The number of type parameters (`effect Display<T>`, spec §5.6).
    arity: usize,
    /// How many of them are keys (spec §5.6.6): the rest are determined by them.
    keys: usize,
    /// The names of the type parameters, for diagnostics.
    param_names: Vec<String>,
    /// For a generic effect: its parameters and operation signatures, generalized
    /// together, to instantiate per use (see [`Checker::effect_sig`]).
    generic: Option<Scheme>,
}

/// What an omitted trailing determined type argument stands for (spec §5.6.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Omit {
    /// Not allowed: an implementation head writes all of them.
    Forbid,
    /// A fresh inference variable, fixed by the evidence where it is selected.
    Fresh,
    /// An abstract type: within the declaration that declares the requirement, the
    /// evidence it receives fixes it, so the body cannot assume anything about it.
    Rigid,
}

/// The full row variables a return annotation spreads (`-> B ..R`).
fn full_rows_of(t: &Type) -> Vec<Ident> {
    match &t.kind {
        TypeKind::Full { rows, .. } => rows.clone(),
        _ => Vec::new(),
    }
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
    // The provisional prelude `Wait` effect (§9.5), unless the program names its own.
    if !out.iter().any(|(n, _, _)| *n == "Wait") {
        let wait = telos_syntax::prelude::wait();
        out.push((wait.name.name.as_str(), Span::new(0, 0), Global::Effect(wait)));
    }
    out
}

// --- the checker -----------------------------------------------------------------------------------

pub(crate) struct Checker<'p> {
    program: &'p Program,
    store: Store,
    /// Depth of or-pattern alternatives being typed: a request pattern inside one
    /// does not refine the answer parameter.
    in_alternatives: u32,
    /// The written type parameters in scope (`fn f<A>`), as rigid variables.
    type_params: Vec<(String, Ty)>,
    /// The type parameters of each function of the group being checked.
    fn_type_params: HashMap<String, Vec<(String, Ty)>>,
    /// The requirement row variables of the declaration whose signature is being
    /// resolved (`requires R`, `..R`, spec §5.8): rigid rows created on first use.
    row_params: Vec<(String, ReqId)>,
    /// Rows rigid only while their declaration group is checked: requirement row
    /// variables and the declared rows they spread into. Released with the group.
    rigid_rows: Vec<ReqId>,
    /// While a declaration's signature is resolved: omitted determined arguments of
    /// its requirements are abstract (spec §5.6.6).
    omit_rigid: bool,
    /// The abstract types standing for omitted determined arguments in this group's
    /// signatures, released with its type parameters.
    omitted_rigid: Vec<Ty>,
    /// Every variable made for an omitted determined argument, for diagnostics.
    omitted_vars: HashSet<crate::types::VarId>,
    /// The full row variable of each function declared `-> B ..R` (spec §5.8.1). Its
    /// calls pass the row's completion projection to the runtime as evidence.
    full_rows: HashMap<String, Ty>,
    /// The full row variable of the function whose body is being checked, if any.
    current_full: Option<Ty>,
    /// The function named by the callee of the call being checked: it may be a
    /// full-row function, which only a direct call can pass evidence to.
    direct_callee: bool,
    /// Calls of full-row functions, with the instantiated row, decided at the end of
    /// the group.
    deferred_evidence: Vec<(Span, Ty, Option<Ty>)>,
    evidence: Vec<crate::report::RowEvidence>,
    row_tails: Vec<Span>,
    /// The type arguments each declaration writes for generic effects, in its
    /// requirement row or `impl ... for` header (spec §5.6).
    decl_effect_args: HashMap<String, Vec<(String, Vec<Ty>)>>,
    /// Those of the declaration whose signature is being resolved or body checked:
    /// its requests of these effects instantiate them with these arguments.
    effect_args_here: Vec<(String, Vec<Ty>)>,
    /// The canonical implementations (spec §5.6).
    canonicals: Vec<canonical::Canonical>,
    /// The effects that have one: their requirements are resolved per site.
    canonical_effects: HashSet<String>,
    /// The requirement sites of the group and the uses of function values that carry
    /// generic requirements, decided at its end in the order they were checked.
    sites: Vec<canonical::Pending>,
    /// For each closure of the group: the generic requirements it leaves to its
    /// callers, with where each is requested.
    closures: Vec<Vec<(String, Vec<Ty>, Span)>>,
    /// The expression being checked is consumed where its function value's generic
    /// requirements are followed (a `let` or a parameter that declares them).
    consuming: bool,
    /// The generic requirements of the function value just checked.
    value_needs: Option<canonical::ValueNeeds>,
    /// For each parameter of the signature or closure just resolved whose type is a
    /// callable with generic requirements: their instances.
    param_needs_here: Vec<Option<canonical::Tracked>>,
    /// The same per declaration: `(parameter index, instances)`.
    decl_param_needs: HashMap<String, Vec<(usize, canonical::Tracked)>>,
    /// Those of a named callee's parameters, instantiated with it.
    callee_param_needs: Vec<(usize, canonical::Tracked)>,
    /// The resolution environment of the body being checked.
    site_env: canonical::SiteEnv,
    /// The canonical installations decided so far.
    labels: Vec<crate::report::LabelUse>,
    canonical_wraps: Vec<crate::report::CanonicalWrap>,
    /// Requirements an inferred declaration leaves unresolved, with their arguments
    /// and where the first was requested.
    inferred_exports: HashMap<String, Vec<(String, Vec<Ty>, Span)>>,
    /// Per `for` loop over evidence, its anchor and the span of its source
    /// expression, where a source no implementation traverses is reported.
    traversal_sources: HashMap<Span, Span>,
    /// While a group is checked: the tracked requirements its members write in their
    /// `requires` clauses, by name, unchanged for calls within the group. Their
    /// row contracts exist only after the group is generalized, so a
    /// call between members uses these to route each request to the callee's own
    /// slot rather than to the caller's slot of the same effect (spec §5.6.1).
    group_tracked: HashMap<String, canonical::Tracked>,
    /// While a group is checked: for each member whose row is inferred, the member
    /// whose [`Checker::inferred_exports`] it shares. The inferred members of a group
    /// call each other by name, so they share one slot layout (spec §5.6.1).
    group_alias: HashMap<String, String>,
    /// The calls of the group to its inferred members, whose requirements are known
    /// only at the end of the group: the callee, the caller's environment, the call
    /// and the caller's row.
    group_calls: Vec<(String, canonical::SiteEnv, Span, ReqId)>,
    /// The callee of the call being checked is an operation selection.
    op_callee: bool,
    /// The callee of the call being checked is a name.
    want_callee_args: bool,
    /// The ambient request an operation callee makes, for the call to record.
    pending_ambient: Option<(String, Vec<Ty>)>,
    /// The tracked requirements of a named callee, instantiated with it.
    callee_req_args: Option<Vec<(String, Vec<Ty>)>>,
    diags: Vec<Diagnostic>,
    seen: HashSet<(Code, Severity, String, Option<Span>)>,
    /// Each request site whose own traversal evidence (`Iterate` or `Reverse` for a
    /// key of known type) is missing: the effect, the key as shown, and the site.
    traversal_misses: Vec<(String, String, Span)>,
    /// The source text a request anchor stands for: a call's whole expression, a
    /// `for` loop's source expression. See [`Checker::extend_site`].
    site_extents: HashMap<Span, Span>,
    /// The types every expression was checked at, for the ownership pass.
    expr_types: HashMap<ExprKey, Vec<Ty>>,
    /// The same, found as a prerequisite of a canonical implementation (a view's
    /// `Iterate` needing its source's), with the message to report at the outer
    /// site. See [`Checker::report_consequential`].
    consequential: Vec<(String, String, String, Span)>,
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
    selected_effect: Option<(String, Vec<Ty>)>,
    members: members::Expansion,
    provision_plans: crate::provisions::Plans,
    provision_checks: Vec<crate::provisions::DeferredPlan>,
    /// Per provision with several surviving entries of one generic effect: each
    /// entry's effect, keys and anchor. Their keys were distinct when the provision
    /// was checked; they are checked again once inference has finished.
    provision_keys: Vec<Vec<(String, Vec<Ty>, Span)>>,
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
    /// `given`s of implementations with `mut` state: the body's row, the effect, the
    /// implementation and where it is installed (§9.2, see
    /// [`Checker::report_shared_installs`]).
    shared_installs: Vec<(ReqId, String, String, Span)>,
    /// Cell tokens and where their `mut`s are declared and captured.
    cell_sites: HashMap<String, rows::CellSite>,
    /// Where diagnostics about the annotation being resolved are located: the
    /// declaration, operation case, statement or closure that writes it (see
    /// [`Checker::at_site`]).
    type_site: Option<Span>,
    /// The tail sites around the expression being checked in return position.
    tail_sites: Vec<TailSite>,
    /// `type` declarations by name.
    types: BTreeMap<String, &'p TypeDecl>,
    /// Parameter kinds fixed by declaration signatures.
    kinds: kinds::Kinds,
    effect_vars: HashSet<crate::types::VarId>,
    /// The parameters of the type declaration being resolved.
    decl_params: HashMap<String, Ty>,
    /// The aliases being expanded, to reject cycles.
    expanding: Vec<String>,
    /// The loops around the expression being checked, innermost last; a closure body
    /// starts with none (§2.2: a transfer does not cross a function).
    loops: Vec<LoopCtx>,
    /// The expected type of the lambda about to be checked, from the parameter of the
    /// function it is passed to: its unannotated parameters take theirs.
    context: Option<Ty>,
    lambda_hint: Option<Ty>,
    /// The `Task.scope` callbacks around the expression being checked, innermost
    /// last: the error rows of the children forked into each (§9.1).
    task_scopes: Vec<Vec<RowId>>,
    /// The prelude declarations [`crate::lift`] linked (`reversed`, the standard
    /// implementations):
    /// checked like the program's, but their types are not the program's to report.
    library: HashSet<String>,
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
            in_alternatives: 0,
            type_params: Vec::new(),
            fn_type_params: HashMap::new(),
            row_params: Vec::new(),
            rigid_rows: Vec::new(),
            omit_rigid: false,
            omitted_rigid: Vec::new(),
            omitted_vars: HashSet::new(),
            full_rows: HashMap::new(),
            current_full: None,
            direct_callee: false,
            deferred_evidence: Vec::new(),
            evidence: Vec::new(),
            row_tails: Vec::new(),
            decl_effect_args: HashMap::new(),
            effect_args_here: Vec::new(),
            canonicals: Vec::new(),
            canonical_effects: HashSet::new(),
            sites: Vec::new(),
            closures: Vec::new(),
            consuming: false,
            value_needs: None,
            param_needs_here: Vec::new(),
            decl_param_needs: HashMap::new(),
            callee_param_needs: Vec::new(),
            site_env: canonical::SiteEnv::default(),
            canonical_wraps: Vec::new(),
            labels: Vec::new(),
            inferred_exports: HashMap::new(),
            traversal_sources: HashMap::new(),
            group_tracked: HashMap::new(),
            group_alias: HashMap::new(),
            group_calls: Vec::new(),
            op_callee: false,
            want_callee_args: false,
            pending_ambient: None,
            callee_req_args: None,
            store: Store::default(),
            diags: Vec::new(),
            seen: HashSet::new(),
            traversal_misses: Vec::new(),
            site_extents: HashMap::new(),
            expr_types: HashMap::new(),
            consequential: Vec::new(),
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
            selected_effect: None,
            members: Default::default(),
            provision_plans: Default::default(),
            provision_checks: Vec::new(),
            provision_keys: Vec::new(),
            error_sets: BTreeMap::new(),
            catches: Vec::new(),
            req_frames: Vec::new(),
            cells: 0,
            shared_installs: Vec::new(),
            cell_sites: HashMap::new(),
            type_site: None,
            tail_sites: Vec::new(),
            types: BTreeMap::new(),
            kinds: Default::default(),
            effect_vars: HashSet::new(),
            decl_params: HashMap::new(),
            expanding: Vec::new(),
            loops: Vec::new(),
            context: None,
            lambda_hint: None,
            task_scopes: Vec::new(),
            library: HashSet::new(),
        }
    }

    /// Start with the diagnostics and inclusion graph of [`crate::lift`].
    pub(crate) fn with_lift(
        mut self,
        diagnostics: Vec<Diagnostic>,
        includes: BTreeMap<String, Vec<String>>,
        library: Vec<String>,
        members: members::Expansion,
    ) -> Self {
        self.members = members;
        self.library = library.into_iter().collect();
        for d in diagnostics {
            if let Some(span) = d.span {
                self.error(d.code, d.message, span);
            } else {
                self.diags.push(d);
            }
        }
        self.store.includes = std::rc::Rc::new(includes);
        self
    }

    pub(crate) fn run(mut self) -> (CheckReport, crate::provisions::Plans, members::Expansion) {
        self.infer_kinds();
        self.declare();
        self.check_requires();
        self.collect_canonicals();
        self.check_groups();
        self.validate_provisions();
        let mut types = BTreeMap::new();
        let mut signatures = BTreeMap::new();
        self.report_consequential();
        let has_error = self.diags.iter().any(|d| d.severity == Severity::Error);
        for name in self.order.clone() {
            // The standard `Iterate` implementations are the library's, not the program's.
            if name.starts_with("#members:")
                || name.starts_with(telos_syntax::library::STANDARD_ITERATE)
                || self.library.contains(&name)
            {
                continue;
            }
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
        let interfaces = self.export_interfaces();
        let mut diagnostics = self.diags;
        // The ownership pass walks the syntax tree and asks for types only to rule an
        // escape out, so it runs on ill-typed programs too: a load is rejected at the
        // first error of either kind.
        let expanded;
        let program = if self.members.is_empty() {
            self.program
        } else {
            expanded = self.members.program(self.program);
            &expanded
        };
        let owned_data = |e: &Expr| {
            self.expr_types
                .get(&ExprKey::of(e))
                .is_some_and(|types| types.iter().all(|t| self.store.owned_data(t)))
        };
        let ownership =
            crate::capture::analyze_with(program, &self.provision_plans, Some(&owned_data));
        diagnostics.extend(ownership.diagnostics);
        for d in &mut diagnostics {
            if let Some(span) = &mut d.span {
                self.members.restore(span);
            }
        }
        diagnostics.sort_by_key(|d| d.span.map(|s| (s.start, s.end)));
        let mut insertions = self.insertions;
        insertions.sort_by_key(|i| (i.span.start, i.span.end));
        insertions.dedup();
        let mut evidence = self.evidence;
        evidence.sort_by_key(|e| (e.span.start, e.span.end));
        evidence.dedup();
        let mut row_functions: Vec<String> = self.full_rows.into_keys().collect();
        row_functions.sort();
        let mut row_tails = self.row_tails;
        row_tails.sort_by_key(|s| (s.start, s.end));
        row_tails.dedup();
        let mut canonical = self.canonical_wraps;
        canonical.sort_by_key(|w| (w.span.start, w.span.end));
        (
            CheckReport {
                status: Status::of(&diagnostics),
                diagnostics,
                types,
                signatures,
                elaboration: Elaboration {
                    insertions,
                    row_functions,
                    evidence,
                    row_tails,
                    canonical,
                    labels: self.labels,
                },
                interfaces,
            },
            self.provision_plans,
            self.members,
        )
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

    /// Report each [`Checker::consequential`] miss unless a request site nested
    /// inside its site misses the same evidence for the same key: then the view was
    /// built there from a source that cannot be traversed, and that call already
    /// says so (`count(enumerate(5))` reports at `enumerate(5)` only). Independent
    /// sites, even in one declaration with the same message, are all reported.
    fn report_consequential(&mut self) {
        for (effect, key, message, site) in std::mem::take(&mut self.consequential) {
            let extent = self.site_extents.get(&site).copied().unwrap_or(site);
            let caused_inside = self.traversal_misses.iter().any(|(e, k, inner)| {
                *e == effect
                    && *k == key
                    && *inner != site
                    && extent.start <= inner.start
                    && inner.end <= extent.end
            });
            if !caused_inside {
                self.error(codes::TYPE_MISMATCH, message, site);
            }
        }
    }

    /// Record that the request anchored at `anchor` covers `text`. A `for` loop's
    /// anchor is also its synthesized requests' anchor, so extents accumulate.
    fn extend_site(&mut self, anchor: Span, text: Span) {
        let extent = self.site_extents.entry(anchor).or_insert(text);
        extent.start = extent.start.min(text.start);
        extent.end = extent.end.max(text.end);
    }

    fn error(&mut self, code: Code, message: impl Into<String>, span: Span) {
        self.report(code, Severity::Error, message.into(), Some(span));
    }

    fn incomplete(&mut self, message: impl Into<String>, span: Span) {
        self.report(codes::UNCHECKED, Severity::Incomplete, message.into(), Some(span));
    }

    /// Turn a failed constraint into a diagnostic at `span`. A mismatch of error sets
    /// in a `type-mismatch` position is reported as `undeclared-error`; an error added
    /// to a compared error set whose payload is not comparable, as `not-comparable`.
    fn check(&mut self, code: Code, span: Span, context: &str, r: Result<(), Mismatch>) -> bool {
        match r {
            Ok(()) => true,
            Err(m) => {
                let code = if m.row
                    && code == codes::TYPE_MISMATCH
                    && m.message.contains("declared error set")
                {
                    codes::UNDECLARED_ERROR
                } else if m.row && m.message.contains("values of this error set are compared") {
                    codes::NOT_COMPARABLE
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
        // Aliases and union fields may name Result errors, including named sets.
        self.declare_error_sets();
        self.declare_types();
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
        self.store.errors = std::rc::Rc::new(self.errors.clone());
        let effect_decls: Vec<&EffectDecl> = self
            .order
            .iter()
            .filter_map(|n| match self.decls.get(n) {
                Some(Global::Effect(d)) => Some(*d),
                _ => None,
            })
            .collect();
        for decl in effect_decls {
            // A generic effect's operations are resolved with its parameters as
            // variables of level 1, then generalized together.
            let generic = !decl.type_params.is_empty();
            let mut params = Vec::new();
            if generic {
                self.store.level = 1;
                for p in &decl.type_params {
                    if self.decl_params.contains_key(&p.name) {
                        let message =
                            format!("{} declares type parameter {} twice", decl.name.name, p.name);
                        self.error(codes::DUPLICATE_DECLARATION, message, p.span);
                        continue;
                    }
                    let t = self.store.fresh();
                    self.decl_params.insert(p.name.clone(), t.clone());
                    params.push(t);
                }
            }
            let mut ops: Vec<OpSig> = Vec::new();
            for c in &decl.cases {
                if ops.iter().any(|o| o.name == c.name.name) {
                    let message = format!("{} declares {} twice", decl.name.name, c.name.name);
                    self.error(codes::DUPLICATE_DECLARATION, message, c.span);
                    continue;
                }
                ops.push(self.op_sig(c));
            }
            let generic = generic.then(|| {
                self.decl_params.clear();
                self.store.level = 0;
                let mut all = vec![Ty::Tuple(params)];
                for op in &ops {
                    all.push(Ty::Tuple(op.params.clone()));
                    all.push(op.answer.clone());
                }
                Scheme { level: 0, ty: Ty::Tuple(all) }
            });
            let sig = EffectSig {
                name: decl.name.name.clone(),
                ops,
                arity: decl.type_params.len(),
                keys: decl.keys.min(decl.type_params.len()),
                param_names: decl.type_params.iter().map(|p| p.name.clone()).collect(),
                generic,
            };
            self.effects.insert(decl.name.name.clone(), sig);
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
        // Request patterns: one constructor per operation, so a match on `Effect<F, A>`
        // is exhaustive when it names every operation of F.
        let requests: Vec<(String, CtorSig)> = self
            .effects
            .values()
            .flat_map(|e| {
                e.ops.iter().map(|o| {
                    let info = CtorInfo { family: request_family(&e.name), arity: o.params.len() };
                    let kind = CtorKind::Request { effect: e.name.clone(), op: o.name.clone() };
                    (format!("{}.{}", e.name, o.name), CtorSig { info, kind })
                })
            })
            .collect();
        self.base.extend(requests);
        self.ctors = self.base.clone();
    }

    /// The signature of `effect` for one use: a generic effect's parameters are
    /// instantiated fresh, and returned with it.
    /// The signature of `effect` for a request or clause of the declaration being
    /// checked: a generic effect is instantiated with the arguments the declaration
    /// wrote for it (spec §5.6), or fresh ones. `None` for an unknown effect.
    pub(super) fn effect_here(&mut self, effect: &str, at: Span) -> Option<EffectSig> {
        self.effect_here_args(effect, at).map(|(sig, _)| sig)
    }

    /// [`Checker::effect_here`] with the effect's type arguments.
    pub(super) fn effect_here_args(
        &mut self,
        effect: &str,
        at: Span,
    ) -> Option<(EffectSig, Vec<Ty>)> {
        let (sig, args) = self.effect_sig(effect)?;
        let mut candidates = self.effect_args_here.iter().filter(|(e, _)| e == effect);
        let written = candidates.next().map(|(_, a)| a.clone());
        // Entries that write the same instance (a closure's and its enclosing
        // declaration's, say) are one key.
        let several = candidates.any(|(_, a)| {
            written.as_ref().is_none_or(|w| {
                w.len() != a.len()
                    || w.iter().zip(a).any(|(x, y)| !canonical::same(&self.store, x, y))
            })
        });
        // An operation with several possible keys gets fresh arguments. Its
        // operands and expected answer identify its slot after inference.
        if !several
            && let Some(written) = written
            && written.len() == args.len()
        {
            for (w, a) in written.iter().zip(&args) {
                self.unify(codes::TYPE_MISMATCH, at, "", a, w);
            }
        }
        Some((sig, args))
    }

    // Descriptions and patterns in a structural step belong to the selected
    // interface, even if a prerequisite supplies another instance.
    fn description_args(&mut self, effect: &str, at: Span) -> Option<(EffectSig, Vec<Ty>)> {
        if let Some((n, args)) = &self.selected_effect
            && n == effect
        {
            return self.selected_signature(effect, &args.clone(), at);
        }
        self.effect_here_args(effect, at)
    }

    fn selected_signature(
        &mut self,
        effect: &str,
        selected: &[Ty],
        at: Span,
    ) -> Option<(EffectSig, Vec<Ty>)> {
        let (sig, args) = self.effect_sig(effect)?;
        for (arg, written) in args.iter().zip(selected) {
            self.unify(codes::TYPE_MISMATCH, at, "Selected operation", arg, written);
        }
        Some((sig, args))
    }

    fn effect_sig(&mut self, effect: &str) -> Option<(EffectSig, Vec<Ty>)> {
        let mut sig = self.effects.get(effect)?.clone();
        let Some(scheme) = sig.generic.take() else { return Some((sig, Vec::new())) };
        let Ty::Tuple(mut parts) = self.store.instantiate(&scheme) else {
            return Some((sig, Vec::new()));
        };
        let mut rest = parts.split_off(1);
        let args = match parts.pop() {
            Some(Ty::Tuple(args)) => args,
            _ => Vec::new(),
        };
        for op in sig.ops.iter_mut().rev() {
            let answer = rest.pop().unwrap_or(Ty::Unknown);
            let params = match rest.pop() {
                Some(Ty::Tuple(params)) => params,
                _ => Vec::new(),
            };
            op.params = params;
            op.answer = answer;
        }
        Some((sig, args))
    }

    fn op_sig(&mut self, c: &OpCase) -> OpSig {
        let (params, answer) = self.at_site(c.span, |this| {
            let params = c.params.iter().map(|p| this.resolve(&p.ty)).collect();
            let answer = c.answer.as_ref().map_or(Ty::Unit, |t| this.resolve(t));
            (params, answer)
        });
        OpSig { name: c.name.name.clone(), params, answer }
    }

    /// `requires` names effects. The rows are inferred in
    /// [`rows`].
    fn check_requires(&mut self) {
        let program = self.program;
        let mut lists = Vec::new();
        for decl in &program.decls {
            match decl {
                Decl::Fn(d) => lists.push((d.requires.as_ref(), d.type_params.as_slice())),
                Decl::Machine(d) => lists.push((d.requires.as_ref(), &[][..])),
                _ => {}
            }
        }
        for (requires, params) in lists {
            let Some(requires) = requires else { continue };
            for name in requires.effects.iter().flatten() {
                if !params.iter().any(|p| p.name == name.name)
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
            TypeKind::Fn { params, ret, requires } => {
                let params = params.iter().map(|p| self.resolve(p)).collect();
                let ret_ty = ret.as_ref().map_or(Ty::Unit, |r| self.resolve(r));
                let full = ret.as_deref().map(full_rows_of).unwrap_or_default();
                let mark = self.effect_args_here.len();
                let req = self.callable_row(requires.as_ref(), full, node.span);
                let written = self.effect_args_here.split_off(mark);
                if !written.is_empty() {
                    self.store.reqs.set_layout(req, written);
                }
                Ty::func(params, ret_ty, req)
            }
            TypeKind::Full { payload, rows } => {
                let payload = self.resolve(payload);
                let [row] = rows.as_slice() else {
                    let at = self.type_at(node.span);
                    self.error(
                        codes::UNKNOWN_TYPE,
                        "More than one full row spread around one payload is not supported by this prototype",
                        at,
                    );
                    return Ty::Unknown;
                };
                let Some(var) = self.row_type_var(row) else { return Ty::Unknown };
                Ty::Full(Box::new(payload), Box::new(var))
            }
            TypeKind::Spread(name) => {
                let at = self.type_at(node.span);
                let message = format!(
                    "Error-set spreads such as ..{} are not supported by this prototype; spread rows in requires or after a return payload (-> B ..R)",
                    name.name
                );
                self.error(codes::UNKNOWN_TYPE, message, at);
                Ty::Unknown
            }
        }
    }

    /// The rigid variable of the written type parameter `name` used as a full row, or
    /// an error when it is not one.
    fn row_type_var(&mut self, name: &Ident) -> Option<Ty> {
        if let Some((_, t)) = self.type_params.iter().rev().find(|(n, _)| *n == name.name) {
            return Some(t.clone());
        }
        let at = self.type_at(name.span);
        let message = format!(
            "..{} spreads a row variable; declare it as a type parameter (spec §5.8)",
            name.name
        );
        self.error(codes::UNKNOWN_TYPE, message, at);
        None
    }

    /// The requirement row of the written type parameter `name`, created rigid on
    /// first use (spec §5.8: `requires R`, `..R`). `None` when `name` is no parameter.
    fn row_param(&mut self, name: &str) -> Option<ReqId> {
        if !self.type_params.iter().any(|(n, _)| n == name) {
            return None;
        }
        if let Some((_, r)) = self.row_params.iter().find(|(n, _)| n == name) {
            return Some(*r);
        }
        let level = self.store.level;
        let origin =
            Origin { span: self.type_site.unwrap_or_default(), owner: format!("row {name}") };
        let r = self.store.reqs.bounded(BTreeSet::new(), origin, level);
        self.row_params.push((name.to_owned(), r));
        self.rigid_rows.push(r);
        Some(r)
    }

    /// The effects a `requires` clause lists, with their type arguments resolved and
    /// checked and added to [`Checker::effect_args_here`]; a listed row parameter is
    /// added to `spreads` instead.
    pub(super) fn written_effects(
        &mut self,
        r: &telos_syntax::ast::Requires,
        spreads: &mut Vec<ReqId>,
    ) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        let Some(effects) = &r.effects else { return set };
        let mark = self.effect_args_here.len();
        for (i, e) in effects.iter().enumerate() {
            if let Some((_, Ty::Var(v))) = self.type_params.iter().find(|(n, _)| n == &e.name)
                && self.effect_vars.contains(v)
            {
                if !r.args.get(i).is_none_or(Vec::is_empty) {
                    self.error(
                        codes::REQUIREMENTS,
                        "An effect parameter is already applied",
                        e.span,
                    );
                    continue;
                }
                self.effect_args_here
                    .push((format!("{}{}", canonical::PARAM_SLOT, e.name), vec![Ty::Var(*v)]));
                set.insert(e.name.clone());
                continue;
            }
            if let Some(q) = self.row_param(&e.name) {
                spreads.push(q);
                continue;
            }
            if !matches!(self.decls.get(&e.name), Some(Global::Effect(_)))
                && !self.type_params.iter().any(|(n, _)| n == &e.name)
            {
                self.error(
                    codes::REQUIREMENTS,
                    format!("requires names {}, which is not an effect", e.name),
                    e.span,
                );
            }
            let args = r.args.get(i).map(Vec::as_slice).unwrap_or_default();
            let omit = if self.omit_rigid { Omit::Rigid } else { Omit::Fresh };
            let args = self.effect_args_omitting(&e.name, args, e.span, omit);
            // §5.6.6: requirements of one declaration with equal keys are one
            // requirement; their determined arguments are unified.
            if set.contains(&e.name) && self.merge_same_key(mark, &e.name, &args, e.span) {
                continue;
            }
            if !args.is_empty() {
                self.effect_args_here.push((e.name.clone(), args));
            }
            set.insert(e.name.clone());
        }
        set
    }

    /// The effect names and row variables a `requires` clause writes, plus the
    /// requirement projections of `full` rows. Type arguments of generic effects are
    /// resolved and checked; rows hold effect names only.
    fn row_parts(
        &mut self,
        requires: Option<&telos_syntax::ast::Requires>,
        full: Vec<Ident>,
    ) -> (Option<BTreeSet<String>>, Vec<ReqId>) {
        let mut spreads = Vec::new();
        let mut names = None;
        if let Some(r) = requires {
            for spread in &r.spreads {
                match self.row_param(&spread.name) {
                    Some(q) => spreads.push(q),
                    None => {
                        let at = self.type_at(spread.span);
                        let message = format!(
                            "..{} spreads a requirement row; declare it as a type parameter (spec §5.8)",
                            spread.name
                        );
                        self.error(codes::REQUIREMENTS, message, at);
                    }
                }
            }
            if r.effects.is_some() {
                names = Some(self.written_effects(r, &mut spreads));
            }
        }
        for row in &full {
            if let Some(q) = self.row_param(&row.name) {
                spreads.push(q);
            }
        }
        spreads.sort_unstable();
        spreads.dedup();
        (names, spreads)
    }

    /// Resolve the type arguments written after an effect name in an `impl ... for`
    /// header, which writes every one (spec §5.6.6), checking their number against
    /// its declaration.
    fn effect_args(&mut self, effect: &str, args: &[Type], span: Span) -> Vec<Ty> {
        self.effect_args_omitting(effect, args, span, Omit::Forbid)
    }

    /// Resolve the type arguments written after an effect name, checking their
    /// number against its declaration. Where `omit` allows, trailing determined
    /// arguments may be left out (spec §5.6.6): each stands for a distinct type the
    /// evidence fixes, added here as `omit` says.
    pub(super) fn effect_args_omitting(
        &mut self,
        effect: &str,
        args: &[Type],
        span: Span,
        omit: Omit,
    ) -> Vec<Ty> {
        let mut resolved = self.resolve_args(effect, args);
        let Some(sig) = self.effects.get(effect) else { return resolved };
        let (arity, keys) = (sig.arity, sig.keys);
        let names = sig.param_names.clone();
        let least = if omit == Omit::Forbid { arity } else { keys };
        if args.len() < least || args.len() > arity {
            let at = self.type_at(span);
            let message = if keys == arity {
                format!("{effect} takes {arity} type argument(s), got {}", args.len())
            } else if omit == Omit::Forbid && args.len() >= keys && args.len() < arity {
                format!(
                    "An implementation head writes every type argument of {effect}, its determined parameters {} included; got {} of {arity} (spec §5.6.6)",
                    names[keys..].join(", "),
                    args.len()
                )
            } else {
                format!(
                    "{effect} takes {keys} to {arity} type argument(s): its key {} and then, optionally, its determined {}; got {} (spec §5.6.6)",
                    names[..keys].join(", "),
                    names[keys..].join(", "),
                    args.len()
                )
            };
            self.error(codes::UNKNOWN_TYPE, message, at);
            return resolved;
        }
        if resolved.len() < arity {
            let key_args: Vec<String> = resolved[..keys].iter().map(|t| self.fmt(t)).collect();
            for name in &names[resolved.len()..] {
                let t = match omit {
                    Omit::Rigid => {
                        let shown = format!("{name} of {effect}<{}>", key_args.join(", "));
                        let t = self.store.rigid(&shown);
                        if let Ty::Var(v) = t {
                            self.omitted_vars.insert(v);
                        }
                        self.omitted_rigid.push(t.clone());
                        t
                    }
                    Omit::Fresh | Omit::Forbid => self.store.fresh(),
                };
                resolved.push(t);
            }
        }
        resolved
    }

    /// The number of key parameters of `effect` (spec §5.6.6): all of them for an
    /// effect without determined parameters, or an unknown one.
    pub(super) fn key_count(&self, effect: &str) -> Option<usize> {
        self.effects.get(effect).map(|s| s.keys)
    }

    /// The names of the determined parameters of `effect`.
    pub(super) fn determined_names(&self, effect: &str) -> Vec<String> {
        self.effects.get(effect).map(|s| s.param_names[s.keys..].to_vec()).unwrap_or_default()
    }

    /// A second requirement of `effect` in one row: when the effect has determined
    /// parameters and its keys equal an earlier entry's, it is that requirement and
    /// its determined arguments are unified with the earlier ones (spec §5.6.6).
    fn merge_same_key(&mut self, mark: usize, effect: &str, args: &[Ty], span: Span) -> bool {
        let Some(keys) = self.key_count(effect) else { return false };
        let Some((_, earlier)) = self.effect_args_here[mark..]
            .iter()
            .find(|(e, a)| {
                e == effect
                    && a.len() == args.len()
                    && keys <= a.len()
                    && a[..keys].iter().zip(args).all(|(x, y)| canonical::same(&self.store, x, y))
            })
            .cloned()
        else {
            return false;
        };
        let at = self.type_at(span);
        for (a, b) in earlier[keys..].iter().zip(&args[keys..]) {
            // Two abbreviations of the same requirement share one abstract
            // output. An explicit output refines an omitted one in either order.
            let omitted =
                |t: &Ty| matches!(self.store.prune(t),Ty::Var(v) if self.omitted_vars.contains(&v));
            if omitted(b) {
                self.store.release(b)
            } else if omitted(a) {
                self.store.release(a)
            }
            self.unify(codes::TYPE_MISMATCH, at, "", a, b);
        }
        true
    }

    /// The row of a callable type `fn(..) -> B requires ...`. Without a clause it is
    /// inferred (or the full row's projection); a written clause of effect names only
    /// is fixed; spreads join the row variables (spec §5.8).
    fn callable_row(
        &mut self,
        requires: Option<&telos_syntax::ast::Requires>,
        full: Vec<Ident>,
        span: Span,
    ) -> ReqId {
        let (names, spreads) = self.row_parts(requires, full);
        let level = self.store.level;
        match (names, spreads.as_slice()) {
            (None, [one]) if requires.is_none_or(|r| r.effects.is_some()) => *one,
            (None, spreads) => {
                let r = self.store.req();
                for q in spreads {
                    self.store.reqs.flow(*q, r);
                }
                r
            }
            (Some(names), []) => {
                let origin = Origin { span: self.type_at(span), owner: "callable type".into() };
                self.store.reqs.bounded(names, origin, level)
            }
            (Some(names), [one]) if names.is_empty() => *one,
            (Some(names), spreads) => {
                // `requires { Logger, ..R }`: what a callback needs beyond the listed
                // effects goes to `R`.
                let r = self.store.req();
                self.store.reqs.add(r, names.iter().cloned());
                for q in spreads {
                    self.store.reqs.flow(*q, r);
                }
                if let [one] = spreads {
                    self.store.reqs.edge(r, *one, names);
                }
                r
            }
        }
    }

    /// `Impl<A, B, E>` (spec §6.1.8): an installer of effect `E` configured with
    /// arguments of types `A` and `B`.
    fn resolve_installer(&mut self, args: &[Type], span: Span) -> Ty {
        let Some((last, params)) = args.split_last() else {
            self.error(
                codes::UNKNOWN_TYPE,
                "Impl<...> names at least the implemented effect",
                span,
            );
            return Ty::Unknown;
        };
        let TypeKind::Name { name, args: effect_args } = &last.kind else {
            self.error(
                codes::UNKNOWN_TYPE,
                "Installation contracts with failures or requirements inside Impl<...> are not supported by this prototype",
                span,
            );
            return Ty::Unknown;
        };
        if !matches!(self.decls.get(&name.name), Some(Global::Effect(_))) {
            let message = format!(
                "The last argument of Impl<...> must name an effect; {} is not one",
                name.name
            );
            self.error(codes::UNKNOWN_TYPE, message, span);
            return Ty::Unknown;
        }
        let args = self.effect_args(&name.name, effect_args, span);
        let params = params.iter().map(|p| self.resolve(p)).collect();
        let deps = self.store.req();
        Ty::Handler(Box::new(HandlerTy {
            name: String::new(),
            effect: name.name.clone(),
            args,
            params,
            answer: None,
            input: None,
            deps,
        }))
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
            "Range" => Some(Ty::Range),
            "Stepped" => Some(Ty::View(ViewTy::Stepped)),
            "Scalars" => Some(Ty::View(ViewTy::Scalars)),
            _ => None,
        };
        if let Some(ty) = simple {
            return if arity(self, 0) { ty } else { Ty::Unknown };
        }
        if let Some((_, t)) = self.type_params.iter().rev().find(|(n, _)| n == name) {
            let t = t.clone();
            return if arity(self, 0) { t } else { Ty::Unknown };
        }
        match name {
            "Impl" => return self.resolve_installer(args, span),
            // `Effect<F, A>`: a request description of effect F answering A (spec §5.9).
            "Effect" => {
                if let [f] = args {
                    return Ty::Packed(Box::new(self.interface_arg(f)));
                }
                if args.len() != 2 {
                    self.error(codes::UNKNOWN_TYPE, "Effect takes one or two type arguments", span);
                    return Ty::Unknown;
                }
                let effect = Box::new(self.interface_arg(&args[0]));
                return Ty::Request(effect, Box::new(self.resolve(&args[1])));
            }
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
        if let Some(t) = self.decl_params.get(name).cloned() {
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
        self.closures.clear();
        let mut sigs = Vec::new();
        for decl in group {
            let sig = self.signature(*decl);
            self.globals.insert(decl.name().to_owned(), Scheme::mono(sig.clone()));
            sigs.push(sig);
        }
        self.group_tracked.clear();
        self.group_alias.clear();
        self.group_calls.clear();
        for decl in group {
            if let Checked::Fn(d) = decl
                && telos_syntax::ast::Requires::bound(d.requires.as_ref()).is_none()
            {
                let shared = self.group_alias.values().next().cloned();
                let shared = shared.unwrap_or_else(|| decl.name().to_owned());
                self.group_alias.insert(decl.name().to_owned(), shared);
            }
            if let Checked::Fn(d) = decl
                && telos_syntax::ast::Requires::bound(d.requires.as_ref()).is_some()
            {
                let written = self.decl_effect_args.get(decl.name()).cloned().unwrap_or_default();
                let mut tracked = canonical::requirements(d.requires.as_ref(), &written);
                tracked.retain(|(e, _)| self.tracked_effect(e));
                if !tracked.is_empty() {
                    self.group_tracked.insert(decl.name().to_owned(), tracked);
                }
            }
        }
        for (decl, sig) in group.iter().zip(&sigs) {
            match decl {
                Checked::Fn(d) => self.check_fn(d, sig),
                Checked::Impl(d) => self.check_impl(d, sig),
                Checked::Machine(d) => self.check_machine(d, sig),
            }
        }
        // The group's type parameters: what its signatures mention, generalized next.
        let mut generic = std::collections::HashSet::new();
        for sig in &sigs {
            self.store.free_vars(sig, &mut generic);
        }
        for (ty, span) in std::mem::take(&mut self.deferred_compare) {
            if let Some(bad) = self.store.incomparable(&ty) {
                let message = format!("{} values cannot be compared with == or !=", self.fmt(&bad));
                self.error(codes::NOT_COMPARABLE, message, span);
                continue;
            }
            self.store.require_comparable(&ty);
            if matches!(self.store.prune(&ty), Ty::Var(_)) || self.store.compares_var(&ty, &generic)
            {
                self.incomplete(
                    "Comparison of a value whose type is generic here; that it is comparable is not checked",
                    span,
                );
            }
        }
        self.decide_sites();
        self.route_group_calls();
        for (decl, sig) in group.iter().zip(&sigs) {
            if let Checked::Impl(d) = decl {
                self.export_prerequisites(&d.name.name, sig);
            }
        }
        self.check_deferred();
        self.report_violations();
        self.report_shared_installs();
        // Type parameters are rigid only inside their declaration; generalized after.
        self.decide_evidence();
        for (_, written) in std::mem::take(&mut self.fn_type_params) {
            for (_, t) in written {
                self.store.release(&t);
            }
        }
        for t in std::mem::take(&mut self.omitted_rigid) {
            self.store.release(&t);
        }
        for r in std::mem::take(&mut self.rigid_rows) {
            self.store.reqs.release(r);
        }
        self.store.level = 0;
        self.group_tracked.clear();
        for (decl, sig) in group.iter().zip(sigs) {
            if let Checked::Fn(d) = decl {
                self.export_requirements(d, &sig);
            }
            self.globals.insert(decl.name().to_owned(), Scheme { level: 0, ty: sig });
        }
        for shared in std::mem::take(&mut self.group_alias).into_values() {
            self.inferred_exports.remove(&shared);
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

    /// The types of `params`. The instances a callable parameter's `requires` clause
    /// writes are its own ([`Checker::param_needs_here`]), not the declaration's.
    fn param_types(&mut self, params: &[Param]) -> Vec<Ty> {
        let mut needs = Vec::new();
        let types = params
            .iter()
            .map(|p| {
                let mark = self.effect_args_here.len();
                let t = self.resolve_or_fresh(p.ty.as_ref());
                self.effect_args_here.truncate(mark);
                let written = match &t {
                    Ty::Fn(_, _, q) => self.store.reqs.layout(*q).cloned(),
                    _ => None,
                };
                needs.push(written);
                t
            })
            .collect();
        self.param_needs_here = needs;
        types
    }

    fn signature(&mut self, decl: Checked<'p>) -> Ty {
        self.omit_rigid = true;
        let sig = self.at_site(decl.span(), |this| this.signature_at(decl));
        self.omit_rigid = false;
        sig
    }

    fn signature_at(&mut self, decl: Checked<'p>) -> Ty {
        let type_params = match decl {
            Checked::Fn(d) => d.type_params.as_slice(),
            Checked::Impl(d) => d.type_params.as_slice(),
            Checked::Machine(_) => &[],
        };
        let mut written: Vec<(String, Ty)> = Vec::new();
        for p in type_params {
            if written.iter().any(|(n, _)| *n == p.name) {
                let message = format!("{} declares type parameter {} twice", decl.name(), p.name);
                self.error(codes::DUPLICATE_DECLARATION, message, p.span);
                continue;
            }
            let var = self.store.rigid(&p.name);
            if self.kinds.parameters.contains(&p.span)
                && let Ty::Var(v) = var
            {
                self.effect_vars.insert(v);
            }
            written.push((p.name.clone(), var));
        }
        self.fn_type_params.insert(decl.name().to_owned(), written.clone());
        self.type_params = written;
        self.row_params.clear();
        self.effect_args_here.clear();
        if let Checked::Impl(d) = decl {
            let args = self.effect_args(&d.effect.name, &d.effect_args, d.effect.span);
            self.effect_args_here.push((d.effect.name.clone(), args));
        }
        let params = self.param_types(decl.params());
        let param_needs: Vec<(usize, canonical::Tracked)> =
            std::mem::take(&mut self.param_needs_here)
                .into_iter()
                .enumerate()
                .filter_map(|(i, n)| Some((i, n?)))
                .collect();
        if matches!(decl, Checked::Fn(_)) && !param_needs.is_empty() {
            self.decl_param_needs.insert(decl.name().to_owned(), param_needs);
        }
        let sig = match decl {
            Checked::Fn(d) => {
                let ret = self.resolve_or_fresh(d.ret.as_ref());
                if let Ty::Full(_, row) = &ret {
                    self.full_rows.insert(d.name.name.clone(), (**row).clone());
                }
                let owner = d.name.name.clone();
                let full = d.ret.as_ref().map(full_rows_of).unwrap_or_default();
                let req = self.decl_row(d.requires.as_ref(), full, owner, d.span);
                Ty::func(params, ret, req)
            }
            Checked::Impl(d) => {
                let fails = self.store.open_row();
                self.setup_fails.insert(d.name.name.clone(), fails);
                let resumes = d.clauses.iter().any(|c| c.resume.is_some());
                // A completion clause gives the installation its own answer type,
                // distinct from the handled expression's (spec §13.1 answer contracts).
                let answer = (resumes || d.completion.is_some()).then(|| self.store.fresh());
                let input = d.completion.as_ref().map(|_| self.store.fresh());
                let owner = format!("impl {}", d.name.name);
                let deps = self.decl_row(d.requires.as_ref(), Vec::new(), owner, d.span);
                let args = self
                    .effect_args_here
                    .iter()
                    .find(|(e, _)| *e == d.effect.name)
                    .map(|(_, a)| a.clone())
                    .unwrap_or_default();
                Ty::Handler(Box::new(HandlerTy {
                    name: d.name.name.clone(),
                    effect: d.effect.name.clone(),
                    args,
                    params,
                    answer,
                    input,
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
                    args: Vec::new(),
                    params,
                    answer: None,
                    input: None,
                    deps,
                }))
            }
        };
        self.type_params.clear();
        self.row_params.clear();
        let args = std::mem::take(&mut self.effect_args_here);
        self.decl_effect_args.insert(decl.name().to_owned(), args);
        sig
    }

    /// Decide the evidence each call of a full-row function passes (spec §5.8.1): the
    /// completion projection its row was bound to, or the caller's own row.
    fn decide_evidence(&mut self) {
        use crate::report::{RowEvidence, RowShape, Wrap};
        for (span, row, enclosing) in std::mem::take(&mut self.deferred_evidence) {
            let shape = match self.store.prune(&row) {
                Ty::Shape(fail, absent) => RowShape::Known(match (fail.is_some(), absent) {
                    (false, false) => None,
                    (false, true) => Some(Wrap::Some),
                    (true, false) => Some(Wrap::Ok),
                    (true, true) => Some(Wrap::OkSome),
                }),
                Ty::Var(_) if self.store.rigid_of(&row).is_none() => RowShape::Known(None),
                r if enclosing.as_ref().is_some_and(|e| {
                    self.store.rigid_of(e).is_some()
                        && self.store.rigid_of(e) == self.store.rigid_of(&r)
                }) =>
                {
                    RowShape::Inherited
                }
                r => {
                    let message = format!(
                        "This call's full row {} is neither a concrete completion projection nor the caller's own row; not supported by this prototype",
                        self.fmt(&r)
                    );
                    self.error(codes::TYPE_MISMATCH, message, span);
                    continue;
                }
            };
            self.evidence.push(RowEvidence { span, shape });
        }
    }

    /// The requirement row of a function or closure with its written row variables
    /// (spec §5.8): a written clause bounds the body as [`Checker::declared_row`] does,
    /// and each spread row (and the requirement projection of a full return row)
    /// flows into it. A row with spreads stays bounded only while the group is
    /// checked; released, its copies follow each call's row arguments.
    pub(super) fn decl_row(
        &mut self,
        requires: Option<&telos_syntax::ast::Requires>,
        full: Vec<Ident>,
        owner: String,
        span: Span,
    ) -> ReqId {
        let (names, spreads) = self.row_parts(requires, full);
        let row = match names {
            Some(names) => {
                let level = self.store.level;
                let r = self.store.reqs.bounded(names, Origin { span, owner }, level);
                if !spreads.is_empty() {
                    self.rigid_rows.push(r);
                }
                r
            }
            None => self.store.req(),
        };
        for q in spreads {
            self.store.reqs.flow(q, row);
        }
        row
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
        let mut requires = req.map(|q| self.store.reqs.effects(q)).unwrap_or_default();
        let member_rows = req.map(|q| self.member_reports(q)).unwrap_or_default();
        if let Some(c) = req.and_then(|q| self.store.reqs.contract(q)) {
            for f in &c.folds {
                if f.dispatch {
                    requires.push(f.key.clone())
                }
                requires.extend(f.needs.iter().map(|(e, _)| e.clone()));
            }
        }
        requires.sort();
        requires.dedup();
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
        let exported = self.export_signature(decl, ty);
        Signature {
            kind,
            ty: formatted,
            params,
            result,
            effect,
            requires,
            declared,
            callback_params,
            member_row: member_rows.first().cloned(),
            member_rows,
            fields: exported.fields,
            result_type: exported.result_type,
            written_result: exported.written_result,
            type_vars: exported.type_vars,
            instances: exported.instances,
        }
    }
}

// --- dependencies ----------------------------------------------------------------------------------

/// Global names a declaration's bodies mention (an over-approximation of its global
/// dependencies). A name is left out only where a local binding certainly shadows it:
/// a spurious edge would merge the declaration into its callee's group, where the
/// callee is still monomorphic and its type parameters clash with the caller's.
fn mentions(decl: Checked<'_>) -> HashSet<String> {
    let mut m = Mentions::default();
    match decl {
        Checked::Fn(d) => {
            m.bind_params(&d.params);
            m.stmts(&d.body.stmts);
        }
        Checked::Impl(d) => {
            // Parameters and setup bindings are in scope in every clause (`check_impl`).
            m.bind_params(&d.params);
            m.stmts_open(&d.init);
            for c in &d.clauses {
                m.scoped(|m| {
                    c.patterns.iter().for_each(|p| m.bind_pattern(p));
                    if let Some(k) = &c.resume {
                        m.bind(&k.name);
                    }
                    m.expr(&c.body);
                });
            }
        }
        Checked::Machine(d) => {
            m.bind_params(&d.params);
            m.stmts_open(&d.init);
            m.expr(&d.initial);
            for c in &d.clauses {
                m.scoped(|m| {
                    m.bind_pattern(&c.state);
                    c.patterns.iter().for_each(|p| m.bind_pattern(p));
                    m.expr(&c.body);
                });
            }
        }
    }
    m.out
}

/// The walk behind [`mentions`]: the names mentioned so far, and the local names in
/// scope at the current point (innermost last; shadowing only needs membership).
#[derive(Default)]
struct Mentions {
    out: HashSet<String>,
    bound: Vec<String>,
}

impl Mentions {
    /// Run `f` in a nested scope: bindings it makes end with it.
    fn scoped(&mut self, f: impl FnOnce(&mut Self)) {
        let depth = self.bound.len();
        f(self);
        self.bound.truncate(depth);
    }

    fn bind(&mut self, name: &str) {
        if name != "_" {
            self.bound.push(name.to_owned());
        }
    }

    fn bind_params(&mut self, params: &[Param]) {
        params.iter().for_each(|p| self.bind(&p.name.name));
    }

    fn bind_pattern(&mut self, p: &telos_syntax::ast::Pattern) {
        use telos_syntax::ast::PatternKind;
        match &p.kind {
            PatternKind::Wild | PatternKind::Lit(_) | PatternKind::Range { .. } => {}
            PatternKind::Bind(name) => self.bind(&name.name),
            PatternKind::Alias { pattern, name, .. } => {
                self.bind_pattern(pattern);
                self.bind(&name.name);
            }
            PatternKind::Tuple(items)
            | PatternKind::Or(items)
            | PatternKind::Ctor { args: items, .. }
            | PatternKind::Request { args: items, .. } => {
                items.iter().for_each(|i| self.bind_pattern(i));
            }
            PatternKind::Record { fields, rest } => {
                for f in fields {
                    match &f.pattern {
                        Some(p) => self.bind_pattern(p),
                        None => self.bind(&f.name.name),
                    }
                }
                if let Some(rest) = rest {
                    self.bind(&rest.name);
                }
            }
        }
    }

    /// A block: its bindings end with it.
    fn stmts(&mut self, stmts: &[Stmt]) {
        self.scoped(|m| m.stmts_open(stmts));
    }

    /// Statements whose bindings stay in scope after them (a setup).
    fn stmts_open(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            match &s.kind {
                // The initializer is checked before the name is bound.
                StmtKind::Let { name, init, .. } => {
                    self.expr(init);
                    self.bind(&name.name);
                }
                StmtKind::LetPattern { pattern, init } => {
                    self.expr(init);
                    self.bind_pattern(pattern);
                }
                StmtKind::Assign { value, .. } => self.expr(value),
                StmtKind::SetField { path, value, .. } => {
                    for selector in path {
                        if let telos_syntax::ast::Selector::Index { index, .. } = selector {
                            self.expr(index);
                        }
                    }
                    self.expr(value);
                }
                StmtKind::Expr(e) => self.expr(e),
            }
        }
    }

    fn arms(&mut self, arms: &[telos_syntax::ast::MatchArm]) {
        for arm in arms {
            self.scoped(|m| {
                m.bind_pattern(&arm.pattern);
                arm.guard.iter().for_each(|g| m.expr(g));
                m.expr(&arm.body);
            });
        }
    }

    fn expr(&mut self, e: &Expr) {
        use telos_syntax::ast::{Arg, Else, LoopKind};
        match &e.kind {
            ExprKind::Var(name) => {
                if !self.bound.iter().any(|b| b == name) {
                    self.out.insert(name.clone());
                }
            }
            ExprKind::Tuple(items) | ExprKind::Provision(items) | ExprKind::List(items) => {
                items.iter().for_each(|i| self.expr(i));
            }
            ExprKind::Block(b) => self.stmts(&b.stmts),
            ExprKind::Lambda(l) => self.scoped(|m| {
                m.bind_params(&l.params);
                m.stmts(&l.body.stmts);
            }),
            ExprKind::If(i) => {
                let mut next = Some(&**i);
                while let Some(i) = next.take() {
                    self.expr(&i.cond);
                    self.stmts(&i.then.stmts);
                    match &i.otherwise {
                        Some(Else::Block(b)) => self.stmts(&b.stmts),
                        Some(Else::If(inner)) => next = Some(inner),
                        None => {}
                    }
                }
            }
            ExprKind::Negate(x) => self.expr(x),
            ExprKind::Propagate { operand, .. } | ExprKind::Forward { operand, .. } => {
                self.expr(operand);
            }
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index { object: left, index: right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Member { object, .. } | ExprKind::Request(object, _) => self.expr(object),
            // Lifted before checking (see `lift`); added after it.
            ExprKind::Impl(_) | ExprKind::Incoming { .. } | ExprKind::Evidence(_) => {}
            ExprKind::Call { callee, args, .. } => {
                self.expr(callee);
                for a in args {
                    if let Arg::Expr(a) = a {
                        self.expr(a);
                    }
                }
            }
            ExprKind::With(w) => {
                self.expr(&w.implementation);
                // `as alias` names the installation inside the handled body.
                self.scoped(|m| {
                    if let Some(alias) = &w.alias {
                        m.bind(&alias.name);
                    }
                    m.expr(&w.body);
                });
            }
            ExprKind::Match(m) => {
                self.expr(&m.scrutinee);
                self.arms(&m.arms);
            }
            ExprKind::Catch { operand, arms, .. } => {
                self.expr(operand);
                self.arms(arms);
            }
            ExprKind::CausedBy { error, cause, .. } => {
                self.expr(error);
                self.expr(cause);
            }
            ExprKind::Record(entries) => {
                for entry in entries {
                    match entry {
                        telos_syntax::ast::RecordEntry::Field { value, .. } => self.expr(value),
                        telos_syntax::ast::RecordEntry::Spread(e) => self.expr(e),
                    }
                }
            }
            ExprKind::Absent { operand, .. } => self.expr(operand),
            ExprKind::OptionalMember { object, .. } => self.expr(object),
            ExprKind::Coalesce { value, fallback, .. } => {
                self.expr(value);
                self.expr(fallback);
            }
            ExprKind::Interp(parts) => {
                for part in parts {
                    if let telos_syntax::ast::InterpPart::Expr(e) = part {
                        self.expr(e);
                    }
                }
            }
            ExprKind::Loop(l) => match &l.kind {
                LoopKind::Loop => self.stmts(&l.body.stmts),
                LoopKind::While(cond) => {
                    self.expr(cond);
                    self.stmts(&l.body.stmts);
                }
                LoopKind::For { binder, items, .. } => {
                    self.expr(items);
                    self.scoped(|m| {
                        m.bind_pattern(binder);
                        m.stmts(&l.body.stmts);
                    });
                }
            },
            ExprKind::Break(value) | ExprKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::TypePath(..)
            | ExprKind::Unit
            | ExprKind::Continue => {}
        }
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
