//! Types, type variables, error rows and unification: a port of `src/check/types.ts`.
//!
//! Variables and rows live in a [`Store`] (union-find by index), so a trial
//! unification can be undone by restoring a clone of the store. The checker uses that
//! to try the completions of §8.3.2 (`x`, `Some(x)`, `Ok(x)`, `Ok(Some(x))`) in order.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use telos_ir::FixedInt;

use crate::requirements::{ReqId, Reqs};

mod data;

pub(crate) use data::{Alt, UnionDef};

/// A type variable (an index into [`Store`]).
pub(crate) type VarId = usize;
/// An error row (an index into [`Store`]).
pub(crate) type RowId = usize;

/// The type of a traversal view (spec §2.3.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewTy {
    /// `Stepped`: what `Range.by(range, step)` returns.
    Stepped,
    /// `Scalars`: what `String.scalars(text)` returns.
    Scalars,
}

impl ViewTy {
    /// How the type is written.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Stepped => "Stepped",
            Self::Scalars => "Scalars",
        }
    }

    /// The type of the items `for` binds.
    pub(crate) fn item(self) -> Ty {
        match self {
            Self::Scalars => Ty::Str,
            Self::Stepped => Ty::Int,
        }
    }
}

/// A checker type.
#[derive(Clone, Debug)]
pub(crate) enum Ty {
    Int,
    /// A fixed-width integer type (spec §2.3.9).
    Fixed(FixedInt),
    /// A finite binary64 float (provisional: audit decision P9).
    Float,
    Str,
    Bool,
    Unit,
    /// No value: a failure or an unreachable branch.
    Never,
    Tuple(Vec<Ty>),
    Result(Box<Ty>, RowId),
    Option(Box<Ty>),
    /// `List<T>` (provisional: audit decision P6).
    List(Box<Ty>),
    /// `Range`: an inclusive range of `Int`s (spec §2.3.7).
    Range,
    /// A traversal view (spec §2.3.8): `Stepped`, `Reversed<Range>`,
    /// `Reversed<Stepped>` or `Scalars`. Closed and ground until user-defined
    /// iteration makes them library types.
    View(ViewTy),
    /// A reified error occurrence; only `Err(...)` and patterns hold one without raising it.
    Error(RowId),
    /// Parameters, result and the requirement row of a call.
    Fn(Vec<Ty>, Box<Ty>, ReqId),
    /// The private state of a machine.
    State(String),
    /// An effect name used as a value: `Bank.Withdraw` selects through the default route.
    Effect(String),
    /// A live installation reference (`given h as r`, or a parameter typed with an effect).
    Live(String),
    /// An `impl` or `machine` before configuration.
    Handler(Box<HandlerTy>),
    /// A configured implementation, ready for `given`.
    Config(Box<ConfigTy>),
    /// A record: its known fields, and the remainder `..r` (a variable later bound to
    /// another record) or `None` when closed (§2.3.2).
    Record(BTreeMap<String, Ty>, Option<Box<Ty>>),
    /// A declared tagged union with its type arguments (§2.3.3).
    Union(String, Vec<Ty>),
    /// `Effect<F, A>`: a request description of an operation of `F` answering
    /// `A` (spec §5.9).
    Request(Box<Ty>, Box<Ty>),
    /// `Effect<F>` hides the answer, never the interface or its instance keys.
    Packed(Box<Ty>),
    /// A nominal, fully applied interface key. Never a live capability.
    Interface(String, Vec<Ty>),
    /// `B ..R` (spec §5.8.1): the payload `B` around which the full computation row
    /// `R` (a variable, or a [`Ty::Shape`] once bound) adds its completion layers.
    /// Pruning a `Full` whose row is bound gives the concrete type.
    Full(Box<Ty>, Box<Ty>),
    /// The completion projection a full row variable is bound to: an outer result
    /// layer with its error set, and an absence layer (§8.3.1).
    Shape(Option<RowId>, bool),
    /// A type variable; a rigid one (a written type parameter) is a variable whose
    /// slot says so ([`Store::rigid`]).
    Var(VarId),
    /// Not checked. Always introduced together with an `incomplete` or `error` diagnostic.
    Unknown,
}

/// An `impl` or `machine` value before configuration.
#[derive(Clone, Debug)]
pub(crate) struct HandlerTy {
    pub(crate) name: String,
    pub(crate) effect: String,
    /// The implemented effect's type arguments (spec §5.6): `Int` of `Display<Int>`.
    pub(crate) args: Vec<Ty>,
    pub(crate) params: Vec<Ty>,
    /// The installation answer of explicit continuation clauses and the completion clause.
    pub(crate) answer: Option<Ty>,
    /// What the completion clause takes: the handled expression's value. `None`
    /// without one (the answer is then the handled expression's type).
    pub(crate) input: Option<Ty>,
    /// What setup and clauses require: due where the handler is installed.
    pub(crate) deps: ReqId,
}

/// A configured implementation.
#[derive(Clone, Debug)]
pub(crate) struct ConfigTy {
    pub(crate) name: String,
    pub(crate) effect: String,
    /// The implemented effect's type arguments.
    pub(crate) args: Vec<Ty>,
    pub(crate) answer: Option<Ty>,
    pub(crate) input: Option<Ty>,
    pub(crate) deps: ReqId,
}

impl Ty {
    pub(crate) fn tuple(items: Vec<Ty>) -> Ty {
        if items.is_empty() { Ty::Unit } else { Ty::Tuple(items) }
    }

    pub(crate) fn func(params: Vec<Ty>, ret: Ty, req: ReqId) -> Ty {
        Ty::Fn(params, Box::new(ret), req)
    }

    pub(crate) fn result(ok: Ty, row: RowId) -> Ty {
        Ty::Result(Box::new(ok), row)
    }

    pub(crate) fn option(item: Ty) -> Ty {
        Ty::Option(Box::new(item))
    }

    pub(crate) fn list(item: Ty) -> Ty {
        Ty::List(Box::new(item))
    }
}

/// A failed constraint; the checker turns it into a located diagnostic.
#[derive(Clone, Debug)]
pub(crate) struct Mismatch {
    pub(crate) message: String,
    /// The failure came from an error set, not from the shape of a type.
    pub(crate) row: bool,
}

impl Mismatch {
    fn shape(message: String) -> Self {
        Self { message, row: false }
    }

    fn row(message: String) -> Self {
        Self { message, row: true }
    }
}

type Unify<T = ()> = Result<T, Mismatch>;

#[derive(Clone, Debug)]
struct VarSlot {
    bound: Option<Ty>,
    level: u32,
    /// A written type parameter (`fn f<A>`): it never binds, and equals only itself
    /// or what a local equation ([`Store::assume`]) makes it.
    rigid: Option<String>,
}

#[derive(Clone, Debug)]
struct RowSlot {
    link: Option<RowId>,
    names: BTreeSet<String>,
    fixed: bool,
    level: u32,
    /// Values of this error set are compared with `==`: every member's payload must
    /// be comparable, including members inference adds later.
    comparable: bool,
}

/// A generalized type: variables deeper than `level` are copied on each use.
#[derive(Clone, Debug)]
pub(crate) struct Scheme {
    pub(crate) level: u32,
    pub(crate) ty: Ty,
}

impl Scheme {
    /// A type used as is (nothing is copied on use).
    pub(crate) fn mono(ty: Ty) -> Self {
        Self { level: u32::MAX, ty }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Unify,
    Flow,
}

/// The copies made by one instantiation.
struct Maps<'a> {
    tmap: &'a mut HashMap<VarId, Ty>,
    rmap: &'a mut HashMap<RowId, RowId>,
    qmap: &'a mut HashMap<ReqId, ReqId>,
}

/// Type variables and rows. Cloning it takes a snapshot.
#[derive(Clone, Debug, Default)]
pub(crate) struct Store {
    vars: Vec<VarSlot>,
    /// The declared tagged unions, for widening and coverage.
    pub(crate) unions: Rc<BTreeMap<String, UnionDef>>,
    rows: Vec<RowSlot>,
    /// Requirement rows.
    pub(crate) reqs: Reqs,
    /// The level new variables are created at (1 while a declaration group is checked).
    pub(crate) level: u32,
    /// Local type equations on rigid variables, innermost last: an arm matching a
    /// request refines the answer parameter of `Effect<F, A>` (spec §5.9.1).
    equations: Vec<(VarId, Ty)>,
    /// While [`Store::refine`] runs: a rigid variable met by another type is assumed
    /// equal to it instead of failing.
    refining: bool,
    /// The declared errors' payload types, for comparability.
    pub(crate) errors: Rc<BTreeMap<String, Vec<Ty>>>,
    /// Interface inclusion (spec §5.6.5): each effect's transitively included effects.
    pub(crate) includes: Rc<BTreeMap<String, Vec<String>>>,
}

