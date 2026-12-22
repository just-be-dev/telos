//! `match` and patterns (spec §2.2, §2.3): resolving patterns at load, checking them
//! (the reference's `checkMatch`), and the matcher that `match`, operation clauses and
//! machine transitions share.
//!
//! | Hook | Called by | For |
//! | --- | --- | --- |
//! | [`lower_match`] | [`Lowerer::expr`] | `match scrutinee { arms }` |
//! | [`eval`] | `Machine::eval` for [`Node::Pattern`] | pushing a [`PatternFrame`] and evaluating the scrutinee |
//! | [`resume`] | `Machine::resume` for `Frame::Pattern` | the scrutinee's value: pick the first matching arm, bind its names in a new scope, evaluate the body in tail position |
//! | [`trace_frame`] | the collector | the scope a frame keeps |
//!
//! For [`handlers`](crate::handlers): [`lower_pattern`] and [`check_binders`] resolve
//! and check a clause's patterns, [`coverage::analyze`] checks its rows, and
//! [`match_all`] matches the operation's arguments (and a machine's state) at run time.
//!
//! # Semantics
//!
//! Constructors are resolved statically, when the program loads, against the prelude
//! (`Ok`, `Err`, `Some`, `None`), the program's `error` declarations and constructors
//! a handler adds (a machine's states, [`Lowerer::with_constructors`]). A pattern that
//! names an unknown constructor or gives it the wrong number of fields fails the load;
//! so does a `match` with an unreachable arm or one that does not cover its cases
//! (spec §2.3.4; `Int` and `String` literals and open error sets are left to run time).
//! A value no arm covers at run time is a defect, not an expected error.
//!
//! Matching evaluates nothing (§2.3.5): it is a pure function of a value and a pattern,
//! written with an explicit work list since values nest deeper than the native stack.
//! An alias binds the value its subpattern matched; or-alternatives are tried left to
//! right and bind the same names (checked at load).

pub(crate) mod coverage;

use std::rc::Rc;

use telos_core::{Diagnostic, Phase, Span};
use telos_ir::ast::{self, Literal, PatternKind};

use crate::codes;
use crate::completion::Target;
use crate::heap::{Binding, Tracer};
use crate::int::Int;
use crate::ir::{Node, NodeId};
use crate::lower::Lowerer;
use crate::machine::{Env, Frame, Machine, defect};
use crate::value::{Family, Name, Record, Value, format_value, values_equal};

/// What a pattern needs to know about a constructor it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CtorInfo {
    /// Its family: values of other families never match.
    pub(crate) family: Family,
    /// Its number of fields.
    pub(crate) arity: usize,
    /// Whether it belongs to a tagged union (`type`, §2.3.3).
    pub(crate) union: bool,
}

/// A pattern with its constructors resolved. Its nesting is the source's, bounded by
/// the parser's limit.
#[derive(Debug)]
pub(crate) enum Pat {
    /// `_`.
    Wild,
    /// `x`.
    Bind(Name),
    /// `1`, `"s"`, `true`: equal values match.
    Lit(Value),
    /// `1..3`: the `Int`s from the first to the last, inclusive (spec §2.3.7).
    Range(Int, Int),
    /// `()` (no items) or `(p, q, ...)`.
    Tuple(Box<[Pat]>),
    /// `Name(p, ...)` or `Name`; no family for a short name several unions declare.
    Ctor { family: Option<Family>, tag: Name, args: Box<[Pat]> },
    /// `Effect.Op(p, ...)`: a request description of that operation (spec §5.9.1),
    /// its stored arguments matched in order. Matching never performs it.
    Request { effect: Name, op: Name, args: Box<[Pat]> },
    /// `p as x`.
    Alias(Box<Pat>, Name),
    /// `p | q`.
    Or(Box<[Pat]>),
    /// `{ name: p, ..rest }`: the named fields, in source order, and the name that
    /// binds a record of the other fields.
    Record { fields: Box<[(Name, Pat)]>, rest: Option<Name> },
}

impl Pat {
    /// The names the pattern binds, each once (alternatives bind the same names).
    pub(crate) fn names(&self, out: &mut Vec<Name>) {
        match self {
            Self::Wild | Self::Lit(_) | Self::Range(..) => {}
            Self::Bind(name) => out.push(Rc::clone(name)),
            Self::Tuple(items)
            | Self::Ctor { args: items, .. }
            | Self::Request { args: items, .. } => {
                for p in items {
                    p.names(out);
                }
            }
            Self::Alias(inner, name) => {
                out.push(Rc::clone(name));
                inner.names(out);
            }
            Self::Or(alts) => {
                if let Some(first) = alts.first() {
                    first.names(out);
                }
            }
            Self::Record { fields, rest } => {
                for (_, p) in fields {
                    p.names(out);
                }
                if let Some(rest) = rest {
                    out.push(Rc::clone(rest));
                }
            }
        }
    }
}

