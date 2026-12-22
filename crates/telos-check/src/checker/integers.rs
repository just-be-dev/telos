//! Integer types (spec §2.3.9): the type of a literal, arithmetic on fixed-width
//! types, and the functions called through a type's name.

use telos_core::Span;
use telos_ir::{FixedInt, FixedOp};
use telos_syntax::ast::{Arg, BinaryOp, Expr, ExprKind, IntLiteral, Pattern};

use super::coverage::format_pattern;
use super::{Checker, OpSig};
use crate::codes;
use crate::types::{Store, Ty};

/// Whether `e` is built only from integer literals, so that as an operand or an
/// argument it takes its type from the others.
pub(super) fn literal_only(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_) => true,
        ExprKind::Negate(x) => literal_only(x),
        ExprKind::Binary { op, left, right, .. } => {
            arithmetic(*op) && literal_only(left) && literal_only(right)
        }
        _ => false,
    }
}

const fn arithmetic(op: BinaryOp) -> bool {
    matches!(op, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem)
}

/// The integer type named `name`: `None` inside for `Int` and its alias.
fn integer_type(name: &str) -> Option<Option<FixedInt>> {
    if matches!(name, "Int" | "BigInt") { Some(None) } else { FixedInt::named(name).map(Some) }
}

/// Whether `t` mentions a fixed-width type, looking through other types' arguments.
fn mentions_fixed(store: &Store, t: &Ty) -> bool {
    match store.prune(t) {
        Ty::Fixed(_) => true,
        Ty::Option(t) | Ty::List(t) | Ty::Result(t, _) | Ty::Full(t, _) => {
            mentions_fixed(store, &t)
        }
        Ty::Tuple(items) | Ty::Union(_, items) => items.iter().any(|t| mentions_fixed(store, t)),
        Ty::Record(fields, _) => fields.values().any(|t| mentions_fixed(store, t)),
        _ => false,
    }
}