/// An implementation without a name a program can write: an installer type
/// `Impl<A, E>` (empty name) or an implementation expression (`impl E#offset`).
fn anonymous(name: &str) -> bool {
    name.is_empty() || name.starts_with("impl ")
}

fn row_text<'a>(names: impl IntoIterator<Item = &'a String>) -> String {
    let mut list: Vec<&str> = names.into_iter().map(String::as_str).collect();
    list.sort_unstable();
    if list.is_empty() { "Never".into() } else { list.join(" | ") }
}

impl Store {
    /// Whether effect `outer` includes `inner`, directly or transitively (§5.6.5).
    pub(crate) fn includes(&self, outer: &str, inner: &str) -> bool {
        self.includes.get(outer).is_some_and(|all| all.iter().any(|e| e == inner))
    }

    pub(crate) fn fresh(&mut self) -> Ty {
        self.vars.push(VarSlot { bound: None, level: self.level, rigid: None });
        Ty::Var(self.vars.len() - 1)
    }

    /// Locally quantified payloads and answers stay rigid when their
    /// enclosing function is instantiated. Only arm expansion opens them.
    pub(crate) fn member_binder(&mut self, name: &str) -> Ty {
        let v = self.vars.len();
        self.vars.push(VarSlot { bound: None, level: 0, rigid: Some(name.to_owned()) });
        Ty::Var(v)
    }

    /// A rigid variable for the written type parameter `name`.
    pub(crate) fn rigid(&mut self, name: &str) -> Ty {
        self.vars.push(VarSlot { bound: None, level: self.level, rigid: Some(name.to_owned()) });
        Ty::Var(self.vars.len() - 1)
    }

    /// The rigid variable `t` is, if any.
    pub(crate) fn rigid_of(&self, t: &Ty) -> Option<VarId> {
        match self.prune(t) {
            Ty::Var(v) if self.vars[v].rigid.is_some() => Some(v),
            _ => None,
        }
    }

    /// Make a rigid variable an ordinary one: its declaration group is checked and the
    /// parameter is generalized like any variable.
    pub(crate) fn release(&mut self, t: &Ty) {
        if let Some(v) = self.rigid_of(t) {
            self.vars[v].rigid = None;
        }
    }

    /// Assume `v = t` until [`Store::forget`] drops the assumptions made after `mark`.
    pub(crate) fn assume(&mut self, v: VarId, t: Ty) {
        self.equations.push((v, t));
    }

    /// The number of assumptions in force.
    pub(crate) fn assumptions(&self) -> usize {
        self.equations.len()
    }

    pub(crate) fn forget(&mut self, mark: usize) {
        self.equations.truncate(mark);
    }

    /// The assumptions in force, to re-establish where a deferred check runs.
    pub(crate) fn in_force(&self) -> Vec<(VarId, Ty)> {
        self.equations.clone()
    }

    /// Re-establish assumptions saved with [`Store::in_force`]; returns the mark to
    /// [`Store::forget`] them with.
    pub(crate) fn reassume(&mut self, saved: &[(VarId, Ty)]) -> usize {
        let mark = self.equations.len();
        self.equations.extend_from_slice(saved);
        mark
    }

    fn equation(&self, v: VarId) -> Option<Ty> {
        self.equations.iter().rev().find(|(w, _)| *w == v).map(|(_, t)| t.clone())
    }

    fn is_rigid(&self, t: &Ty) -> Option<VarId> {
        match t {
            Ty::Var(v) if self.vars[*v].rigid.is_some() => Some(*v),
            _ => None,
        }
    }

    /// A fresh inferred requirement row.
    pub(crate) fn req(&mut self) -> ReqId {
        self.reqs.fresh(self.level)
    }

    /// A function type that requires nothing of its own (constructors, continuations).
    pub(crate) fn pure_fn(&mut self, params: Vec<Ty>, ret: Ty) -> Ty {
        let req = self.req();
        Ty::func(params, ret, req)
    }

    pub(crate) fn row<I: IntoIterator<Item = String>>(&mut self, names: I, fixed: bool) -> RowId {
        let names = names.into_iter().collect();
        self.rows.push(RowSlot { link: None, names, fixed, level: self.level, comparable: false });
        self.rows.len() - 1
    }

    pub(crate) fn open_row(&mut self) -> RowId {
        self.row(std::iter::empty(), false)
    }

    /// Follow bound variables to the type they stand for (one level deep).
    pub(crate) fn prune(&self, t: &Ty) -> Ty {
        let mut t = t;
        while let Ty::Var(v) = t {
            match &self.vars[*v].bound {
                Some(bound) => t = bound,
                None => break,
            }
        }
        if let Ty::Full(payload, row) = t
            && let Ty::Shape(fail, absent) = self.prune(row)
        {
            let mut out = (**payload).clone();
            if absent {
                out = Ty::option(out);
            }
            if let Some(fail) = fail {
                out = Ty::result(out, fail);
            }
            return self.prune(&out);
        }
        t.clone()
    }

    pub(crate) fn find_row(&self, r: RowId) -> RowId {
        let mut r = r;
        while let Some(next) = self.rows[r].link {
            r = next;
        }
        r
    }

    pub(crate) fn row_names(&self, r: RowId) -> &BTreeSet<String> {
        &self.rows[self.find_row(r)].names
    }

    pub(crate) fn row_fixed(&self, r: RowId) -> bool {
        self.rows[self.find_row(r)].fixed
    }

    /// Close an inferred error row to the errors it holds now: a match relied on
    /// no other error reaching it (spec §2.3.4).
    pub(crate) fn fix_row(&mut self, r: RowId) {
        let root = self.find_row(r);
        self.rows[root].fixed = true;
    }

    pub(crate) fn format_row(&self, r: RowId) -> String {
        row_text(self.row_names(r))
    }

    fn lower_row_level(&mut self, r: RowId, level: u32) {
        let root = self.find_row(r);
        if self.rows[root].level > level {
            self.rows[root].level = level;
        }
    }

    /// Equate two rows (invariant positions). An inferred row may grow into a fixed one.
    pub(crate) fn unify_rows(&mut self, a: RowId, b: RowId) -> Unify {
        let x = self.find_row(a);
        let y = self.find_row(b);
        if x == y {
            return Ok(());
        }
        if self.rows[x].fixed && self.rows[y].fixed {
            if self.rows[x].names != self.rows[y].names {
                return Err(Mismatch::row(format!(
                    "error sets differ: {} vs {}",
                    row_text(&self.rows[x].names),
                    row_text(&self.rows[y].names)
                )));
            }
            self.rows[y].link = Some(x);
            self.rows[x].comparable |= self.rows[y].comparable;
            return self.check_comparable_row(x);
        }
        let (keep, gone) = if self.rows[y].fixed { (y, x) } else { (x, y) };
        if self.rows[keep].fixed {
            let extra: Vec<&String> =
                self.rows[gone].names.difference(&self.rows[keep].names).collect();
            if !extra.is_empty() {
                return Err(self.not_declared(extra, keep));
            }
        } else {
            let gone_names = self.rows[gone].names.clone();
            self.rows[keep].names.extend(gone_names);
        }
        self.rows[keep].level = self.rows[keep].level.min(self.rows[gone].level);
        self.rows[keep].comparable |= self.rows[gone].comparable;
        self.rows[gone].link = Some(keep);
        self.check_comparable_row(keep)
    }

    /// A compared error set may hold only errors whose payloads are comparable.
    fn check_comparable_row(&self, r: RowId) -> Unify {
        let root = self.find_row(r);
        if !self.rows[root].comparable {
            return Ok(());
        }
        for name in &self.rows[root].names {
            for field in self.errors.get(name).into_iter().flatten() {
                if let Some(bad) = self.incomparable(field) {
                    return Err(Mismatch::row(format!(
                        "error {name} carries {} values, which cannot be compared with == or !=, and values of this error set are compared",
                        self.format(&bad)
                    )));
                }
            }
        }
        Ok(())
    }

