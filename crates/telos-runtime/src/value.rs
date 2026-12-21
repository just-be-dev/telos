//! Runtime values: the port of `src/values.ts`.
//!
//! Immutable data (`String`, tuples, variants, constructors, partial applications) is
//! shared with [`Rc`]: it is built from values that already exist, so these `Rc`s form
//! no cycles. Everything that can be mutated after creation (a `mut` binding, and the
//! scopes closures capture) lives in the run's [`Heap`](crate::heap::Heap) and is
//! referenced by a generational `EnvPtr` that holds no count. Every cycle in a Telos
//! program therefore passes through the heap, which the run's collector traces and
//! sweeps, and dropping the run frees it all.
//!
//! Dropping, comparing and printing values use explicit work lists, so a value nested a
//! million levels deep (an accumulator tuple built by recursion) does not overflow the
//! native or Wasm stack.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

use crate::handlers::HandlerValue;
use crate::heap::EnvPtr;
use crate::int::Int;
use crate::ir::FnId;

/// A name in a program: a variable, function, constructor or effect.
pub type Name = Rc<str>;

/// A Telos value.
#[derive(Clone, Debug)]
pub enum Value {
    /// `()`.
    Unit,
    /// `true` or `false`.
    Bool(bool),
    /// An exact integer.
    Int(Int),
    /// A binary64 float (provisional: audit decision P9).
    Float(f64),
    /// A string.
    Str(Rc<str>),
    /// A tuple of two or more items.
    Tuple(Rc<Tuple>),
    /// A `List<T>`: zero or more items (provisional: audit decision P6).
    List(Rc<Tuple>),
    /// `first..last`: the `Int`s from `first` to `last` inclusive, not materialized
    /// (spec §2.3.7). Empty when `first > last`.
    Range(Rc<IntRange>),
    /// A traversal view: `Range.by(r, step)`, `reversed(r)` or `String.scalars(text)`
    /// (spec §2.3.8). Holds its source's bounds or text, never its items.
    View(Rc<View>),
    /// `Ok(v)`, `Err(e)`, an `error` value, a union constructor, and later machine
    /// states.
    Variant(Rc<Variant>),
    /// `{ name: value, ... }` (spec §2.3.2): a structural record.
    Record(Rc<Record>),
    /// A constructor with fields, applied like a function: `Ok`, `Err`, `NotFound`.
    Constructor(Rc<Constructor>),
    /// A function: a top-level `fn` or a lambda with the scope it captured.
    Closure(Rc<Closure>),
    /// A partial application `f(a, _)`.
    Partial(Rc<Partial>),
    /// Effects, implementations, installations and operations. Owned by
    /// `handlers`; uninhabited until that module fills it.
    Handler(HandlerValue),
    /// A function of the prelude implemented by the runtime: `List.each`, `boundary`.
    Builtin(crate::builtins::Builtin),
}

/// The bounds of a [`Value::Range`], both included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntRange {
    /// The first integer.
    pub first: Int,
    /// The last integer.
    pub last: Int,
}

impl IntRange {
    /// Whether `n` lies in the range.
    #[must_use]
    pub fn contains(&self, n: &Int) -> bool {
        &self.first <= n && n <= &self.last
    }
}

/// What a [`Value::View`] traverses (spec §2.3.8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    /// `Range.by(range, step)`: `range.first`, then every `step`-th `Int` up to
    /// `range.last`. `step` is at least 1.
    Stepped {
        /// The range it steps through.
        range: IntRange,
        /// The distance between items.
        step: Int,
    },
    /// `String.scalars(text)`: the Unicode scalar values of `text`, in order, each as a
    /// one-scalar `String`.
    Scalars(Rc<str>),
}

impl View {
    /// The integers an `Int` view visits as `(start, bound, step)`: from `start`, adding
    /// `step` (never 0) while the value has not passed `bound` (above it for a positive
    /// step, below it for a negative one). `None` for [`View::Scalars`].
    #[must_use]
    pub fn progression(&self) -> Option<(Int, Int, Int)> {
        match self {
            Self::Stepped { range, step } => {
                Some((range.first.clone(), range.last.clone(), step.clone()))
            }
            Self::Scalars(_) => None,
        }
    }
}