/// One arm of a lowered `match` or `catch`.
#[derive(Debug)]
pub(crate) struct Arm {
    pattern: Pat,
    /// `if guard`: run with the arm's names bound; the arm is taken only if `true`.
    guard: Option<NodeId>,
    body: NodeId,
}

impl Arm {
    pub(crate) fn pattern(&self) -> &Pat {
        &self.pattern
    }

    pub(crate) fn guard(&self) -> Option<NodeId> {
        self.guard
    }

    pub(crate) fn body(&self) -> NodeId {
        self.body
    }
}

/// A lowered `match`, or a `catch` (§8.4).
///
/// The register VM compiles a `match` itself (`fast::Compiler::match_`): a change
/// to [`select`] or [`run_arm`] must be made there too.
#[derive(Debug)]
pub(crate) struct PatternNode {
    scrutinee: NodeId,
    arms: Box<[Arm]>,
    /// Set for a `catch`.
    catch: Option<CatchNode>,
}

impl PatternNode {
    /// Whether this is a `catch`, not a `match`.
    pub(crate) fn is_catch(&self) -> bool {
        self.catch.is_some()
    }

    /// The value matched.
    pub(crate) fn scrutinee(&self) -> NodeId {
        self.scrutinee
    }

    /// The arms, in order.
    pub(crate) fn arms(&self) -> &[Arm] {
        &self.arms
    }

    /// The nodes this construct evaluates, for the fast path's analyses.
    pub(crate) fn children(&self, out: &mut Vec<NodeId>) {
        out.push(self.scrutinee);
        for arm in &self.arms {
            out.extend(arm.guard);
            out.push(arm.body);
        }
    }
}

/// What a `catch` does besides matching.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CatchNode {
    /// A block operand: a failure boundary for the block (§8.4). Otherwise the operand
    /// is a `Result` whose `Err` is inspected.
    block: bool,
    /// The checker found the recovery partial: success values are wrapped in `Ok` and
    /// an occurrence no arm takes becomes `Err` (§8.4). Otherwise such an occurrence
    /// fails outward.
    residual: bool,
}

/// A `match` or `catch` waiting for a value.
#[derive(Debug)]
pub(crate) enum PatternFrame {
    /// Its scrutinee, or the operand of a `catch` (which also stops failures of a
    /// block operand).
    Scrutinee { node: NodeId, env: Env },
    /// The guard of an arm.
    Guard(Box<Guarded>),
    /// The value of a recovery arm of a partial `catch`, wrapped in `Ok`.
    Recovered,
}

/// An arm whose pattern matched, waiting for its guard.
#[derive(Debug)]
pub(crate) struct Guarded {
    node: NodeId,
    env: Env,
    /// The arm's index.
    arm: usize,
    /// The matched value (an error occurrence for a `catch`).
    value: Value,
    /// The arm's names, bound.
    scope: Env,
}

fn load_error(code: telos_core::Code, message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::error(Phase::Runtime, code, message).with_span(span)
}

// --- lowering and load-time checks ---------------------------------------------------

/// Lower `match scrutinee { arms }`, the expression at `span`. With `tail`, the arms
/// are in return position (§8.3.2). Checks the match first, as the reference does
/// before the matches nested in it; a failed check is recorded with
/// [`Lowerer::reject`].
pub(crate) fn lower_match(
    lw: &mut Lowerer,
    m: &ast::Match,
    span: Span,
    tail: Option<Target>,
) -> Node {
    let Some(patterns) = lower_arms(lw, &m.arms) else {
        lw.expr(&m.scrutinee);
        return Node::Const(Value::Unit);
    };
    if let Err(e) = check_coverage(lw, m, span) {
        lw.reject(e);
    }
    let scrutinee = lw.expr(&m.scrutinee);
    let arms = build_arms(lw, &m.arms, patterns, tail);
    Node::Pattern(PatternNode { scrutinee, arms, catch: None })
}