    fn not_declared(&self, extra: Vec<&String>, declared: RowId) -> Mismatch {
        Mismatch::row(format!(
            "{} is not in the declared error set {}",
            row_text(extra),
            row_text(&self.rows[declared].names)
        ))
    }

    /// Let `actual` flow into `expected`, widening allowed (§8.3.2).
    pub(crate) fn flow_row(&mut self, actual: RowId, expected: RowId) -> Unify {
        let a = self.find_row(actual);
        let e = self.find_row(expected);
        if a == e {
            return Ok(());
        }
        if self.rows[e].fixed {
            let extra: Vec<&String> = self.rows[a].names.difference(&self.rows[e].names).collect();
            if !extra.is_empty() {
                return Err(self.not_declared(extra, e));
            }
            if !self.rows[a].fixed {
                self.unify_rows(a, e)?;
            }
            return Ok(());
        }
        if self.rows[a].fixed {
            let names = self.rows[a].names.clone();
            self.rows[e].names.extend(names);
            let level = self.rows[a].level;
            self.lower_row_level(e, level);
            return self.check_comparable_row(e);
        }
        self.unify_rows(a, e)
    }

    /// Add failures to an inferred row, or check them against a fixed one.
    pub(crate) fn add_to_row(&mut self, r: RowId, names: &BTreeSet<String>) -> Unify {
        let root = self.find_row(r);
        let extra: Vec<&String> = names.difference(&self.rows[root].names).collect();
        if extra.is_empty() {
            return Ok(());
        }
        if self.rows[root].fixed {
            return Err(self.not_declared(extra, root));
        }
        self.rows[root].names.extend(names.iter().cloned());
        self.check_comparable_row(root)
    }

    fn occurs_adjust(&mut self, v: VarId, t: &Ty) -> Unify {
        let level = self.vars[v].level;
        match self.prune(t) {
            Ty::Var(w) => {
                if w == v {
                    return Err(Mismatch::shape("a value would need an infinite type".into()));
                }
                if self.vars[w].level > level {
                    self.vars[w].level = level;
                }
            }
            Ty::Tuple(items) => {
                for item in &items {
                    self.occurs_adjust(v, item)?;
                }
            }
            Ty::Result(ok, row) => {
                self.occurs_adjust(v, &ok)?;
                self.lower_row_level(row, level);
            }
            Ty::Packed(item) | Ty::Option(item) | Ty::List(item) => self.occurs_adjust(v, &item)?,
            Ty::Record(fields, rest) => {
                for f in fields.values() {
                    self.occurs_adjust(v, f)?;
                }
                if let Some(rest) = rest {
                    self.occurs_adjust(v, &rest)?;
                }
            }
            Ty::Interface(_, args) | Ty::Union(_, args) => {
                for a in &args {
                    self.occurs_adjust(v, a)?;
                }
            }
            Ty::Error(row) => self.lower_row_level(row, level),
            Ty::Fn(params, ret, _) => {
                for p in &params {
                    self.occurs_adjust(v, p)?;
                }
                self.occurs_adjust(v, &ret)?;
            }
            Ty::Handler(h) => {
                for p in h.params.iter().chain(&h.args) {
                    self.occurs_adjust(v, p)?;
                }
                if let Some(answer) = &h.answer {
                    self.occurs_adjust(v, answer)?;
                }
                if let Some(input) = &h.input {
                    self.occurs_adjust(v, input)?;
                }
            }
            Ty::Config(c) => {
                for a in &c.args {
                    self.occurs_adjust(v, a)?;
                }
                if let Some(answer) = &c.answer {
                    self.occurs_adjust(v, answer)?;
                }
                if let Some(input) = &c.input {
                    self.occurs_adjust(v, input)?;
                }
            }
            Ty::Request(e, answer) => {
                self.occurs_adjust(v, &e)?;
                self.occurs_adjust(v, &answer)?
            }
            Ty::Full(payload, row) => {
                self.occurs_adjust(v, &payload)?;
                self.occurs_adjust(v, &row)?;
            }
            Ty::Shape(Some(row), _) => self.lower_row_level(row, level),
            _ => {}
        }
        Ok(())
    }

    fn bind_var(&mut self, v: VarId, t: &Ty) -> Unify {
        let p = self.prune(t);
        if matches!(p, Ty::Var(w) if w == v) {
            return Ok(());
        }
        self.occurs_adjust(v, &p)?;
        self.vars[v].bound = Some(p);
        Ok(())
    }

    fn mismatch(&self, actual: &Ty, expected: &Ty) -> Mismatch {
        Mismatch::shape(format!(
            "expected {}, found {}",
            self.format(expected),
            self.format(actual)
        ))
    }