/// A tuple's or a list's items.
#[derive(Debug)]
pub struct Tuple {
    items: Box<[Value]>,
    has_env: bool,
}

impl Tuple {
    /// A tuple of `items`.
    #[must_use]
    pub fn new(items: Vec<Value>) -> Self {
        let has_env = items.iter().any(Value::may_hold_env);
        Self { items: items.into_boxed_slice(), has_env }
    }

    /// The items, in order.
    #[must_use]
    pub fn items(&self) -> &[Value] {
        &self.items
    }

    /// Change the item at `at` with `f`, keeping `has_env` exact; nothing if there
    /// is no such item.
    pub(crate) fn replace_with(&mut self, at: usize, f: impl FnOnce(&mut Value)) {
        let Some(item) = self.items.get_mut(at) else { return };
        let old_had = item.may_hold_env();
        f(item);
        let new_had = item.may_hold_env();
        self.has_env =
            rescan(self.has_env, old_had, new_had, || self.items.iter().any(Value::may_hold_env));
    }
}

/// Copies only the outer container; the items are shared.
impl Clone for Tuple {
    fn clone(&self) -> Self {
        Self { items: self.items.clone(), has_env: self.has_env }
    }
}

/// Whether a container whose `has_env` was `had` may hold an environment after one
/// item whose `may_hold_env` was `old_had` became one with `new_had`: scans the items
/// only when an environment-holding item was replaced by one without.
fn rescan(had: bool, old_had: bool, new_had: bool, scan: impl FnOnce() -> bool) -> bool {
    if new_had || !had {
        new_had
    } else if !old_had {
        true
    } else {
        scan()
    }
}

/// A record's fields, sorted by name, each name once. Records are immutable: a field
/// update (§5.3) builds a new record.
#[derive(Debug)]
pub struct Record {
    fields: Box<[(Name, Value)]>,
    has_env: bool,
}

impl Record {
    /// A record of `fields`; a later field replaces an earlier one of the same name.
    #[must_use]
    pub fn new(mut fields: Vec<(Name, Value)>) -> Self {
        // Sorted in place (the sort is stable), then each run of one name keeps its
        // last value in the run's first entry.
        if !fields.windows(2).all(|w| w[0].0 < w[1].0) {
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            fields.dedup_by(|later, kept| {
                let same = later.0 == kept.0;
                if same {
                    std::mem::swap(&mut later.1, &mut kept.1);
                }
                same
            });
        }
        let has_env = fields.iter().any(|(_, v)| v.may_hold_env());
        Self { fields: fields.into_boxed_slice(), has_env }
    }

    /// Change the value of the field at position `at` with `f`, keeping `has_env`
    /// exact; nothing if there is no such field.
    pub(crate) fn replace_with(&mut self, at: usize, f: impl FnOnce(&mut Value)) {
        let Some((_, value)) = self.fields.get_mut(at) else { return };
        let old_had = value.may_hold_env();
        f(value);
        let new_had = value.may_hold_env();
        self.has_env = rescan(self.has_env, old_had, new_had, || {
            self.fields.iter().any(|(_, v)| v.may_hold_env())
        });
    }

    /// The fields, sorted by name.
    #[must_use]
    pub fn fields(&self) -> &[(Name, Value)] {
        &self.fields
    }

    /// The position of field `name` in [`Record::fields`].
    pub(crate) fn position(&self, name: &str) -> Option<usize> {
        self.fields.binary_search_by(|(n, _)| (**n).cmp(name)).ok()
    }