/// Lower `operand catch { arms }`, the expression spanning `span` (§8.4). Whether the
/// recovery is partial is the checker's decision, recorded as a
/// [`Target::Recovery`] insertion at `span`; coverage is the checker's.
pub(crate) fn lower_catch(
    lw: &mut Lowerer,
    operand: &ast::Expr,
    arms: &[ast::MatchArm],
    span: Span,
) -> Node {
    let Some(patterns) = lower_arms(lw, arms) else {
        lw.expr(operand);
        return Node::Const(Value::Unit);
    };
    let block = matches!(operand.kind, ast::ExprKind::Block(_));
    let residual = lw.completion_at(span, Target::Recovery).is_some();
    let scrutinee = lw.expr(operand);
    let arms = build_arms(lw, arms, patterns, None);
    Node::Pattern(PatternNode { scrutinee, arms, catch: Some(CatchNode { block, residual }) })
}

/// Resolve the arms' patterns and check their binders; `None` once one is rejected.
fn lower_arms(lw: &mut Lowerer, arms: &[ast::MatchArm]) -> Option<Vec<Pat>> {
    let mut patterns = Vec::with_capacity(arms.len());
    for arm in arms {
        match lower_pattern(lw, &arm.pattern)
            .and_then(|p| check_binders(&[&arm.pattern], arm.span).map(|_| p))
        {
            Ok(p) => patterns.push(p),
            Err(e) => {
                lw.reject(e);
                return None;
            }
        }
    }
    Some(patterns)
}

fn build_arms(
    lw: &mut Lowerer,
    arms: &[ast::MatchArm],
    patterns: Vec<Pat>,
    tail: Option<Target>,
) -> Box<[Arm]> {
    arms.iter()
        .zip(patterns)
        .map(|(arm, pattern)| {
            let guard = arm.guard.as_ref().map(|g| lw.expr(g));
            let body = match tail {
                Some(target) => lw.tail_expr(&arm.body, target),
                None => lw.expr(&arm.body),
            };
            Arm { pattern, guard, body }
        })
        .collect()
}

/// `checkMatch`'s coverage part: no unreachable arm, no missing case.
fn check_coverage(lw: &Lowerer, m: &ast::Match, span: Span) -> Result<(), Diagnostic> {
    if m.selected_row.as_ref().is_some_and(|(owner, _)| owner.contains("#row")) {
        // The checker already verified the exact suffix before erasure.
        return Ok(());
    }
    let rows: Vec<Vec<&ast::Pattern>> = m.arms.iter().map(|a| vec![&a.pattern]).collect();
    let guarded: Vec<bool> = m.arms.iter().map(|a| a.guard.is_some()).collect();
    // The runtime has erased answer types. Preserve the checker's
    // restriction for an indexed request instead of reopening the family.
    let filtered;
    let constructors = if m.impossible_operations.is_empty() {
        lw.constructors()
    } else {
        filtered = lw
            .constructors()
            .iter()
            .filter(|(n, _)| !m.impossible_operations.iter().any(|op| op == n.as_ref()))
            .cloned()
            .collect::<Vec<_>>();
        &filtered
    };
    let result = coverage::analyze(&rows, &guarded, constructors, false)
        .map_err(|message| load_error(codes::PATTERN, message, span))?;
    if let Some(&first) = result.unreachable.first() {
        let arm = &m.arms[first];
        return Err(load_error(
            codes::UNREACHABLE,
            format!(
                "This match arm {} is unreachable; earlier arms match first",
                coverage::format_pattern(&arm.pattern)
            ),
            arm.span,
        ));
    }
    if let Some(missing) = result.missing {
        return Err(load_error(
            codes::NON_EXHAUSTIVE,
            format!(
                "This match does not cover {}; add an arm for it or a catch-all _",
                missing.join(", ")
            ),
            span,
        ));
    }
    Ok(())
}