    /// `Unify` equates two types. `Flow` lets a value of type `actual` be used where
    /// `expected` is required: `Never` flows anywhere and result error rows may widen.
    fn relate(&mut self, actual: &Ty, expected: &Ty, mode: Mode) -> Unify {
        let a = self.prune(actual);
        let e = self.prune(expected);
        let (ra, re) = (self.is_rigid(&a), self.is_rigid(&e));
        match (&a, &e) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => return Ok(()),
            (Ty::Var(x), Ty::Var(y)) if x == y => return Ok(()),
            (Ty::Var(x), _) if ra.is_none() => return self.bind_var(*x, &e),
            (Ty::Never, Ty::Var(_)) if mode == Mode::Flow => return Ok(()),
            (_, Ty::Var(y)) if re.is_none() => return self.bind_var(*y, &a),
            (Ty::Never, _) if mode == Mode::Flow => return Ok(()),
            _ => {}
        }
        // A rigid parameter equals only itself, or what a local equation makes it.
        if let Some(x) = ra
            && let Some(t) = self.equation(x)
        {
            return self.relate(&t, &e, mode);
        }
        if let Some(y) = re
            && let Some(t) = self.equation(y)
        {
            return self.relate(&a, &t, mode);
        }
        if self.refining {
            // Some instantiation of the parameter could make the two types equal.
            if let Some(x) = ra
                && !self.mentions(&e, x)
            {
                self.assume(x, e.clone());
                return Ok(());
            }
            if let Some(y) = re
                && !self.mentions(&a, y)
            {
                self.assume(y, a.clone());
                return Ok(());
            }
        }
        let fail = |s: &Self| Err(s.mismatch(&a, &e));
        match (&a, &e) {
            (Ty::Full(p, r), Ty::Full(q, s)) => {
                self.relate_in(r, s, Mode::Unify, &a, &e)?;
                return self.relate_in(p, q, mode, &a, &e);
            }
            (Ty::Full(p, r), _) if self.is_open_row(r) => {
                return self.decompose(&e, p, r, mode, true);
            }
            (_, Ty::Full(q, s)) if self.is_open_row(s) => {
                return self.decompose(&a, q, s, mode, false);
            }
            _ => {}
        }
        match (&a, &e) {
            (Ty::Int, Ty::Int)
            | (Ty::Float, Ty::Float)
            | (Ty::Str, Ty::Str)
            | (Ty::Bool, Ty::Bool)
            | (Ty::Unit, Ty::Unit)
            | (Ty::Range, Ty::Range)
            | (Ty::Never, Ty::Never) => Ok(()),
            (Ty::View(x), Ty::View(y)) if x == y => Ok(()),
            (Ty::Fixed(x), Ty::Fixed(y)) if x == y => Ok(()),
            (Ty::Tuple(xs), Ty::Tuple(ys)) if xs.len() == ys.len() => {
                for (x, y) in xs.iter().zip(ys) {
                    self.relate_in(x, y, mode, &a, &e)?;
                }
                Ok(())
            }
            (Ty::Result(xo, xr), Ty::Result(yo, yr)) => {
                self.relate_in(xo, yo, mode, &a, &e)?;
                let rows = if mode == Mode::Flow {
                    self.flow_row(*xr, *yr)
                } else {
                    self.unify_rows(*xr, *yr)
                };
                rows.map_err(|m| {
                    Mismatch::row(format!(
                        "{} (expected {}, found {})",
                        m.message,
                        self.format(&e),
                        self.format(&a)
                    ))
                })
            }
            (Ty::Option(x), Ty::Option(y)) | (Ty::List(x), Ty::List(y)) => {
                self.relate_in(x, y, mode, &a, &e)
            }
            (Ty::Error(x), Ty::Error(y)) => {
                if mode == Mode::Flow {
                    self.flow_row(*x, *y)
                } else {
                    self.unify_rows(*x, *y)
                }
            }
            (Ty::Fn(xp, xr, xq), Ty::Fn(yp, yr, yq)) => {
                if xp.len() != yp.len() {
                    return Err(Mismatch::shape(format!(
                        "expected a function of {} argument(s), found one of {}",
                        yp.len(),
                        xp.len()
                    )));
                }
                for (x, y) in xp.iter().zip(yp) {
                    self.relate_in(x, y, Mode::Unify, &a, &e)?;
                }
                self.relate_in(xr, yr, mode, &a, &e)?;
                if let (Some(left), Some(right)) =
                    (self.reqs.layout(*xq).cloned(), self.reqs.layout(*yq).cloned())
                    && !left.is_empty()
                    && !right.is_empty()
                {
                    if left.len() != right.len() {
                        return Err(Mismatch::shape("incompatible callable requirements".into()));
                    }
                    for ((l, x), (r, y)) in left.iter().zip(&right) {
                        if l != r || x.len() != y.len() {
                            return Err(Mismatch::shape(
                                "incompatible callable requirements".into(),
                            ));
                        }
                        for (u, v) in x.iter().zip(y) {
                            self.relate_in(u, v, Mode::Unify, &a, &e)?;
                        }
                    }
                }
                self.reqs.join_layouts(*xq, *yq);
                if mode == Mode::Flow {
                    self.reqs.flow(*xq, *yq);
                } else {
                    self.reqs.equate(*xq, *yq);
                }
                Ok(())
            }
            (Ty::Record(..), Ty::Record(..)) => self.relate_records(&a, &e, mode),
            (Ty::Union(..), Ty::Union(..)) => self.relate_unions(&a, &e, mode),
            (Ty::State(x), Ty::State(y)) if x == y => Ok(()),
            (Ty::Effect(x) | Ty::Live(x), Ty::Effect(y) | Ty::Live(y)) if x == y => Ok(()),
            // A projection (spec §5.6.5): a reference to an installation of an effect
            // that includes `y` may be used as a `y`, never the other way.
            (Ty::Live(x), Ty::Live(y)) if mode == Mode::Flow && self.includes(x, y) => Ok(()),
            // Packing is directional. Unification must never recover a hidden answer.
            (Ty::Request(x, _), Ty::Packed(y)) if mode == Mode::Flow => {
                self.relate_in(x, y, Mode::Unify, &a, &e)
            }
            (Ty::Packed(x), Ty::Packed(y)) => {
                if mode == Mode::Flow
                    && let (Ty::Interface(src, args), Ty::Interface(dst, _)) =
                        (self.prune(x), self.prune(y))
                {
                    if src == "#empty_effect" {
                        return Ok(());
                    }
                    if crate::lift::proper_suffix(&src, &dst) {
                        return self.relate_in(&Ty::Interface(dst, args), y, Mode::Unify, &a, &e);
                    }
                }
                self.relate_in(x, y, Mode::Unify, &a, &e)
            }
            (Ty::Request(x, p), Ty::Request(y, q)) => {
                self.relate_in(x, y, Mode::Unify, &a, &e)?;
                self.relate_in(p, q, Mode::Unify, &a, &e)
            }
            (Ty::Interface(x, p), Ty::Interface(y, q)) if x == y && p.len() == q.len() => {
                for (l, r) in p.iter().zip(q) {
                    self.relate_in(l, r, Mode::Unify, &a, &e)?;
                }
                Ok(())
            }
            (Ty::Shape(xf, xa), Ty::Shape(yf, ya)) if xa == ya => match (xf, yf) {
                (None, None) => Ok(()),
                (Some(x), Some(y)) if mode == Mode::Flow => self.flow_row(*x, *y),
                (Some(x), Some(y)) => self.unify_rows(*x, *y),
                _ => fail(self),
            },
            // An installer type `Impl<A, E>` (empty name) admits any installer of `E`
            // with those parameters (spec §6.1.8).
            (Ty::Handler(x), Ty::Handler(y))
                if x.name == y.name
                    || ((anonymous(&x.name) || anonymous(&y.name))
                        && x.effect == y.effect
                        && x.params.len() == y.params.len()
                        && x.args.len() == y.args.len()) =>
            {
                for (p, q) in x.params.iter().zip(&y.params).chain(x.args.iter().zip(&y.args)) {
                    self.relate_in(p, q, Mode::Unify, &a, &e)?;
                }
                if let (Some(p), Some(q)) = (&x.answer, &y.answer) {
                    self.relate_in(p, q, Mode::Unify, &a, &e)?;
                }
                if let (Some(p), Some(q)) = (&x.input, &y.input) {
                    self.relate_in(p, q, Mode::Unify, &a, &e)?;
                }
                self.reqs.equate(x.deps, y.deps);
                Ok(())
            }
            (Ty::Config(x), Ty::Config(y))
                if x.name == y.name
                    || ((anonymous(&x.name) || anonymous(&y.name))
                        && x.effect == y.effect
                        && x.args.len() == y.args.len()) =>
            {
                for (p, q) in x.args.iter().zip(&y.args) {
                    self.relate_in(p, q, Mode::Unify, &a, &e)?;
                }
                if let (Some(p), Some(q)) = (&x.answer, &y.answer) {
                    self.relate_in(p, q, Mode::Unify, &a, &e)?;
                }
                if let (Some(p), Some(q)) = (&x.input, &y.input) {
                    self.relate_in(p, q, Mode::Unify, &a, &e)?;
                }
                self.reqs.equate(x.deps, y.deps);
                Ok(())
            }
            _ => fail(self),
        }
    }

    /// Whether `row` is a full row variable that a concrete type may still bind.
    fn is_open_row(&self, row: &Ty) -> bool {
        matches!(self.prune(row), Ty::Var(_)) && self.is_rigid(&self.prune(row)).is_none()
    }

    /// Match a concrete type against `payload ..row` with `row` unbound: the maximal
    /// outer decomposition of §8.3.1 (at most one outer `Result`, then at most one
    /// `Option`) binds the row and leaves the payload. `full_is_actual` says which side
    /// of the relation the full type was on.
    fn decompose(
        &mut self,
        t: &Ty,
        payload: &Ty,
        row: &Ty,
        mode: Mode,
        full_is_actual: bool,
    ) -> Unify {
        let mut rest = self.prune(t);
        let mut fail = None;
        if let Ty::Result(ok, r) = &rest {
            fail = Some(*r);
            rest = self.prune(ok);
        }
        let absent = matches!(rest, Ty::Option(_));
        if let Ty::Option(item) = &rest {
            rest = self.prune(item);
        }
        self.relate(row, &Ty::Shape(fail, absent), Mode::Unify)?;
        if full_is_actual {
            self.relate(payload, &rest, mode)
        } else {
            self.relate(&rest, payload, mode)
        }
    }

    fn relate_in(
        &mut self,
        actual: &Ty,
        expected: &Ty,
        mode: Mode,
        outer_a: &Ty,
        outer_e: &Ty,
    ) -> Unify {
        self.relate(actual, expected, mode).map_err(|m| {
            if m.message.contains("(expected ") {
                m
            } else {
                Mismatch {
                    message: format!(
                        "{} (expected {}, found {})",
                        m.message,
                        self.format(outer_e),
                        self.format(outer_a)
                    ),
                    row: m.row,
                }
            }
        })
    }

    pub(crate) fn unify(&mut self, a: &Ty, b: &Ty) -> Unify {
        self.relate(a, b, Mode::Unify)
    }

    /// Unify, treating the written type parameters in scope as unknowns: where a rigid
    /// variable meets another type, assume they are equal (until [`Store::forget`])
    /// instead of failing. Succeeds when some instantiation of the parameters makes
    /// the types equal; this decides whether an indexed request case is possible and
    /// gives its branch-local equations (spec §5.9.1).
    pub(crate) fn refine(&mut self, a: &Ty, b: &Ty) -> Unify {
        let was = std::mem::replace(&mut self.refining, true);
        let out = self.relate(a, b, Mode::Unify);
        self.refining = was;
        out
    }

    /// Whether `t` mentions the variable `v`, following the local equations.
    fn mentions(&self, t: &Ty, v: VarId) -> bool {
        let mut seen = std::collections::HashSet::new();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            let mut vars = std::collections::HashSet::new();
            self.free_vars(&t, &mut vars);
            for w in vars {
                if w == v {
                    return true;
                }
                if seen.insert(w)
                    && let Some(eq) = self.equation(w)
                {
                    todo.push(eq);
                }
            }
        }
        false
    }

    pub(crate) fn flow(&mut self, actual: &Ty, expected: &Ty) -> Unify {
        self.relate(actual, expected, Mode::Flow)
    }

    /// The common type of two branches. `Never` gives way to the other branch. Two
    /// results join their error rows into a fresh inferred row.
    pub(crate) fn join(&mut self, a: &Ty, b: &Ty) -> Unify<Ty> {
        let x = self.prune(a);
        let y = self.prune(b);
        match (&x, &y) {
            (Ty::Never, _) => Ok(y),
            (_, Ty::Never) => Ok(x),
            (Ty::Result(xo, xr), Ty::Result(yo, yr)) => {
                self.unify(xo, yo)?;
                let rx = self.find_row(*xr);
                let ry = self.find_row(*yr);
                if rx == ry {
                    return Ok(x);
                }
                if !self.rows[rx].fixed && !self.rows[ry].fixed {
                    self.unify_rows(rx, ry)?;
                    return Ok(x);
                }
                let names: Vec<String> =
                    self.rows[rx].names.union(&self.rows[ry].names).cloned().collect();
                let merged = self.row(names, false);
                if !self.rows[rx].fixed {
                    self.unify_rows(rx, merged)?;
                }
                if !self.rows[ry].fixed {
                    self.unify_rows(ry, merged)?;
                }
                Ok(Ty::Result(xo.clone(), merged))
            }
            _ => {
                self.unify(&x, &y)?;
                Ok(x)
            }
        }
    }

    pub(crate) fn instantiate(&mut self, scheme: &Scheme) -> Ty {
        self.instantiate_rows(scheme).0
    }

    /// Canonical prerequisites refer to rows of the original key. Return
    /// their substitution alongside the instantiated type.
    pub(crate) fn instantiate_rows(&mut self, scheme: &Scheme) -> (Ty, HashMap<ReqId, ReqId>) {
        let mut tmap = HashMap::new();
        let mut rmap = HashMap::new();
        let mut qmap = HashMap::new();
        let mut maps = Maps { tmap: &mut tmap, rmap: &mut rmap, qmap: &mut qmap };
        let ty = self.copy(&scheme.ty, scheme.level, &mut maps);
        // Rows can refer to callable keys, including a row already copied.
        // Traverse the graph after allocating its nodes to preserve sharing.
        let mut done = std::collections::HashSet::new();
        while let Some((&old, &new)) = maps.qmap.iter().find(|(q, _)| !done.contains(*q)) {
            done.insert(old);
            if let Some(mut layout) = self.reqs.layout(old).cloned() {
                for (_, args) in &mut layout {
                    for t in args {
                        *t = self.copy(t, scheme.level, &mut maps);
                    }
                }
                self.reqs.set_layout(new, layout);
            }
            let Some(mut c) = self.reqs.contract(old).cloned() else { continue };
            for f in &mut c.folds {
                f.family = self.copy(&f.family, scheme.level, &mut maps);
            }
            for (_, args) in c
                .instances
                .iter_mut()
                .chain(c.parameters.iter_mut().flat_map(|(_, p)| p))
                .chain(c.folds.iter_mut().flat_map(|f| &mut f.needs))
            {
                for t in args {
                    *t = self.copy(t, scheme.level, &mut maps);
                }
            }
            *self.reqs.contract_mut(new) = c;
        }
        (ty, qmap)
    }

    fn copy_row(&mut self, r: RowId, level: u32, rmap: &mut HashMap<RowId, RowId>) -> RowId {
        let root = self.find_row(r);
        if self.rows[root].fixed || self.rows[root].level <= level {
            return root;
        }
        if let Some(copy) = rmap.get(&root) {
            return *copy;
        }
        let names = self.rows[root].names.clone();
        let copy = self.row(names, false);
        self.rows[copy].comparable = self.rows[root].comparable;
        rmap.insert(root, copy);
        copy
    }

    fn copy(&mut self, t: &Ty, level: u32, m: &mut Maps<'_>) -> Ty {
        match self.prune(t) {
            Ty::Var(v) => {
                if self.vars[v].level <= level {
                    return Ty::Var(v);
                }
                if let Some(copy) = m.tmap.get(&v) {
                    return copy.clone();
                }
                let copy = self.fresh();
                m.tmap.insert(v, copy.clone());
                copy
            }
            Ty::Tuple(items) => Ty::Tuple(items.iter().map(|i| self.copy(i, level, m)).collect()),
            Ty::Result(ok, row) => {
                let ok = self.copy(&ok, level, m);
                Ty::result(ok, self.copy_row(row, level, m.rmap))
            }
            Ty::Option(item) => Ty::option(self.copy(&item, level, m)),
            Ty::Record(fields, rest) => {
                let fields =
                    fields.iter().map(|(k, f)| (k.clone(), self.copy(f, level, m))).collect();
                let rest = rest.map(|r| Box::new(self.copy(&r, level, m)));
                Ty::Record(fields, rest)
            }
            Ty::Union(name, args) => {
                Ty::Union(name, args.iter().map(|a| self.copy(a, level, m)).collect())
            }
            Ty::Packed(f) => Ty::Packed(Box::new(self.copy(&f, level, m))),
            Ty::List(item) => Ty::list(self.copy(&item, level, m)),
            Ty::Error(row) => Ty::Error(self.copy_row(row, level, m.rmap)),
            Ty::Fn(params, ret, req) => {
                let params = params.iter().map(|p| self.copy(p, level, m)).collect();
                let ret = self.copy(&ret, level, m);
                let req = self.reqs.copy(req, level, self.level, m.qmap);
                Ty::func(params, ret, req)
            }
            Ty::Handler(h) => {
                let params = h.params.iter().map(|p| self.copy(p, level, m)).collect();
                let args = h.args.iter().map(|p| self.copy(p, level, m)).collect();
                let answer = h.answer.as_ref().map(|a| self.copy(a, level, m));
                let input = h.input.as_ref().map(|a| self.copy(a, level, m));
                let deps = self.reqs.copy(h.deps, level, self.level, m.qmap);
                Ty::Handler(Box::new(HandlerTy { params, args, answer, input, deps, ..*h }))
            }
            Ty::Config(c) => {
                let args = c.args.iter().map(|p| self.copy(p, level, m)).collect();
                let answer = c.answer.as_ref().map(|a| self.copy(a, level, m));
                let input = c.input.as_ref().map(|a| self.copy(a, level, m));
                let deps = self.reqs.copy(c.deps, level, self.level, m.qmap);
                Ty::Config(Box::new(ConfigTy { args, answer, input, deps, ..*c }))
            }
            Ty::Interface(n, args) => {
                Ty::Interface(n, args.iter().map(|a| self.copy(a, level, m)).collect())
            }
            Ty::Request(effect, answer) => Ty::Request(
                Box::new(self.copy(&effect, level, m)),
                Box::new(self.copy(&answer, level, m)),
            ),
            Ty::Full(payload, row) => {
                let payload = self.copy(&payload, level, m);
                Ty::Full(Box::new(payload), Box::new(self.copy(&row, level, m)))
            }
            Ty::Shape(Some(row), absent) => {
                Ty::Shape(Some(self.copy_row(row, level, m.rmap)), absent)
            }
            other => other,
        }
    }

    /// The type as users read it; variables are named `'a`, `'b`, ... in order of
    /// appearance.
    pub(crate) fn format(&self, t: &Ty) -> String {
        let mut names = HashMap::new();
        let mut out = String::new();
        self.write(t, &mut names, &mut out);
        out
    }

    /// Several types named together: a variable has the same name in each.
    pub(crate) fn format_many(&self, ts: &[Ty]) -> Vec<String> {
        let mut names = HashMap::new();
        ts.iter()
            .map(|t| {
                let mut out = String::new();
                self.write(t, &mut names, &mut out);
                out
            })
            .collect()
    }

    /// The requirement rows a value of this type carries: those of its functions and
    /// configured handlers, nested ones included.
    pub(crate) fn req_rows(&self, t: &Ty, out: &mut Vec<ReqId>) {
        match self.prune(t) {
            Ty::Fn(params, ret, q) => {
                out.push(q);
                for p in &params {
                    self.req_rows(p, out);
                }
                self.req_rows(&ret, out);
            }
            Ty::Tuple(items) => items.iter().for_each(|i| self.req_rows(i, out)),
            Ty::Result(ok, _) => self.req_rows(&ok, out),
            Ty::Packed(item) | Ty::Option(item) | Ty::List(item) => self.req_rows(&item, out),
            Ty::Full(payload, _) => self.req_rows(&payload, out),
            Ty::Record(fields, rest) => {
                fields.values().for_each(|f| self.req_rows(f, out));
                if let Some(rest) = rest {
                    self.req_rows(&rest, out);
                }
            }
            Ty::Interface(_, args) | Ty::Union(_, args) => {
                args.iter().for_each(|a| self.req_rows(a, out))
            }
            Ty::Handler(h) => out.push(h.deps),
            Ty::Config(c) => out.push(c.deps),
            _ => {}
        }
    }

    fn write_list(&self, items: &[Ty], names: &mut HashMap<VarId, String>, out: &mut String) {
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            self.write(item, names, out);
        }
    }

    pub(super) fn write(&self, t: &Ty, names: &mut HashMap<VarId, String>, out: &mut String) {
        match self.prune(t) {
            Ty::Int => out.push_str("Int"),
            Ty::Fixed(t) => out.push_str(t.name()),
            Ty::Float => out.push_str("Float"),
            Ty::Range => out.push_str("Range"),
            Ty::View(v) => out.push_str(v.name()),
            Ty::List(item) => {
                out.push_str("List<");
                self.write(&item, names, out);
                out.push('>');
            }
            Ty::Str => out.push_str("String"),
            Ty::Bool => out.push_str("Bool"),
            Ty::Never => out.push_str("Never"),
            Ty::Unit => out.push_str("()"),
            Ty::Unknown => out.push_str("?unchecked"),
            Ty::Tuple(items) => {
                out.push('(');
                self.write_list(&items, names, out);
                out.push(')');
            }
            Ty::Result(ok, row) => {
                out.push_str("Result<");
                self.write(&ok, names, out);
                out.push_str(", ");
                out.push_str(&self.format_row(row));
                out.push('>');
            }
            Ty::Option(item) => {
                self.write(&item, names, out);
                out.push('?');
            }
            Ty::Record(..) => self.write_record(t, names, out),
            Ty::Interface(name, args) | Ty::Union(name, args) => {
                out.push_str(&name);
                if !args.is_empty() {
                    out.push('<');
                    self.write_list(&args, names, out);
                    out.push('>');
                }
            }
            Ty::Error(row) => {
                out.push_str("error ");
                out.push_str(&self.format_row(row));
            }
            Ty::Fn(params, ret, _) => {
                out.push_str("fn(");
                self.write_list(&params, names, out);
                out.push_str(") -> ");
                self.write(&ret, names, out);
            }
            Ty::State(machine) => {
                out.push_str("state of ");
                out.push_str(&machine);
            }
            Ty::Effect(effect) => {
                out.push_str("effect ");
                out.push_str(&effect);
            }
            Ty::Live(effect) => out.push_str(&effect),
            Ty::Packed(f) => {
                out.push_str("Effect<");
                self.write(&f, names, out);
                out.push('>');
            }
            Ty::Request(effect, answer) => {
                out.push_str("Effect<");
                self.write(&effect, names, out);
                out.push_str(", ");
                self.write(&answer, names, out);
                out.push('>');
            }
            Ty::Handler(h) if h.name.is_empty() => {
                out.push_str("Impl<");
                for p in &h.params {
                    self.write(p, names, out);
                    out.push_str(", ");
                }
                out.push_str(&h.effect);
                out.push('>');
            }
            Ty::Handler(h) => {
                out.push_str(&h.name);
                out.push('(');
                self.write_list(&h.params, names, out);
                out.push_str(") for ");
                out.push_str(&h.effect);
            }
            Ty::Config(c) => {
                out.push_str(&c.name);
                out.push_str("(…) for ");
                out.push_str(&c.effect);
            }
            Ty::Full(payload, row) => {
                self.write(&payload, names, out);
                out.push_str(" ..");
                self.write(&row, names, out);
            }
            Ty::Shape(fail, absent) => {
                out.push('{');
                let mut labels = Vec::new();
                if absent {
                    labels.push("Absent".to_owned());
                }
                if let Some(fail) = fail {
                    labels.push(format!("Fail<{}>", self.format_row(fail)));
                }
                out.push_str(&labels.join(", "));
                out.push('}');
            }
            Ty::Var(v) if self.vars[v].rigid.is_some() => {
                out.push_str(self.vars[v].rigid.as_deref().unwrap_or("?"));
            }
            Ty::Var(v) => {
                let next = names.len();
                let name = names.entry(v).or_insert_with(|| {
                    if next < 26 {
                        format!("'{}", char::from(b'a' + u8::try_from(next).unwrap_or(0)))
                    } else {
                        format!("'t{next}")
                    }
                });
                out.push_str(name);
            }
        }
    }

    /// The type as data ([`crate::interface::TypeTerm`]), its variables named as
    /// [`Store::write`] names them; `names` is shared across the types of one
    /// signature.
    pub(crate) fn term(
        &self,
        t: &Ty,
        names: &mut HashMap<VarId, String>,
    ) -> crate::interface::TypeTerm {
        use crate::interface::TypeTerm as T;
        let internal = |kind: &'static str, names: &mut HashMap<VarId, String>| {
            let mut text = String::new();
            self.write(t, names, &mut text);
            T::Internal { kind, text }
        };
        let row = |r: RowId| self.row_names(r).iter().cloned().collect::<Vec<_>>();
        match self.prune(t) {
            Ty::Int => T::Int,
            Ty::Fixed(t) => T::Fixed(t),
            Ty::Float => T::Float,
            Ty::Str => T::String,
            Ty::Bool => T::Bool,
            Ty::Unit => T::Unit,
            Ty::Never => T::Never,
            Ty::Range => T::Range,
            Ty::View(v) => T::View(v.name().to_owned()),
            Ty::Tuple(items) => T::Tuple(items.iter().map(|i| self.term(i, names)).collect()),
            Ty::List(item) => T::List(Box::new(self.term(&item, names))),
            Ty::Option(item) => T::Option(Box::new(self.term(&item, names))),
            Ty::Result(ok, r) => T::Result(Box::new(self.term(&ok, names)), row(r)),
            Ty::Error(r) => T::Error(row(r)),
            Ty::Record(..) => {
                let Some((fields, rest)) = self.record_view(t) else { return T::Unknown };
                let fields = fields.iter().map(|(k, v)| (k.clone(), self.term(v, names))).collect();
                let rest = rest.map(|r| Box::new(self.term(&r, names)));
                T::Record { fields, rest }
            }
            Ty::Interface(name, args) | Ty::Union(name, args) => {
                T::Union(name, args.iter().map(|a| self.term(a, names)).collect())
            }
            Ty::Fn(params, ret, q) => T::Fn {
                params: params.iter().map(|p| self.term(p, names)).collect(),
                result: Box::new(self.term(&ret, names)),
                requires: self.reqs.effects(q),
            },
            Ty::Effect(e) | Ty::Live(e) => T::Capability(e),
            Ty::Handler(_) => internal("handler", names),
            Ty::Config(_) => internal("configuration", names),
            Ty::State(_) => internal("state", names),
            Ty::Packed(_) | Ty::Request(..) => internal("request", names),
            Ty::Full(..) | Ty::Shape(..) => internal("row", names),
            Ty::Unknown => T::Unknown,
            Ty::Var(v) => {
                let mut text = String::new();
                self.write(&Ty::Var(v), names, &mut text);
                T::Var(text)
            }
        }
    }

    /// True when the type, once resolved, mentions `Unknown`.
    pub(crate) fn has_unknown(&self, t: &Ty) -> bool {
        match self.prune(t) {
            Ty::Unknown => true,
            Ty::Tuple(items) => items.iter().any(|i| self.has_unknown(i)),
            Ty::Result(ok, _) => self.has_unknown(&ok),
            Ty::Packed(item) | Ty::Option(item) | Ty::List(item) => self.has_unknown(&item),
            Ty::Record(fields, rest) => {
                fields.values().any(|f| self.has_unknown(f))
                    || rest.is_some_and(|r| self.has_unknown(&r))
            }
            Ty::Interface(_, args) | Ty::Union(_, args) => args.iter().any(|a| self.has_unknown(a)),
            Ty::Fn(params, ret, _) => {
                params.iter().any(|p| self.has_unknown(p)) || self.has_unknown(&ret)
            }
            Ty::Handler(h) => {
                h.params.iter().any(|p| self.has_unknown(p))
                    || h.answer.as_ref().is_some_and(|a| self.has_unknown(a))
            }
            Ty::Config(c) => c.answer.as_ref().is_some_and(|a| self.has_unknown(a)),
            Ty::Request(e, answer) => self.has_unknown(&e) || self.has_unknown(&answer),
            Ty::Full(payload, _) => self.has_unknown(&payload),
            _ => false,
        }
    }

    /// True when the type mentions an unbound variable in a compared position.
    pub(crate) fn contains_var(&self, t: &Ty) -> bool {
        match self.prune(t) {
            Ty::Var(_) => true,
            Ty::Tuple(items) => items.iter().any(|i| self.contains_var(i)),
            Ty::Result(ok, _) => self.contains_var(&ok),
            Ty::Packed(item) | Ty::Option(item) | Ty::List(item) => self.contains_var(&item),
            Ty::Record(fields, _) => fields.values().any(|f| self.contains_var(f)),
            Ty::Interface(_, args) | Ty::Union(_, args) => {
                args.iter().any(|a| self.contains_var(a))
            }
            _ => false,
        }
    }

    /// Every unbound type variable a type mentions, in any position.
    pub(crate) fn free_vars(&self, t: &Ty, out: &mut std::collections::HashSet<VarId>) {
        match self.prune(t) {
            Ty::Request(e, a) => {
                self.free_vars(&e, out);
                self.free_vars(&a, out);
            }
            Ty::Var(v) => {
                out.insert(v);
            }
            Ty::Tuple(items) | Ty::Interface(_, items) | Ty::Union(_, items) => {
                for i in &items {
                    self.free_vars(i, out);
                }
            }
            Ty::Result(item, _) | Ty::Packed(item) | Ty::Option(item) | Ty::List(item) => {
                self.free_vars(&item, out);
            }
            Ty::Fn(params, ret, _) => {
                for p in &params {
                    self.free_vars(p, out);
                }
                self.free_vars(&ret, out);
            }
            Ty::Record(fields, rest) => {
                for f in fields.values() {
                    self.free_vars(f, out);
                }
                if let Some(rest) = rest {
                    self.free_vars(&rest, out);
                }
            }
            Ty::Handler(h) => {
                for p in h.params.iter().chain(&h.args).chain(&h.answer).chain(&h.input) {
                    self.free_vars(p, out);
                }
            }
            Ty::Config(c) => {
                for p in c.args.iter().chain(&c.answer).chain(&c.input) {
                    self.free_vars(p, out);
                }
            }
            Ty::Full(payload, row) => {
                self.free_vars(&payload, out);
                self.free_vars(&row, out);
            }
            _ => {}
        }
    }

    /// A visited key for the three equality checks below. Retain variable
    /// identity and error row roots. Lists impose exactly the obligations
    /// of their elements, so G<T> and G<List<T>> can share a visit even
    /// when the latter occurs recursively. Never use this for unification.
    fn comparison_key(&self, t: &Ty) -> String {
        let mut out = String::new();
        self.comparison_key_in(t, &mut out, 0);
        out
    }

    fn comparison_key_in(&self, t: &Ty, out: &mut String, depth: usize) {
        use std::fmt::Write;
        let list = |items: &[Ty], out: &mut String| {
            out.push('(');
            for i in items {
                self.comparison_key_in(i, out, depth + 1);
                out.push(',');
            }
            out.push(')');
        };
        if depth > 64 {
            let _ = write!(out, "{:?}", self.prune(t));
            return;
        }
        match self.prune(t) {
            Ty::Var(v) => {
                let _ = write!(out, "v{v:?}");
            }
            Ty::Result(ok, row) => {
                let _ = write!(out, "Result#{:?}", self.find_row(row));
                list(std::slice::from_ref(&*ok), out);
            }
            Ty::Error(row) => {
                let _ = write!(out, "Error#{:?}", self.find_row(row));
            }
            Ty::Tuple(items) => list(&items, out),
            Ty::Option(item) => {
                out.push_str("Option");
                list(std::slice::from_ref(&*item), out);
            }
            Ty::List(item) => self.comparison_key_in(&item, out, depth + 1),
            Ty::Union(name, args) => {
                let _ = write!(out, "U{name}");
                list(&args, out);
            }
            Ty::Interface(name, args) => {
                let _ = write!(out, "I{name}");
                list(&args, out);
            }
            Ty::Record(fields, rest) => {
                out.push('{');
                for (k, f) in &fields {
                    let _ = write!(out, "{k}:");
                    self.comparison_key_in(f, out, depth + 1);
                    out.push(',');
                }
                if let Some(r) = rest {
                    out.push_str("..");
                    self.comparison_key_in(&r, out, depth + 1);
                }
                out.push('}');
            }
            other => {
                let _ = write!(out, "{other:?}");
            }
        }
    }

    /// The part of a type that cannot be compared with `==`, if any: looking through
    /// the payloads of a union's constructors and of the errors of an error set.
    pub(crate) fn incomparable(&self, t: &Ty) -> Option<Ty> {
        self.incomparable_in(t, &mut std::collections::HashSet::new())
    }

    /// [`Self::incomparable`]; `seen` holds the unions (with their arguments) and
    /// errors already looked through, so a recursive type ends.
    fn incomparable_in(&self, t: &Ty, seen: &mut std::collections::HashSet<String>) -> Option<Ty> {
        match self.prune(t) {
            p @ (Ty::Fn(..)
            | Ty::View(_)
            | Ty::Handler(_)
            | Ty::Config(_)
            | Ty::Effect(_)
            | Ty::Live(_)
            | Ty::Packed(_)
            | Ty::Request(..)
            | Ty::Full(..)) => Some(p),
            Ty::Tuple(items) => items.iter().find_map(|i| self.incomparable_in(i, seen)),
            Ty::Result(ok, row) => {
                self.incomparable_in(&ok, seen).or_else(|| self.incomparable_errors(row, seen))
            }
            Ty::Error(row) => self.incomparable_errors(row, seen),
            Ty::Option(item) | Ty::List(item) => self.incomparable_in(&item, seen),
            Ty::Record(fields, _) => fields.values().find_map(|f| self.incomparable_in(f, seen)),
            Ty::Union(name, args) if self.unions.contains_key(&name) => {
                // Polymorphic recursion could instantiate a union without end: past a
                // bound, give up and call it incomparable.
                if seen.len() > 256 {
                    return Some(Ty::Union(name, args));
                }
                if !seen.insert(self.comparison_key(&Ty::Union(name.clone(), args.clone()))) {
                    return None;
                }
                self.alternatives(&name, &args)
                    .iter()
                    .flat_map(|a| &a.fields)
                    .find_map(|f| self.incomparable_in(f, seen))
            }
            Ty::Interface(_, args) | Ty::Union(_, args) => {
                args.iter().find_map(|a| self.incomparable_in(a, seen))
            }
            _ => None,
        }
    }

    /// Whether every value of `t` is owned data, which holds no function, reference or
    /// other value that can retain a `mut` cell (§5.2). Anything not known, such as a
    /// type variable or an error set that can still grow, is not.
    pub(crate) fn owned_data(&self, t: &Ty) -> bool {
        self.owned_data_in(t, &mut std::collections::HashSet::new())
    }

    /// [`Self::owned_data`]; `seen` holds the unions (with their arguments) and errors
    /// already looked through, so a recursive type ends.
    fn owned_data_in(&self, t: &Ty, seen: &mut std::collections::HashSet<String>) -> bool {
        match self.prune(t) {
            Ty::Int
            | Ty::Fixed(_)
            | Ty::Float
            | Ty::Str
            | Ty::Bool
            | Ty::Unit
            | Ty::Never
            | Ty::Range
            | Ty::View(_) => true,
            Ty::Tuple(items) => items.iter().all(|i| self.owned_data_in(i, seen)),
            Ty::Option(item) | Ty::List(item) => self.owned_data_in(&item, seen),
            Ty::Result(ok, row) => self.owned_data_in(&ok, seen) && self.owned_errors(row, seen),
            Ty::Error(row) => self.owned_errors(row, seen),
            Ty::Record(fields, rest) => {
                rest.is_none_or(|r| self.owned_data_in(&r, seen))
                    && fields.values().all(|f| self.owned_data_in(f, seen))
            }
            Ty::Union(name, args) if self.unions.contains_key(&name) => {
                // Polymorphic recursion could instantiate a union without end.
                if seen.len() > 256 {
                    return false;
                }
                !seen.insert(self.comparison_key(&Ty::Union(name.clone(), args.clone())))
                    || self
                        .alternatives(&name, &args)
                        .iter()
                        .flat_map(|a| &a.fields)
                        .all(|f| self.owned_data_in(f, seen))
            }
            _ => false,
        }
    }

    fn owned_errors(&self, row: RowId, seen: &mut std::collections::HashSet<String>) -> bool {
        self.row_fixed(row)
            && self.row_names(row).iter().all(|name| {
                !seen.insert(format!("error {name}"))
                    || self
                        .errors
                        .get(name)
                        .is_some_and(|fields| fields.iter().all(|f| self.owned_data_in(f, seen)))
            })
    }

    /// Whether a compared value of type `t` may hold a value of a type parameter: a
    /// rigid variable or one of `generic`, which the declarations' signatures mention.
    /// A caller may instantiate it with a function type, so [`Self::incomparable`]
    /// cannot decide here that `t` is comparable.
    pub(crate) fn compares_var(&self, t: &Ty, generic: &std::collections::HashSet<VarId>) -> bool {
        self.compares_var_in(t, generic, &mut std::collections::HashSet::new())
    }

    fn compares_var_in(
        &self,
        t: &Ty,
        generic: &std::collections::HashSet<VarId>,
        seen: &mut std::collections::HashSet<String>,
    ) -> bool {
        match self.prune(t) {
            Ty::Var(v) => generic.contains(&v) || self.vars[v].rigid.is_some(),
            Ty::Tuple(items) | Ty::Interface(_, items) => {
                items.iter().any(|i| self.compares_var_in(i, generic, seen))
            }
            Ty::Result(ok, _) | Ty::Option(ok) | Ty::List(ok) => {
                self.compares_var_in(&ok, generic, seen)
            }
            Ty::Record(fields, rest) => {
                rest.as_deref().is_some_and(|r| self.compares_var_in(r, generic, seen))
                    || fields.values().any(|f| self.compares_var_in(f, generic, seen))
            }
            Ty::Union(name, args) if self.unions.contains_key(&name) => {
                if seen.len() > 256 {
                    // Past the bound (polymorphic recursion): every parameter a field
                    // can hold comes from an argument, so look at the arguments.
                    return args.iter().any(|a| self.compares_var_in(a, generic, seen));
                }
                if !seen.insert(self.comparison_key(&Ty::Union(name.clone(), args.clone()))) {
                    return false;
                }
                self.alternatives(&name, &args)
                    .iter()
                    .flat_map(|a| &a.fields)
                    .any(|f| self.compares_var_in(f, generic, seen))
            }
            Ty::Union(_, args) => args.iter().any(|a| self.compares_var_in(a, generic, seen)),
            _ => false,
        }
    }

    /// The incomparable part of a payload of an error in `row`, if any.
    fn incomparable_errors(
        &self,
        row: RowId,
        seen: &mut std::collections::HashSet<String>,
    ) -> Option<Ty> {
        for name in self.row_names(row) {
            if !seen.insert(format!("error {name}")) {
                continue;
            }
            for field in self.errors.get(name).into_iter().flatten() {
                if let Some(bad) = self.incomparable_in(field, seen) {
                    return Some(bad);
                }
            }
        }
        None
    }

    /// Record that values of `t` are compared: every inferred error set they may
    /// carry admits only errors with comparable payloads from now on, so a caller
    /// cannot add one that holds a function. Call after
    /// [`Self::incomparable`] found nothing.
    pub(crate) fn require_comparable(&mut self, t: &Ty) {
        let mut rows = Vec::new();
        self.compared_rows(t, &mut std::collections::HashSet::new(), &mut rows);
        for r in rows {
            let root = self.find_row(r);
            if !self.rows[root].fixed {
                self.rows[root].comparable = true;
            }
        }
    }

    fn compared_rows(
        &self,
        t: &Ty,
        seen: &mut std::collections::HashSet<String>,
        out: &mut Vec<RowId>,
    ) {
        match self.prune(t) {
            Ty::Tuple(items) | Ty::Interface(_, items) => {
                items.iter().for_each(|i| self.compared_rows(i, seen, out));
            }
            Ty::Result(ok, row) => {
                self.compared_rows(&ok, seen, out);
                out.push(row);
            }
            Ty::Error(row) => out.push(row),
            Ty::Option(item) | Ty::List(item) => self.compared_rows(&item, seen, out),
            Ty::Record(fields, _) => {
                fields.values().for_each(|f| self.compared_rows(f, seen, out));
            }
            Ty::Union(name, args) => {
                // Every inferred error set a field can carry comes from an argument
                // (a declared field's own sets are fixed), so the arguments are walked
                // even past the bound or when this instance was seen.
                args.iter().for_each(|a| self.compared_rows(a, seen, out));
                if seen.len() > 256
                    || !seen.insert(self.comparison_key(&Ty::Union(name.clone(), args.clone())))
                {
                    return;
                }
                for alt in self.alternatives(&name, &args) {
                    alt.fields.iter().for_each(|f| self.compared_rows(f, seen, out));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unify_binds_and_formats() {
        let mut s = Store::default();
        let a = s.fresh();
        let f = s.pure_fn(vec![a.clone()], a.clone());
        assert_eq!(s.format(&f), "fn('a) -> 'a");
        s.unify(&a, &Ty::Int).expect("binds");
        assert_eq!(s.format(&f), "fn(Int) -> Int");
    }

    #[test]
    fn occurs_check() {
        let mut s = Store::default();
        let a = s.fresh();
        let m = s.unify(&a, &Ty::option(a.clone())).expect_err("infinite");
        assert!(m.message.contains("infinite"));
    }

    #[test]
    fn rows_widen_on_flow_but_not_past_a_declared_set() {
        let mut s = Store::default();
        let inferred = s.row(["A".to_string()], false);
        let declared = s.row(["A".to_string(), "B".to_string()], true);
        s.flow(&Ty::result(Ty::Int, inferred), &Ty::result(Ty::Int, declared)).expect("widens");
        let wide = s.row(["C".to_string()], true);
        let m = s.flow(&Ty::Error(wide), &Ty::Error(declared)).expect_err("C undeclared");
        assert!(m.row);
        assert_eq!(m.message, "C is not in the declared error set A | B");
    }

    #[test]
    fn never_flows_anywhere() {
        let mut s = Store::default();
        s.flow(&Ty::Never, &Ty::Int).expect("Never flows");
        assert!(s.unify(&Ty::Never, &Ty::Int).is_err());
    }

    #[test]
    fn snapshots_undo_trial_unification() {
        let mut s = Store::default();
        let a = s.fresh();
        let saved = s.clone();
        s.unify(&a, &Ty::Int).expect("binds");
        s = saved;
        assert!(matches!(s.prune(&a), Ty::Var(_)));
    }

    #[test]
    fn instantiate_copies_generalized_variables_only() {
        let mut s = Store { level: 1, ..Store::default() };
        let a = s.fresh();
        s.level = 0;
        let kept = s.fresh();
        let req = s.req();
        let scheme = Scheme { level: 0, ty: Ty::func(vec![a.clone()], kept.clone(), req) };
        let Ty::Fn(params, ret, _) = s.instantiate(&scheme) else { panic!("fn") };
        assert!(!matches!((&params[0], &a), (Ty::Var(x), Ty::Var(y)) if x == y));
        assert!(matches!((&*ret, &kept), (Ty::Var(x), Ty::Var(y)) if x == y));
    }
}