    /// The value of field `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields.binary_search_by(|(n, _)| (**n).cmp(name)).ok().map(|i| &self.fields[i].1)
    }

    /// Field `name` and its position, checked first at position `hint` (where a
    /// read of records of one shape finds it every time), else searched for.
    #[inline]
    pub(crate) fn find(&self, name: &Name, hint: usize) -> Option<(usize, &Value)> {
        if let Some((n, v)) = self.fields.get(hint)
            && (Rc::ptr_eq(n, name) || **n == **name)
        {
            return Some((hint, v));
        }
        let i = self.fields.binary_search_by(|(n, _)| (**n).cmp(name)).ok()?;
        Some((i, &self.fields[i].1))
    }

    /// This record with field `name` set to `value`.
    #[must_use]
    pub fn with(&self, name: &str, value: Value) -> Self {
        let mut fields = self.fields.to_vec();
        fields.push((name.into(), value));
        Self::new(fields)
    }
}

/// Copies only the outer container; the values are shared.
impl Clone for Record {
    fn clone(&self) -> Self {
        Self { fields: self.fields.clone(), has_env: self.has_env }
    }
}

/// The nominal family of a [`Variant`] or [`Constructor`]: two families may both
/// declare a tag without their values being equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    /// `Ok` and `Err`.
    Result,
    /// `Some` and `None` (spec §8.2.1), which completions insert (§8.3.2).
    Option,
    /// Values of `error` declarations.
    Error,
    /// A named family (a machine's states, a sum type), for the modules that add them.
    Named(Name),
}

/// A constructed value: `Ok(v)`, `Err(e)`, `NotFound("x")`.
#[derive(Debug)]
pub struct Variant {
    family: Family,
    tag: Name,
    fields: Fields,
    has_env: bool,
}

/// A variant's fields: one field (`Ok(v)`, `Some(v)`, most constructors) is stored in
/// the variant itself, so building it allocates once.
#[derive(Debug)]
enum Fields {
    One(Value),
    Many(Box<[Value]>),
}

impl Fields {
    fn as_slice(&self) -> &[Value] {
        match self {
            Self::One(v) => std::slice::from_ref(v),
            Self::Many(items) => items,
        }
    }

    /// Move the fields out, leaving none.
    fn take(&mut self) -> Vec<Value> {
        match std::mem::replace(self, Self::Many(Box::default())) {
            Self::One(v) => vec![v],
            Self::Many(items) => items.into_vec(),
        }
    }
}

impl Variant {
    /// `tag(fields...)` of `family`.
    #[must_use]
    pub fn new(family: Family, tag: Name, mut fields: Vec<Value>) -> Self {
        if fields.len() == 1
            && let Some(field) = fields.pop()
        {
            return Self::one(family, tag, field);
        }
        let has_env = fields.iter().any(Value::may_hold_env);
        Self { family, tag, fields: Fields::Many(fields.into_boxed_slice()), has_env }
    }

    /// `tag(field)` of `family`.
    #[must_use]
    pub(crate) fn one(family: Family, tag: Name, field: Value) -> Self {
        let has_env = field.may_hold_env();
        Self { family, tag, fields: Fields::One(field), has_env }
    }

    /// The family.
    #[must_use]
    pub fn family(&self) -> &Family {
        &self.family
    }

    /// The constructor name.
    #[must_use]
    pub fn tag(&self) -> &str {
        &self.tag
    }

    /// The fields, in order.
    #[must_use]
    pub fn fields(&self) -> &[Value] {
        self.fields.as_slice()
    }
}

/// A constructor value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Constructor {
    /// Its family.
    pub family: Family,
    /// Its name.
    pub tag: Name,
    /// The number of fields.
    pub arity: usize,
}

/// A function value. `env` is `None` for a top-level `fn`, which sees only globals.
#[derive(Debug)]
pub struct Closure {
    pub(crate) fun: FnId,
    pub(crate) name: Option<Name>,
    pub(crate) arity: usize,
    pub(crate) env: Option<EnvPtr>,
    /// Whether normal completion is wrapped in `Ok` (`usesFailure` in the reference),
    /// computed at the first normal completion and kept, as the reference caches it.
    pub(crate) fallible: Cell<Option<bool>>,
}