/// Resolve `p`'s constructors (`checkPattern`): each must exist and get its fields.
///
/// # Errors
///
/// A load-time [`codes::PATTERN`] diagnostic at the first offending constructor.
pub(crate) fn lower_pattern(lw: &Lowerer, p: &ast::Pattern) -> Result<Pat, Diagnostic> {
    Ok(match &p.kind {
        PatternKind::Wild => Pat::Wild,
        PatternKind::Bind(name) => Pat::Bind(name.as_str().into()),
        PatternKind::Lit(lit) => Pat::Lit(match lit {
            Literal::Int(n) => Value::Int(Int::from_literal(n)),
            Literal::Str(s) => Value::str(s),
            Literal::Bool(b) => Value::Bool(*b),
        }),
        PatternKind::Range { start, end } => {
            Pat::Range(Int::from_literal(start), Int::from_literal(end))
        }
        PatternKind::Tuple(items) => {
            Pat::Tuple(items.iter().map(|i| lower_pattern(lw, i)).collect::<Result<_, _>>()?)
        }
        PatternKind::Alias { pattern, name, .. } => {
            Pat::Alias(Box::new(lower_pattern(lw, pattern)?), name.as_str().into())
        }
        PatternKind::Or(alts) => {
            Pat::Or(alts.iter().map(|a| lower_pattern(lw, a)).collect::<Result<_, _>>()?)
        }
        PatternKind::Ctor { name, args } => {
            let Some(info) = lw.constructor(&name.name) else {
                return Err(load_error(
                    codes::PATTERN,
                    format!("Unknown constructor {} in a pattern", name.name),
                    p.span,
                ));
            };
            if info.arity != args.len() {
                return Err(load_error(
                    codes::PATTERN,
                    format!(
                        "{} has {} field(s) but the pattern gives {}",
                        name.name,
                        info.arity,
                        args.len()
                    ),
                    p.span,
                ));
            }
            // A short name two unions declare is resolved by the matched type, which the
            // checker knows: any value reaching this position has that tag's family.
            let family = (!lw.is_ambiguous(&name.name)).then(|| info.family.clone());
            let args = args.iter().map(|a| lower_pattern(lw, a)).collect::<Result<_, _>>()?;
            Pat::Ctor { family, tag: name.as_str().into(), args }
        }
        PatternKind::Record { fields, rest } => {
            let fields = fields
                .iter()
                .map(|f| {
                    let name: Name = f.name.as_str().into();
                    let pat = match &f.pattern {
                        Some(p) => lower_pattern(lw, p)?,
                        None => Pat::Bind(name.clone()),
                    };
                    Ok((name, pat))
                })
                .collect::<Result<_, Diagnostic>>()?;
            let rest = rest.as_ref().filter(|r| r.name != "_").map(|r| r.as_str().into());
            Pat::Record { fields, rest }
        }
        PatternKind::Request { effect, op, args } => {
            let Some(def) = lw.effect(effect.as_str()) else {
                return Err(load_error(
                    codes::PATTERN,
                    format!("Unknown effect {} in a request pattern", effect.as_str()),
                    p.span,
                ));
            };
            let tag = format!("{}.{}", effect.as_str(), op.as_str());
            let Some(info) = lw.constructor(&tag) else {
                return Err(load_error(
                    codes::PATTERN,
                    format!("{} has no operation {}", effect.as_str(), op.as_str()),
                    p.span,
                ));
            };
            if info.arity != args.len() {
                return Err(load_error(
                    codes::PATTERN,
                    format!(
                        "{tag} takes {} argument(s) but the pattern gives {}",
                        info.arity,
                        args.len()
                    ),
                    p.span,
                ));
            }
            drop(def);
            let args = args.iter().map(|a| lower_pattern(lw, a)).collect::<Result<_, _>>()?;
            Pat::Request {
                effect: ast::row_family(effect.as_str()).0.into(),
                op: op.as_str().into(),
                args,
            }
        }
    })
}

/// Reject a pattern that can fail to match, where `owner`'s pattern must always match
/// (a completion clause).
pub(crate) fn check_irrefutable(
    lw: &Lowerer,
    p: &ast::Pattern,
    owner: &str,
) -> Result<(), Diagnostic> {
    let result = coverage::analyze(&[vec![p]], &[], lw.constructors(), false)
        .map_err(|message| load_error(codes::PATTERN, message, p.span))?;
    match result.missing {
        Some(missing) => Err(load_error(
            codes::NON_EXHAUSTIVE,
            format!(
                "The completion pattern of {owner} must always match; it does not cover {}",
                missing.join(", ")
            ),
            p.span,
        )),
        None => Ok(()),
    }
}

