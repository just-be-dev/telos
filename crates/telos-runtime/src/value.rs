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
    /// `reversed(range)` (`step` `None`) or `reversed(Range.by(range, step))`: the same
    /// items in descending order.
    Reversed {
        /// The range of the source.
        range: IntRange,
        /// The source's step, when it is a `Range.by` view.
        step: Option<Int>,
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
            Self::Reversed { range, step } => {
                let step = step.clone().unwrap_or_else(|| Int::from(1));
                // The last item of the ascending view: first + ⌊(last - first) / step⌋ * step.
                let start = if range.first > range.last {
                    range.last.clone()
                } else {
                    let span = range.last.sub(&range.first);
                    let count = span.div(&step).unwrap_or_else(|| Int::from(0));
                    range.first.add(&count.mul(&step))
                };
                Some((start, range.first.clone(), step.neg()))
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

    /// The items of `rc`, moved out when it is the only reference and copied
    /// otherwise, with whether any of them may hold an environment.
    pub(crate) fn into_items(rc: Rc<Self>) -> (Vec<Value>, bool) {
        match Rc::try_unwrap(rc) {
            Ok(mut t) => (std::mem::take(&mut t.items).into_vec(), t.has_env),
            Err(rc) => (rc.items.to_vec(), rc.has_env),
        }
    }

    /// A tuple of `items` that differ from a tuple whose `has_env` was `had_env` only
    /// at `slot`, whose old item's `may_hold_env` was `old_had`. Scans the items only
    /// when an environment-holding item was replaced by one without.
    pub(crate) fn replaced(items: Vec<Value>, had_env: bool, slot: usize, old_had: bool) -> Self {
        let new_has = items.get(slot).is_some_and(Value::may_hold_env);
        let has_env = if new_has || !had_env {
            new_has
        } else if !old_had {
            true
        } else {
            items.iter().any(Value::may_hold_env)
        };
        Self { items: items.into_boxed_slice(), has_env }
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
    pub fn new(fields: Vec<(Name, Value)>) -> Self {
        let mut sorted: Vec<(Name, Value)> = Vec::with_capacity(fields.len());
        for (name, value) in fields {
            match sorted.binary_search_by(|(n, _)| n.cmp(&name)) {
                Ok(i) => sorted[i].1 = value,
                Err(i) => sorted.insert(i, (name, value)),
            }
        }
        let has_env = sorted.iter().any(|(_, v)| v.may_hold_env());
        Self { fields: sorted.into_boxed_slice(), has_env }
    }

    /// The fields, sorted by name.
    #[must_use]
    pub fn fields(&self) -> &[(Name, Value)] {
        &self.fields
    }

    /// The fields of `rc`, sorted by name, moved out when it is the only reference
    /// and copied otherwise.
    pub(crate) fn into_fields(rc: Rc<Self>) -> Vec<(Name, Value)> {
        match Rc::try_unwrap(rc) {
            Ok(mut r) => std::mem::take(&mut r.fields).into_vec(),
            Err(rc) => rc.fields.to_vec(),
        }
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

    /// This record with field `name` set to `value`.
    #[must_use]
    pub fn with(&self, name: &str, value: Value) -> Self {
        let mut fields = self.fields.to_vec();
        fields.push((name.into(), value));
        Self::new(fields)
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
    fields: Box<[Value]>,
    has_env: bool,
}

impl Variant {
    /// `tag(fields...)` of `family`.
    #[must_use]
    pub fn new(family: Family, tag: Name, fields: Vec<Value>) -> Self {
        let has_env = fields.iter().any(Value::may_hold_env);
        Self { family, tag, fields: fields.into_boxed_slice(), has_env }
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
        &self.fields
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
        Self::Variant(Rc::new(Variant::new(Family::Result, "Ok".into(), vec![value])))
    }

    /// `Err(error)`.
    #[must_use]
    pub fn err(error: Self) -> Self {
        Self::Variant(Rc::new(Variant::new(Family::Result, "Err".into(), vec![error])))
    }

    /// `Some(value)`.
    #[must_use]
    pub fn some(value: Self) -> Self {
        Self::Variant(Rc::new(Variant::new(Family::Option, "Some".into(), vec![value])))
    }

    /// `None`.
    #[must_use]
    pub fn none() -> Self {
        Self::Variant(Rc::new(Variant::new(Family::Option, "None".into(), vec![])))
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
                    stack.extend(std::mem::take(&mut v.fields));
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

impl Drop for Tuple {
    fn drop(&mut self) {
        if !self.items.is_empty() {
            drain(std::mem::take(&mut self.items).into_vec());
        }
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        if !self.fields.is_empty() {
            drain(std::mem::take(&mut self.fields).into_vec());
        }
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        if !self.fields.is_empty() {
            drain(
                std::mem::take(&mut self.fields).into_vec().into_iter().map(|(_, v)| v).collect(),
            );
        }
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        let mut stack = vec![std::mem::replace(&mut self.callee, Value::Unit)];
        stack.extend(std::mem::take(&mut self.args).into_iter().flatten());
        drain(stack);
    }
}

// --- equality and comparability -------------------------------------------------------

/// Whether `==` and `!=` accept the value (`isComparable`): Int, Bool, String, Unit and
/// tuples and variants of them.
#[must_use]
pub fn is_comparable(value: &Value) -> bool {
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
            Value::Variant(x) => stack.extend(x.fields.iter()),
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
    let mut stack = vec![(a, b)];
    while let Some(pair) = stack.pop() {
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
                if x.family == y.family && x.tag == y.tag && x.fields.len() == y.fields.len() =>
            {
                stack.extend(x.fields.iter().zip(y.fields.iter()));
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
fn source_name(name: &str) -> &str {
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
                if !x.fields.is_empty() {
                    out.push('(');
                    push_list(&mut stack, &x.fields);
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
        View::Reversed { range, step } => {
            out.push_str("reversed(");
            match step {
                Some(step) => stepped(out, range, step),
                None => push_range(out, range),
            }
            out.push(')');
        }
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