impl Closure {
    /// The declared name, `None` for a lambda.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The number of parameters.
    #[must_use]
    pub fn arity(&self) -> usize {
        self.arity
    }
}

/// `f(a, _, c)`: the callee and the supplied arguments in their slots.
#[derive(Debug)]
pub struct Partial {
    pub(crate) callee: Value,
    pub(crate) args: Box<[Option<Value>]>,
    pub(crate) holes: usize,
    has_env: bool,
}

impl Partial {
    pub(crate) fn new(callee: Value, args: Vec<Option<Value>>) -> Self {
        let holes = args.iter().filter(|a| a.is_none()).count();
        let has_env = callee.may_hold_env() || args.iter().flatten().any(Value::may_hold_env);
        Self { callee, args: args.into_boxed_slice(), holes, has_env }
    }

    /// The number of open slots: the partial application's arity.
    #[must_use]
    pub fn holes(&self) -> usize {
        self.holes
    }
}

// --- construction helpers -------------------------------------------------------

/// The tags of the prelude's `Ok`, `Err` and `Some`.
#[derive(Clone, Copy)]
enum Tag {
    Ok,
    Err,
    Some,
}

thread_local! {
    /// The prelude's tags, shared instead of allocated with each value.
    static TAGS: [Name; 3] = [Rc::from("Ok"), Rc::from("Err"), Rc::from("Some")];
    /// `None`, which has no fields: one value, shared.
    static NONE: Value =
        Value::Variant(Rc::new(Variant::new(Family::Option, Rc::from("None"), vec![])));
}

fn tag(t: Tag) -> Name {
    TAGS.with(|tags| Rc::clone(&tags[t as usize]))
}

impl Value {
    /// A string value.
    #[must_use]
    pub fn str(s: &str) -> Self {
        Self::Str(s.into())
    }

    /// An integer value.
    #[must_use]
    pub fn int(n: i64) -> Self {
        Self::Int(Int::from(n))
    }

    /// A tuple value.
    #[must_use]
    pub fn tuple(items: Vec<Self>) -> Self {
        Self::Tuple(Rc::new(Tuple::new(items)))
    }

    /// A list value.
    #[must_use]
    pub fn list(items: Vec<Self>) -> Self {
        Self::List(Rc::new(Tuple::new(items)))
    }

    /// `Ok(value)`.
    #[must_use]
    pub fn ok(value: Self) -> Self {
        Self::Variant(Rc::new(Variant::one(Family::Result, tag(Tag::Ok), value)))
    }

    /// `Err(error)`.
    #[must_use]
    pub fn err(error: Self) -> Self {
        Self::Variant(Rc::new(Variant::one(Family::Result, tag(Tag::Err), error)))
    }

    /// `Some(value)`.
    #[must_use]
    pub fn some(value: Self) -> Self {
        Self::Variant(Rc::new(Variant::one(Family::Option, tag(Tag::Some), value)))
    }

    /// `None`.
    #[must_use]
    pub fn none() -> Self {
        NONE.with(Clone::clone)
    }

    /// An `error` value as a host builds it: `Value::error("NotFound", vec![])`.
    #[must_use]
    pub fn error(name: &str, fields: Vec<Self>) -> Self {
        Self::Variant(Rc::new(Variant::new(Family::Error, name.into(), fields)))
    }

    /// Whether this is `Ok(_)` or `Err(_)` (`isResult`).
    #[must_use]
    pub fn is_result(&self) -> bool {
        matches!(self, Self::Variant(v) if v.family == Family::Result)
    }