/// The names one alternative of `p` binds, in order (`binders`), checking that the
/// alternatives of each or-pattern bind the same names and none twice.
fn binders(p: &ast::Pattern, at: Span, out: &mut Vec<String>) -> Result<(), Diagnostic> {
    match &p.kind {
        PatternKind::Wild | PatternKind::Lit(_) | PatternKind::Range { .. } => {}
        PatternKind::Bind(name) => out.push(name.name.clone()),
        PatternKind::Alias { pattern, name, .. } => {
            binders(pattern, at, out)?;
            out.push(name.name.clone());
        }
        PatternKind::Tuple(items)
        | PatternKind::Ctor { args: items, .. }
        | PatternKind::Request { args: items, .. } => {
            for item in items {
                binders(item, at, out)?;
            }
        }
        PatternKind::Record { fields, rest } => {
            for f in fields {
                match &f.pattern {
                    Some(p) => binders(p, at, out)?,
                    None => out.push(f.name.name.clone()),
                }
            }
            if let Some(rest) = rest.as_ref().filter(|r| r.name != "_") {
                out.push(rest.name.clone());
            }
        }
        PatternKind::Or(alts) => {
            let mut sets = Vec::with_capacity(alts.len());
            for alt in alts {
                let mut names = Vec::new();
                binders(alt, at, &mut names)?;
                reject_duplicates(&names, at)?;
                sets.push(names);
            }
            let key = |names: &[String]| {
                let mut sorted = names.to_vec();
                sorted.sort();
                sorted.join(", ")
            };
            let first = sets.first().cloned().unwrap_or_default();
            for names in &sets[1.min(sets.len())..] {
                if key(names) != key(&first) {
                    return Err(load_error(
                        codes::PATTERN,
                        format!(
                            "The alternatives of a pattern must bind the same names: {{{}}} vs {{{}}}",
                            key(&first),
                            key(names)
                        ),
                        p.span,
                    ));
                }
            }
            out.extend(first);
        }
    }
    Ok(())
}

fn reject_duplicates(names: &[String], at: Span) -> Result<(), Diagnostic> {
    let mut seen = std::collections::HashSet::new();
    for name in names {
        if !seen.insert(name) {
            return Err(load_error(
                codes::PATTERN,
                format!("{name} is bound twice in one pattern; use a different name"),
                at,
            ));
        }
    }
    Ok(())
}

/// Check the patterns of one arm or clause taken as a whole (a machine clause's state
/// and argument patterns together): a name is bound at most once per alternative
/// (§2.3.6). Returns the bound names. Errors are reported at `at`, the arm or clause.
///
/// # Errors
///
/// A load-time [`codes::PATTERN`] diagnostic.
pub(crate) fn check_binders(
    patterns: &[&ast::Pattern],
    at: Span,
) -> Result<Vec<String>, Diagnostic> {
    let mut names = Vec::new();
    for p in patterns {
        binders(p, at, &mut names)?;
    }
    reject_duplicates(&names, at)?;
    Ok(names)
}

// --- matching ------------------------------------------------------------------------

/// Match `values` against `patterns` position by position, appending the bindings to
/// `out`. On failure `out` is left as it was. `patterns` and `values` have one length.
pub(crate) fn match_all(patterns: &[Pat], values: &[Value], out: &mut Vec<Binding>) -> bool {
    if patterns.len() != values.len() {
        return false;
    }
    let mark = out.len();
    // Most patterns have no alternatives: match them directly, without work lists.
    for (p, v) in patterns.iter().zip(values) {
        match match_direct(p, v, out, DIRECT_DEPTH) {
            Some(true) => {}
            Some(false) => {
                out.truncate(mark);
                return false;
            }
            None => {
                out.truncate(mark);
                return match_choices(patterns, values, out);
            }
        }
    }
    true
}

/// How deep [`match_direct`] follows a pattern before leaving it to the work lists.
const DIRECT_DEPTH: u32 = 32;

/// Match `v` against `p` as [`match_all`] does, in the same order, recursing at most
/// `depth` levels: `Some` the outcome, or `None` (with `out` partly extended) for a
/// pattern with alternatives or nested deeper than that.
fn match_direct(p: &Pat, v: &Value, out: &mut Vec<Binding>, depth: u32) -> Option<bool> {
    let depth = depth.checked_sub(1)?;
    let all = |pats: &mut dyn Iterator<Item = (&Pat, &Value)>, out: &mut Vec<Binding>| {
        for (p, v) in pats {
            if !match_direct(p, v, out, depth)? {
                return Some(false);
            }
        }
        Some(true)
    };
    match p {
        Pat::Wild => Some(true),
        Pat::Bind(name) => {
            out.push(binding(name, v));
            Some(true)
        }
        Pat::Lit(lit) => Some(values_equal(lit, v)),
        Pat::Range(first, last) => Some(matches!(v, Value::Int(n) if first <= n && n <= last)),
        Pat::Tuple(items) if items.is_empty() => Some(matches!(v, Value::Unit)),
        Pat::Tuple(items) => match v {
            Value::Tuple(t) if t.items().len() == items.len() => {
                all(&mut items.iter().zip(t.items()), out)
            }
            _ => Some(false),
        },
        Pat::Ctor { family, tag, args } => match v {
            Value::Variant(x)
                if family.as_ref().is_none_or(|f| x.family() == f)
                    && x.tag() == &**tag
                    && x.fields().len() == args.len() =>
            {
                all(&mut args.iter().zip(x.fields()), out)
            }
            _ => Some(false),
        },
        Pat::Record { fields, rest } => {
            let Value::Record(r) = v else { return Some(false) };
            // Every field is looked up before anything binds, as `match_choices` does.
            if fields.iter().any(|(name, _)| r.get(name).is_none()) {
                return Some(false);
            }
            if let Some(rest) = rest {
                let others = r
                    .fields()
                    .iter()
                    .filter(|(n, _)| !fields.iter().any(|(f, _)| f == n))
                    .cloned()
                    .collect();
                let value = Value::Record(Rc::new(Record::new(others)));
                out.push(Binding { name: Rc::clone(rest), value, mutable: false });
            }
            let mut items = fields.iter().filter_map(|(name, pat)| Some((pat, r.get(name)?)));
            all(&mut items, out)
        }
        Pat::Request { effect, op, args } => match crate::handlers::request_parts(v) {
            Some((e, o, values)) if e == &**effect && o == &**op && values.len() == args.len() => {
                all(&mut args.iter().zip(values), out)
            }
            _ => Some(false),
        },
        Pat::Alias(inner, name) => {
            out.push(binding(name, v));
            match_direct(inner, v, out, depth)
        }
        Pat::Or(_) => None,
    }
}