impl Checker<'_> {
    /// `t` as an expected type that exists only to type integer literals: `None` when
    /// it holds no fixed-width type, so that it changes nothing else.
    pub(super) fn literal_context(&self, t: &Ty) -> Option<Ty> {
        mentions_fixed(&self.store, t).then(|| self.store.prune(t))
    }

    /// The expected type of a literal argument: its parameter's, or for a generic
    /// parameter the one the call's own expected type gives (`Some(5)` as `UInt8?`).
    pub(super) fn literal_argument(&self, param: &Ty, ret: &Ty, hint: Option<&Ty>) -> Option<Ty> {
        if !matches!(self.store.prune(param), Ty::Var(_)) {
            return self.literal_context(param);
        }
        let mut wanted = self.store.prune(hint?);
        loop {
            let mut trial = self.store.clone();
            if trial.unify(ret, &wanted).is_ok()
                && let t @ Ty::Fixed(_) = trial.prune(param)
            {
                return Some(t);
            }
            // The call may be the payload of a completed value.
            wanted = match wanted {
                Ty::Option(t) | Ty::Result(t, _) | Ty::Full(t, _) => self.store.prune(&t),
                _ => return None,
            };
        }
    }

    /// The expected type of a machine clause's body (§6.5): the next state, paired with
    /// the reply when the operation has one.
    pub(super) fn transition_context(&self, op: &OpSig, state: &Ty) -> Option<Ty> {
        let reply = self.payload(&op.answer);
        if matches!(reply, Ty::Unit) {
            return self.literal_context(state);
        }
        self.literal_context(&Ty::tuple(vec![state.clone(), reply]))
    }

    /// The payload type an expression in a position of type `t` can have: a completion
    /// (§8.3) adds the layers around it.
    pub(super) fn payload(&self, t: &Ty) -> Ty {
        let mut t = self.store.prune(t);
        while let Ty::Option(inner) | Ty::Result(inner, _) | Ty::Full(inner, _) = t {
            t = self.store.prune(&inner);
        }
        t
    }

    fn expected_fixed(&self, hint: Option<&Ty>) -> Option<FixedInt> {
        match self.payload(hint?) {
            Ty::Fixed(t) => Some(t),
            _ => None,
        }
    }

    /// An integer literal: of the expected integer type, otherwise an `Int`.
    pub(super) fn int_literal(&mut self, n: &IntLiteral, hint: Option<&Ty>, at: Span) -> Ty {
        let Some(t) = self.expected_fixed(hint) else { return Ty::Int };
        if !t.holds_literal(n) {
            let message =
                format!("{n} does not fit {t}, which holds {} to {} (§2.3.9)", t.min(), t.max());
            self.error(codes::TYPE_MISMATCH, message, at);
        }
        Ty::Fixed(t)
    }

    /// Prefix `-`. Directly before a literal it belongs to the literal.
    pub(super) fn negate(&mut self, x: &Expr, hint: Option<Ty>, e: &Expr) -> Ty {
        if let ExprKind::Int(n) = &x.kind {
            return self.int_literal(&n.negated(), hint.as_ref(), e.span);
        }
        self.context = self.expected_fixed(hint.as_ref()).map(Ty::Fixed);
        let t = self.expr(x);
        let num = match self.store.prune(&t) {
            Ty::Float => Ty::Float,
            Ty::Fixed(t) if t.signed() => Ty::Fixed(t),
            Ty::Fixed(t) => {
                let message = format!("{t} is unsigned; prefix - needs a signed type (§2.3.9)");
                self.error(codes::TYPE_MISMATCH, message, e.anchor());
                return Ty::Fixed(t);
            }
            _ => Ty::Int,
        };
        self.flow(codes::TYPE_MISMATCH, e.anchor(), "Negation", &t, &num);
        self.record_width(e.anchor(), &num);
        num
    }

    /// The operands of an arithmetic operator or an ordering comparison. One built only
    /// from literals has the expected type, or that of the other operand.
    pub(super) fn operands(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        hint: Option<&Ty>,
    ) -> (Ty, Ty) {
        let expected = if arithmetic(op) { self.expected_fixed(hint) } else { None };
        if let Some(t) = expected {
            self.context = Some(Ty::Fixed(t));
            let l = self.expr(left);
            self.context = Some(Ty::Fixed(t));
            return (l, self.expr(right));
        }
        let fixed = |c: &Self, t: &Ty| Some(c.store.prune(t)).filter(|t| matches!(t, Ty::Fixed(_)));
        if literal_only(left) && !literal_only(right) {
            let r = self.expr(right);
            self.context = fixed(self, &r);
            return (self.expr(left), r);
        }
        let l = self.expr(left);
        if literal_only(right) {
            self.context = fixed(self, &l);
        }
        (l, self.expr(right))
    }

    /// The numeric type of an operator on `l` and `r`: `Float`, an integer type, or
    /// `Int` when neither operand decides. The caller checks both against it.
    pub(super) fn numeric(&mut self, op: BinaryOp, l: &Ty, r: &Ty, hint: Option<&Ty>) -> Ty {
        let (l, r) = (self.store.prune(l), self.store.prune(r));
        if op != BinaryOp::Rem && (matches!(l, Ty::Float) || matches!(r, Ty::Float)) {
            return Ty::Float;
        }
        match (l, r) {
            (t @ (Ty::Fixed(_) | Ty::Int), _) | (_, t @ (Ty::Fixed(_) | Ty::Int)) => t,
            _ if arithmetic(op) => self.expected_fixed(hint).map_or(Ty::Int, Ty::Fixed),
            _ => Ty::Int,
        }
    }

    /// Tell the runtime that the operator or integer pattern at `at` works on `t`.
    pub(super) fn record_width(&mut self, at: Span, t: &Ty) {
        let Ty::Fixed(t) = t else { return };
        self.widths.insert(at, *t);
    }

    /// The type of an integer pattern against `ty`: its bounds must fit.
    pub(super) fn int_pattern(
        &mut self,
        p: &Pattern,
        bounds: &[&IntLiteral],
        ty: &Ty,
    ) -> Option<Ty> {
        let Ty::Fixed(t) = self.store.prune(ty) else { return Some(Ty::Int) };
        if let Some(n) = bounds.iter().find(|n| !t.holds_literal(n)) {
            let message = format!(
                "Pattern {} cannot match: {n} does not fit {t}, which holds {} to {} (§2.3.9)",
                format_pattern(p),
                t.min(),
                t.max()
            );
            self.error(codes::PATTERN, message, p.span);
            return None;
        }
        self.record_width(p.span, &Ty::Fixed(t));
        Some(Ty::Fixed(t))
    }

    // --- functions --------------------------------------------------------------------------------

    /// The integer type `object` names, if it is one: `UInt8` of `UInt8.from`.
    fn integer_owner(&self, object: &Expr) -> Option<Option<FixedInt>> {
        match &object.kind {
            ExprKind::Var(n) if self.is_prelude(n) => integer_type(n),
            _ => None,
        }
    }

    /// `T.name` on an integer type, other than a direct call of a conversion.
    pub(super) fn integer_member(&mut self, object: &Expr, name: &str, at: Span) -> Option<Ty> {
        let owner = self.integer_owner(object)?;
        let op = FixedOp::named(name);
        if op.is_some_and(|op| op == FixedOp::From || (owner.is_some() && op.converts())) {
            let owner = owner.map_or("Int", FixedInt::name);
            let message = format!(
                "{owner}.{name} must be called directly, where its argument's type is known; write fn(x: T) {{ {owner}.{name}(x) }}"
            );
            self.error(codes::NOT_CALLABLE, message, at);
            return Some(Ty::Unknown);
        }
        let Some(t) = owner else {
            let message = format!(
                "Int has no function {name}; it has Int.from(x). The fixed-width types have the others (§2.3.9)"
            );
            self.error(codes::UNKNOWN_NAME, message, at);
            return Some(Ty::Unknown);
        };
        let ty = Ty::Fixed(t);
        if matches!(name, "min_value" | "max_value") {
            return Some(ty);
        }
        let Some(op) = op else {
            self.error(codes::UNKNOWN_NAME, format!("{t} has no function {name}"), at);
            return Some(Ty::Unknown);
        };
        let params = match op {
            FixedOp::BitNot => vec![ty.clone()],
            FixedOp::ShiftLeft | FixedOp::ShiftRight => vec![ty.clone(), Ty::Int],
            _ => vec![ty.clone(), ty.clone()],
        };
        let result = if op.optional() { Ty::option(ty) } else { ty };
        Some(self.store.pure_fn(params, result))
    }

    /// `T.from(x)`, `T.checked_from(x)` or `T.wrapping_from(x)`.
    pub(super) fn conversion(&mut self, callee: &Expr, args: &[Arg], at: Span) -> Option<Ty> {
        let ExprKind::Member { object, name } = &callee.kind else { return None };
        let op = FixedOp::named(&name.name).filter(|op| op.converts())?;
        let owner = self.integer_owner(object)?;
        if owner.is_none() && op != FixedOp::From {
            return None;
        }
        let target = owner.map_or(Ty::Int, Ty::Fixed);
        let what = format!("{}.{}", self.fmt(&target), name.name);
        let [Arg::Expr(x)] = args else {
            self.error(codes::ARITY, format!("{what} takes one argument"), at);
            return Some(Ty::Unknown);
        };
        let t = self.expr(x);
        let result = if op.optional() { Ty::option(target) } else { target };
        let source = match self.store.prune(&t) {
            t @ (Ty::Never | Ty::Unknown) => return Some(t),
            Ty::Int => None,
            Ty::Fixed(t) => Some(t),
            Ty::Var(_) => {
                let message = format!(
                    "{what} needs an argument whose integer type is known here; annotate it (§2.3.9)"
                );
                self.error(codes::TYPE_MISMATCH, message, x.anchor());
                return Some(result);
            }
            other => {
                let message = format!("{what} converts integers, got {}", self.fmt(&other));
                self.error(codes::TYPE_MISMATCH, message, x.anchor());
                return Some(result);
            }
        };
        let fits = match (owner, source) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(t), Some(s)) => t.contains(s),
        };
        if op == FixedOp::From && !fits {
            let (t, s) = (self.fmt(&result), source.map_or("Int", FixedInt::name));
            let message = if literal_only(x) {
                format!(
                    "{t}.from takes an {s}, which may not fit; annotate the literal's type instead: let x: {t} = ... (§2.3.9)"
                )
            } else {
                format!(
                    "{t} does not hold every {s}; use {t}.checked_from or {t}.wrapping_from (§2.3.9)"
                )
            };
            self.error(codes::TYPE_MISMATCH, message, x.anchor());
        }
        Some(result)
    }
}