    /// Whether this is an `error` value (`isError`).
    #[must_use]
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Variant(v) if v.family == Family::Error)
    }

    /// Whether this is the `Err` constructor of the prelude.
    pub(crate) fn is_err_constructor(&self) -> bool {
        matches!(self, Self::Constructor(c) if c.family == Family::Result && &*c.tag == "Err")
    }

    /// Whether the value may reference the run's heap (a closure, possibly nested).
    /// Data without it can cross between runs and need not be traced.
    #[must_use]
    pub fn may_hold_env(&self) -> bool {
        match self {
            Self::Closure(_) => true,
            Self::Handler(h) => crate::handlers::may_hold_env(h),
            Self::Tuple(t) | Self::List(t) => t.has_env,
            Self::Variant(v) => v.has_env,
            Self::Record(r) => r.has_env,
            Self::Partial(p) => p.has_env,
            Self::Unit
            | Self::Bool(_)
            | Self::Int(_)
            | Self::Float(_)
            | Self::Str(_)
            | Self::Range(_)
            | Self::View(_)
            | Self::Constructor(_)
            | Self::Builtin(_) => false,
        }
    }
}

// --- stack-safe drop ---------------------------------------------------------------

/// Move the children of uniquely owned containers into a work list instead of
/// dropping them recursively.
fn drain(mut stack: Vec<Value>) {
    while let Some(value) = stack.pop() {
        match value {
            Value::Tuple(rc) | Value::List(rc) => {
                if let Ok(mut t) = Rc::try_unwrap(rc) {
                    stack.extend(std::mem::take(&mut t.items));
                }
            }
            Value::Variant(rc) => {
                if let Ok(mut v) = Rc::try_unwrap(rc) {
                    stack.extend(v.fields.take());
                }
            }
            Value::Record(rc) => {
                if let Ok(mut r) = Rc::try_unwrap(rc) {
                    stack.extend(
                        std::mem::take(&mut r.fields).into_vec().into_iter().map(|(_, v)| v),
                    );
                }
            }
            Value::Partial(rc) => {
                if let Ok(mut p) = Rc::try_unwrap(rc) {
                    stack.push(std::mem::replace(&mut p.callee, Value::Unit));
                    stack.extend(std::mem::take(&mut p.args).into_iter().flatten());
                }
            }
            _ => {}
        }
    }
}

/// Whether dropping `value` would drop a container's contents: it is the last
/// reference to a container. Otherwise dropping it only decrements a count, so a
/// container whose items are all like that drops them in place, without the work list.
fn owns_contents(value: &Value) -> bool {
    match value {
        Value::Tuple(rc) | Value::List(rc) => Rc::strong_count(rc) == 1,
        Value::Variant(rc) => Rc::strong_count(rc) == 1,
        Value::Record(rc) => Rc::strong_count(rc) == 1,
        Value::Partial(rc) => Rc::strong_count(rc) == 1,
        _ => false,
    }
}

impl Drop for Tuple {
    #[inline(never)]
    fn drop(&mut self) {
        if self.items.iter().any(owns_contents) {
            drain(std::mem::take(&mut self.items).into_vec());
        }
    }
}

impl Drop for Variant {
    #[inline(never)]
    fn drop(&mut self) {
        if self.fields.as_slice().iter().any(owns_contents) {
            drain(self.fields.take());
        }
    }
}

impl Drop for Record {
    #[inline(never)]
    fn drop(&mut self) {
        if self.fields.iter().any(|(_, v)| owns_contents(v)) {
            drain(
                std::mem::take(&mut self.fields).into_vec().into_iter().map(|(_, v)| v).collect(),
            );
        }
    }
}

impl Drop for Partial {
    #[inline(never)]
    fn drop(&mut self) {
        if owns_contents(&self.callee) || self.args.iter().flatten().any(owns_contents) {
            let mut stack = vec![std::mem::replace(&mut self.callee, Value::Unit)];
            stack.extend(std::mem::take(&mut self.args).into_iter().flatten());
            drain(stack);
        }
    }
}

// --- equality and comparability -------------------------------------------------------

/// Whether `==` and `!=` accept the value (`isComparable`): Int, Bool, String, Unit and
/// tuples and variants of them.
#[must_use]
pub fn is_comparable(value: &Value) -> bool {
    comparable_within(value, SHALLOW).unwrap_or_else(|| comparable_deep(value))
}

/// How deep equality and comparability recurse before they use a work list.
const SHALLOW: u32 = 16;