/// [`match_all`] with work lists: patterns with alternatives, or nested deeply.
fn match_choices(patterns: &[Pat], values: &[Value], out: &mut Vec<Binding>) -> bool {
    let mark = out.len();
    // Each choice point: the work left when it was taken and the bindings made so far.
    let mut choices: Vec<(Vec<(&Pat, &Value)>, usize)> =
        vec![(patterns.iter().zip(values).rev().collect(), mark)];
    'choice: while let Some((mut work, bound)) = choices.pop() {
        out.truncate(bound);
        while let Some((p, v)) = work.pop() {
            match p {
                Pat::Wild => {}
                Pat::Bind(name) => out.push(binding(name, v)),
                Pat::Lit(lit) => {
                    if !values_equal(lit, v) {
                        continue 'choice;
                    }
                }
                Pat::Range(first, last) => match v {
                    Value::Int(n) if first <= n && n <= last => {}
                    _ => continue 'choice,
                },
                Pat::Tuple(items) if items.is_empty() => {
                    if !matches!(v, Value::Unit) {
                        continue 'choice;
                    }
                }
                Pat::Tuple(items) => match v {
                    Value::Tuple(t) if t.items().len() == items.len() => {
                        work.extend(items.iter().zip(t.items()).rev());
                    }
                    _ => continue 'choice,
                },
                Pat::Ctor { family, tag, args } => match v {
                    Value::Variant(x)
                        if family.as_ref().is_none_or(|f| x.family() == f)
                            && x.tag() == &**tag
                            && x.fields().len() == args.len() =>
                    {
                        work.extend(args.iter().zip(x.fields()).rev());
                    }
                    _ => continue 'choice,
                },
                Pat::Record { fields, rest } => {
                    let Value::Record(r) = v else { continue 'choice };
                    let mut items = Vec::with_capacity(fields.len());
                    for (name, pat) in fields.iter() {
                        let Some(field) = r.get(name) else { continue 'choice };
                        items.push((pat, field));
                    }
                    if let Some(rest) = rest {
                        let others = r
                            .fields()
                            .iter()
                            .filter(|(n, _)| !fields.iter().any(|(f, _)| f == n))
                            .cloned()
                            .collect();
                        let value = Value::Record(Rc::new(Record::new(others)));
                        out.push(Binding { name: Rc::clone(rest), value, mutable: false });
                    }
                    work.extend(items.into_iter().rev());
                }
                Pat::Request { effect, op, args } => match crate::handlers::request_parts(v) {
                    Some((e, o, values))
                        if e == &**effect && o == &**op && values.len() == args.len() =>
                    {
                        work.extend(args.iter().zip(values).rev());
                    }
                    _ => continue 'choice,
                },
                Pat::Alias(inner, name) => {
                    // Binds the whole value; bindings are unordered within a pattern.
                    out.push(binding(name, v));
                    work.push((inner, v));
                }
                Pat::Or(alts) => {
                    let Some((first, rest)) = alts.split_first() else { continue 'choice };
                    for alt in rest.iter().rev() {
                        let mut alternative = work.clone();
                        alternative.push((alt, v));
                        choices.push((alternative, out.len()));
                    }
                    work.push((first, v));
                }
            }
        }
        return true;
    }
    out.truncate(mark);
    false
}

/// Match `value` against `pattern` (`matchPattern`), appending the bindings to `out`.
pub(crate) fn match_pattern(pattern: &Pat, value: &Value, out: &mut Vec<Binding>) -> bool {
    match_all(std::slice::from_ref(pattern), std::slice::from_ref(value), out)
}

fn binding(name: &Name, value: &Value) -> Binding {
    Binding { name: Rc::clone(name), value: value.clone(), mutable: false }
}

// --- evaluation ----------------------------------------------------------------------

/// Start evaluating the `match` or `catch` `node` (with `id`) in `env`. Match arm
/// bodies run in tail position, so an error value there fails whatever `capture` is
/// (as in the reference).
pub(crate) fn eval(
    m: &mut Machine,
    id: NodeId,
    node: &PatternNode,
    env: Env,
    _capture: bool,
) -> Result<(), Diagnostic> {
    m.push(Frame::Pattern(PatternFrame::Scrutinee { node: id, env }));
    m.eval_next(node.scrutinee, env, false);
    Ok(())
}

fn pattern_node(code: &crate::ir::Code, node: NodeId) -> Result<&PatternNode, Diagnostic> {
    match code.node(node) {
        Node::Pattern(p) => Ok(p),
        _ => Err(defect(codes::INTERNAL, "not a match", None)),
    }
}

/// Deliver a value to `frame`, just popped from the stack.
pub(crate) fn resume(m: &mut Machine, frame: PatternFrame, value: Value) -> Result<(), Diagnostic> {
    let code = Rc::clone(&m.code);
    match frame {
        PatternFrame::Scrutinee { node, env } => {
            let p = pattern_node(&code, node)?;
            let Some(catch) = p.catch else { return select(m, node, env, value, 0) };
            match value {
                Value::Variant(v)
                    if v.family() == &Family::Result && (catch.block || v.tag() == "Ok") =>
                {
                    let inner = v.fields().first().cloned().unwrap_or(Value::Unit);
                    if v.tag() == "Ok" {
                        succeed(m, catch, inner);
                        Ok(())
                    } else {
                        select(m, node, env, inner, 0)
                    }
                }
                Value::Variant(v) if v.family() == &Family::Result => {
                    let inner = v.fields().first().cloned().unwrap_or(Value::Unit);
                    select(m, node, env, inner, 0)
                }
                other if catch.block => {
                    succeed(m, catch, other);
                    Ok(())
                }
                other => Err(defect(
                    codes::PROPAGATE_NON_RESULT,
                    format!("catch expects a Result, got {}", format_value(&other)),
                    Some(code.span(node)),
                )),
            }
        }
        PatternFrame::Guard(g) => match value {
            Value::Bool(true) => {
                let p = pattern_node(&code, g.node)?;
                run_arm(m, p, &p.arms[g.arm], g.scope);
                Ok(())
            }
            Value::Bool(false) => select(m, g.node, g.env, g.value, g.arm + 1),
            other => Err(defect(
                codes::TYPE_MISMATCH,
                format!("A guard must be a Bool, got {}", format_value(&other)),
                Some(code.span(g.node)),
            )),
        },
        PatternFrame::Recovered => {
            m.give(Value::ok(value));
            Ok(())
        }
    }
}

/// A failure unwinding through `frame`: a block `catch` waiting for its operand
/// recovers it (true); any other frame lets it pass.
pub(crate) fn unwind(
    m: &mut Machine,
    frame: PatternFrame,
    error: &Value,
) -> Result<bool, Diagnostic> {
    let PatternFrame::Scrutinee { node, env } = frame else { return Ok(false) };
    let code = Rc::clone(&m.code);
    let p = pattern_node(&code, node)?;
    if !p.catch.is_some_and(|c| c.block) {
        return Ok(false);
    }
    select(m, node, env, error.clone(), 0)?;
    Ok(true)
}

/// The success value of a `catch`.
fn succeed(m: &mut Machine, catch: CatchNode, value: Value) {
    m.give(if catch.residual { Value::ok(value) } else { value });
}

/// Try the arms of `node` from `start` on `value`: the first whose pattern matches
/// and whose guard holds runs, with its bindings in a new scope.
fn select(
    m: &mut Machine,
    node: NodeId,
    env: Env,
    value: Value,
    start: usize,
) -> Result<(), Diagnostic> {
    let code = Rc::clone(&m.code);
    let p = pattern_node(&code, node)?;
    for (i, arm) in p.arms.iter().enumerate().skip(start) {
        let mut bindings = Vec::new();
        if !match_pattern(&arm.pattern, &value, &mut bindings) {
            continue;
        }
        let scope = if bindings.is_empty() { env } else { Some(m.heap.alloc(env, bindings)) };
        if let Some(guard) = arm.guard {
            let g = Guarded { node, env, arm: i, value, scope };
            m.push(Frame::Pattern(PatternFrame::Guard(Box::new(g))));
            m.eval_next(guard, scope, false);
        } else {
            run_arm(m, p, arm, scope);
        }
        return Ok(());
    }
    match p.catch {
        // An occurrence no arm takes stays in the outcome, or fails outward.
        Some(c) if c.residual => {
            m.give(Value::err(value));
            Ok(())
        }
        Some(_) => {
            m.fail(value);
            Ok(())
        }
        None => Err(defect(
            codes::NON_EXHAUSTIVE,
            format!("Defect: no match arm covers {}", format_value(&value)),
            Some(code.span(node)),
        )),
    }
}

/// Run `arm`'s body in `scope`: in tail position, except in a partial `catch`, whose
/// arm values are wrapped in `Ok`. A failure in a recovery arm goes outward (§8.4).
fn run_arm(m: &mut Machine, p: &PatternNode, arm: &Arm, scope: Env) {
    if p.catch.is_some_and(|c| c.residual) {
        m.push(Frame::Pattern(PatternFrame::Recovered));
    }
    m.eval_next(arm.body, scope, false);
}

/// Report the scopes and values `frame` keeps alive.
pub(crate) fn trace_frame(frame: &PatternFrame, tracer: &mut Tracer) {
    match frame {
        PatternFrame::Scrutinee { env, .. } => tracer.env(*env),
        PatternFrame::Guard(g) => {
            tracer.env(g.env);
            tracer.env(g.scope);
            tracer.value(&g.value);
        }
        PatternFrame::Recovered => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(p: Pat) -> Pat {
        Pat::Ctor { family: Some(Family::Result), tag: "Ok".into(), args: Box::new([p]) }
    }

    fn names(out: &[Binding]) -> Vec<String> {
        let mut n: Vec<String> =
            out.iter().map(|b| format!("{}={}", b.name, format_value(&b.value))).collect();
        n.sort();
        n
    }

    #[test]
    fn or_alternatives_backtrack_and_keep_only_the_winning_bindings() {
        // (Ok(x), 1) | (x, _) against (Ok(5), 2): the first alternative binds x, then fails.
        let first = Pat::Tuple(Box::new([ok(Pat::Bind("x".into())), Pat::Lit(Value::int(1))]));
        let second = Pat::Tuple(Box::new([Pat::Bind("x".into()), Pat::Wild]));
        let p = Pat::Alias(Box::new(Pat::Or(Box::new([first, second]))), "t".into());
        let v = Value::tuple(vec![Value::ok(Value::int(5)), Value::int(2)]);
        let mut out = Vec::new();
        assert!(match_pattern(&p, &v, &mut out));
        assert_eq!(names(&out), ["t=(Ok(5), 2)", "x=Ok(5)"]);
    }

    #[test]
    fn a_failed_match_leaves_the_bindings_as_they_were() {
        let p = Pat::Tuple(Box::new([Pat::Bind("a".into()), Pat::Lit(Value::Bool(true))]));
        let v = Value::tuple(vec![Value::int(1), Value::Bool(false)]);
        let mut out = vec![binding(&"z".into(), &Value::Unit)];
        assert!(!match_pattern(&p, &v, &mut out));
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn families_tags_and_unit_must_agree() {
        let none =
            Pat::Ctor { family: Some(Family::Option), tag: "None".into(), args: Box::new([]) };
        assert!(match_pattern(&none, &Value::none(), &mut Vec::new()));
        let err_none =
            Pat::Ctor { family: Some(Family::Error), tag: "None".into(), args: Box::new([]) };
        assert!(!match_pattern(&err_none, &Value::none(), &mut Vec::new()));
        assert!(match_pattern(&Pat::Tuple(Box::new([])), &Value::Unit, &mut Vec::new()));
        assert!(!match_pattern(&Pat::Tuple(Box::new([])), &Value::int(0), &mut Vec::new()));
    }

    #[test]
    fn deep_values_match_without_native_recursion() {
        let mut v = Value::int(0);
        for _ in 0..200_000 {
            v = Value::ok(v);
        }
        let mut out = Vec::new();
        assert!(match_pattern(&ok(Pat::Bind("inner".into())), &v, &mut out));
        assert!(match_pattern(&Pat::Bind("all".into()), &v, &mut out));
    }
}