/// [`is_comparable`] recursing at most `depth` levels; `None` past that.
fn comparable_within(value: &Value, depth: u32) -> Option<bool> {
    let items = match value {
        Value::Unit
        | Value::Bool(_)
        | Value::Int(_)
        | Value::Float(_)
        | Value::Str(_)
        | Value::Range(_) => return Some(true),
        Value::Tuple(t) | Value::List(t) => t.items(),
        Value::Variant(x) => x.fields(),
        Value::Record(r) => {
            let depth = depth.checked_sub(1)?;
            for (_, v) in r.fields() {
                if !comparable_within(v, depth)? {
                    return Some(false);
                }
            }
            return Some(true);
        }
        _ => return Some(false),
    };
    let depth = depth.checked_sub(1)?;
    for v in items {
        if !comparable_within(v, depth)? {
            return Some(false);
        }
    }
    Some(true)
}

fn comparable_deep(value: &Value) -> bool {
    let mut stack = vec![value];
    while let Some(v) = stack.pop() {
        match v {
            Value::Unit
            | Value::Bool(_)
            | Value::Int(_)
            | Value::Float(_)
            | Value::Str(_)
            | Value::Range(_) => {}
            Value::Tuple(t) | Value::List(t) => stack.extend(t.items.iter()),
            Value::Variant(x) => stack.extend(x.fields()),
            Value::Record(r) => stack.extend(r.fields.iter().map(|(_, v)| v)),
            _ => return false,
        }
    }
    true
}

/// Structural equality of comparable values (`valuesEqual`); other values are equal
/// only to themselves.
#[must_use]
pub fn values_equal(a: &Value, b: &Value) -> bool {
    equal_within(a, b, SHALLOW).unwrap_or_else(|| equal_deep(a, b))
}

/// [`values_equal`] recursing at most `depth` levels; `None` past that.
fn equal_within(a: &Value, b: &Value, depth: u32) -> Option<bool> {
    let pairs = |xs: &[Value], ys: &[Value]| {
        let depth = depth.checked_sub(1)?;
        for (x, y) in xs.iter().zip(ys) {
            if !equal_within(x, y, depth)? {
                return Some(false);
            }
        }
        Some(true)
    };
    match (a, b) {
        (Value::List(x), Value::List(y)) | (Value::Tuple(x), Value::Tuple(y)) => {
            if x.items.len() != y.items.len() {
                return Some(false);
            }
            pairs(&x.items, &y.items)
        }
        (Value::Variant(x), Value::Variant(y)) => {
            if x.family != y.family || x.tag != y.tag || x.fields().len() != y.fields().len() {
                return Some(false);
            }
            pairs(x.fields(), y.fields())
        }
        (Value::Record(x), Value::Record(y)) => {
            if x.fields.len() != y.fields.len()
                || !x.fields.iter().zip(y.fields.iter()).all(|((a, _), (b, _))| a == b)
            {
                return Some(false);
            }
            let depth = depth.checked_sub(1)?;
            for ((_, x), (_, y)) in x.fields.iter().zip(y.fields.iter()) {
                if !equal_within(x, y, depth)? {
                    return Some(false);
                }
            }
            Some(true)
        }
        (Value::List(_) | Value::Tuple(_) | Value::Variant(_) | Value::Record(_), _) => Some(false),
        _ => Some(equal_deep(a, b)),
    }
}

fn equal_deep(a: &Value, b: &Value) -> bool {
    // A pair of leaves needs no work list.
    let mut stack = Vec::new();
    let mut next = Some((a, b));
    while let Some(pair) = next.take().or_else(|| stack.pop()) {
        match pair {
            (Value::Unit, Value::Unit) => {}
            (Value::Bool(x), Value::Bool(y)) if x == y => {}
            (Value::Int(x), Value::Int(y)) if x == y => {}
            // Ranges are equal when their bounds are (spec §2.3.7).
            (Value::Range(x), Value::Range(y)) if x == y => {}
            #[allow(clippy::float_cmp, reason = "IEEE equality is the provisional rule (P9)")]
            (Value::Float(x), Value::Float(y)) if x == y => {}
            (Value::List(x), Value::List(y)) if x.items.len() == y.items.len() => {
                stack.extend(x.items.iter().zip(y.items.iter()));
            }
            (Value::Str(x), Value::Str(y)) if x == y => {}
            (Value::Tuple(x), Value::Tuple(y)) if x.items.len() == y.items.len() => {
                stack.extend(x.items.iter().zip(y.items.iter()));
            }
            (Value::Variant(x), Value::Variant(y))
                if x.family == y.family
                    && x.tag == y.tag
                    && x.fields().len() == y.fields().len() =>
            {
                stack.extend(x.fields().iter().zip(y.fields()));
            }
            (Value::Record(x), Value::Record(y))
                if x.fields.len() == y.fields.len()
                    && x.fields.iter().zip(y.fields.iter()).all(|((a, _), (b, _))| a == b) =>
            {
                stack.extend(x.fields.iter().zip(y.fields.iter()).map(|((_, a), (_, b))| (a, b)));
            }
            (Value::Constructor(x), Value::Constructor(y)) if Rc::ptr_eq(x, y) => {}
            (Value::Closure(x), Value::Closure(y)) if Rc::ptr_eq(x, y) => {}
            (Value::Partial(x), Value::Partial(y)) if Rc::ptr_eq(x, y) => {}
            _ => return false,
        }
    }
    true
}

// --- printing ------------------------------------------------------------------------

/// `JSON.stringify` of a string, as the reference prints string values.
pub(crate) fn write_json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                use fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

enum Piece<'a> {
    Value(&'a Value),
    Text(&'static str),
    Label(&'a str),
}

/// A declaration's name as its module wrote it: a module graph links the names of
/// imported modules as `name@module` (crate `telos-modules`), and values print
/// without the suffix.
/// A name as written: without its module (`map@std/iterate`), and without the `#`
/// of a prelude constructor no program can write (`#reversed` prints as the call
/// that builds it, `reversed(1..8)`).
fn source_name(name: &str) -> &str {
    let name = name.strip_prefix('#').unwrap_or(name);
    name.split_once('@').map_or(name, |(written, _)| written)
}

/// The reference's `formatValue`: `42`, `"s"`, `()`, `(1, 2)`, `Ok(3)`, `NotFound`,
/// `<fn name>`, `<closure>`, `<partial>`, `<constructor Ok>`.
#[must_use]
pub fn format_value(value: &Value) -> String {
    let mut out = String::new();
    let mut stack = vec![Piece::Value(value)];
    while let Some(piece) = stack.pop() {
        let v = match piece {
            Piece::Text(t) => {
                out.push_str(t);
                continue;
            }
            Piece::Label(t) => {
                out.push_str(t);
                out.push_str(": ");
                continue;
            }
            Piece::Value(v) => v,
        };
        match v {
            Value::Unit => out.push_str("()"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Int(n) => out.push_str(&n.to_string()),
            Value::Range(r) => push_range(&mut out, r),
            Value::View(v) => format_view(&mut out, v),
            Value::Float(x) => out.push_str(&format_float(*x)),
            Value::Str(s) => write_json_string(&mut out, s),
            Value::List(t) => {
                out.push('[');
                push_items(&mut stack, &t.items, "]");
            }
            Value::Builtin(b) => {
                out.push_str("<fn ");
                out.push_str(b.name());
                out.push('>');
            }
            Value::Tuple(t) => {
                out.push('(');
                push_list(&mut stack, &t.items);
            }
            Value::Variant(x) => {
                out.push_str(source_name(&x.tag));
                if !x.fields().is_empty() {
                    out.push('(');
                    push_list(&mut stack, x.fields());
                }
            }
            Value::Record(r) if r.fields.is_empty() => out.push_str("{}"),
            Value::Record(r) => {
                out.push_str("{ ");
                stack.push(Piece::Text(" }"));
                for (i, (name, value)) in r.fields.iter().enumerate().rev() {
                    stack.push(Piece::Value(value));
                    stack.push(Piece::Label(name));
                    if i > 0 {
                        stack.push(Piece::Text(", "));
                    }
                }
            }
            Value::Constructor(c) => {
                out.push_str("<constructor ");
                out.push_str(source_name(&c.tag));
                out.push('>');
            }
            Value::Closure(c) => match &c.name {
                Some(name) => {
                    out.push_str("<fn ");
                    out.push_str(source_name(name));
                    out.push('>');
                }
                None => out.push_str("<closure>"),
            },
            Value::Partial(_) => out.push_str("<partial>"),
            Value::Handler(h) => out.push_str(&crate::handlers::format_value(h)),
        }
    }
    out
}

fn push_range(out: &mut String, r: &IntRange) {
    out.push_str(&r.first.to_string());
    out.push_str("..");
    out.push_str(&r.last.to_string());
}

/// A view prints as the call that builds it: `Range.by(1..8, 2)`, `reversed(1..8)`,
/// `String.scalars("abc")`.
fn format_view(out: &mut String, view: &View) {
    let stepped = |out: &mut String, range: &IntRange, step: &Int| {
        out.push_str("Range.by(");
        push_range(out, range);
        out.push_str(", ");
        out.push_str(&step.to_string());
        out.push(')');
    };
    match view {
        View::Stepped { range, step } => stepped(out, range, step),
        View::Scalars(text) => {
            out.push_str("String.scalars(");
            write_json_string(out, text);
            out.push(')');
        }
    }
}

/// How a float prints and displays (provisional: audit decision P9): Rust's shortest
/// round-trip form, always with a fraction or exponent (`3.0`, `0.1`, `1e100`).
#[must_use]
pub fn format_float(x: f64) -> String {
    format!("{x:?}")
}

/// Push `items` and a closing `)` so that they print in order, separated by `, `.
fn push_list<'a>(stack: &mut Vec<Piece<'a>>, items: &'a [Value]) {
    push_items(stack, items, ")");
}

/// Push `items` and `close` so that they print in order, separated by `, `.
fn push_items<'a>(stack: &mut Vec<Piece<'a>>, items: &'a [Value], close: &'static str) {
    stack.push(Piece::Text(close));
    for (i, item) in items.iter().enumerate().rev() {
        stack.push(Piece::Value(item));
        if i > 0 {
            stack.push(Piece::Text(", "));
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_value(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_the_reference() {
        let v = Value::tuple(vec![
            Value::int(1),
            Value::str("a\"b\n\u{1}"),
            Value::ok(Value::Unit),
            Value::error("NotFound", vec![]),
            Value::Bool(false),
        ]);
        assert_eq!(format_value(&v), r#"(1, "a\"b\n\u0001", Ok(()), NotFound, false)"#);
    }

    #[test]
    fn records_sort_their_fields_and_compare_structurally() {
        let a = Record::new(vec![("name".into(), Value::str("Ada")), ("id".into(), Value::int(1))]);
        let b = a.with("id", Value::int(1));
        let (a, b) = (Value::Record(Rc::new(a)), Value::Record(Rc::new(b)));
        assert_eq!(format_value(&a), r#"{ id: 1, name: "Ada" }"#);
        assert!(values_equal(&a, &b) && is_comparable(&a));
        let c = Value::Record(Rc::new(Record::new(vec![("id".into(), Value::int(1))])));
        assert!(!values_equal(&a, &c));
    }

    #[test]
    fn deep_values_drop_compare_and_print_without_recursion() {
        let build = || {
            let mut v = Value::Unit;
            for i in 0..1_000_000 {
                v = Value::tuple(vec![Value::int(i), v]);
            }
            v
        };
        let (a, b) = (build(), build());
        assert!(values_equal(&a, &b));
        assert!(is_comparable(&a));
        assert!(format_value(&a).starts_with("(999999, (999998, "));
        drop(a);
        drop(b);
    }
}
