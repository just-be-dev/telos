//! Pattern typing and binders (§2.3).

use std::collections::{BTreeSet, HashMap};

use telos_core::Span;
use telos_syntax::ast::{Literal, Pattern, PatternKind};

use super::coverage::{self, Constructors, CoverageResult, format_pattern};
use super::{Checker, CtorInfo, CtorKind, Ctors, find_ctor};
use crate::codes;
use crate::types::Ty;

impl Checker<'_> {
    /// Type a pattern against `ty` and bind its names in the current frame. False if
    /// it cannot match.
    pub(super) fn pattern(&mut self, p: &Pattern, ty: &Ty) -> bool {
        let mark = self.store.assumptions();
        let ok = self.pattern_refining(p, ty);
        self.store.forget(mark);
        ok
    }

    /// [`Self::pattern`], keeping the local equations a request pattern makes: a
    /// `match` arm on `Effect<F, A>` with a rigid `A` checks its body knowing `A` is the
    /// matched operation's answer (spec §5.9.1, "indexed matching"). The caller drops
    /// them with [`crate::types::Store::forget`].
    pub(super) fn pattern_refining(&mut self, p: &Pattern, ty: &Ty) -> bool {
        let mut bound = Vec::new();
        let ok = self.pattern_into(p, ty, &mut bound);
        for (name, t) in bound {
            self.scope.define(&name, t, false);
        }
        ok
    }

    /// A request pattern `Effect.Op(args)` against `ty`, which must be
    /// `Effect<F, A>`. Matching inspects the description; it performs nothing.
    fn request_pattern(
        &mut self,
        p: &Pattern,
        (effect, op, args): (&str, &str, &[Pattern]),
        alias: Option<&str>,
        ty: &Ty,
        bound: &mut Vec<(String, Ty)>,
    ) -> bool {
        let Some((sig, keys)) =
            self.description_args(effect, p.span).map(|(e, keys)| (e.op(op).cloned(), keys))
        else {
            let message = format!("Unknown effect {effect} in a request pattern");
            self.error(codes::PATTERN, message, p.span);
            return false;
        };
        let Some(sig) = sig else {
            let message = format!("{effect} has no operation {op}");
            self.error(codes::PATTERN, message, p.span);
            return false;
        };
        if sig.params.len() != args.len() {
            let message = format!(
                "{effect}.{op} has {} argument(s) but the pattern gives {}",
                sig.params.len(),
                args.len()
            );
            self.error(codes::PATTERN, message, p.span);
            return false;
        }
        match self.store.prune(ty) {
            Ty::Packed(f) => {
                if !self.unify(
                    codes::PATTERN,
                    p.span,
                    "Request pattern",
                    &f,
                    &Ty::Interface(effect.to_owned(), keys),
                ) {
                    return false;
                }
                if let Some(name) = alias {
                    bound.push((name.to_owned(), Ty::Request(f, Box::new(sig.answer.clone()))));
                }
            }
            Ty::Request(e, answer) if matches!(self.store.prune(&e), Ty::Interface(n, _) if n == effect) =>
            {
                if !self.unify(
                    codes::PATTERN,
                    p.span,
                    "Request pattern",
                    &e,
                    &Ty::Interface(effect.to_owned(), keys),
                ) {
                    return false;
                }
                if let Some(v) = self.store.rigid_of(&answer) {
                    // Indexed matching: only an arm's own request refines `A`; an
                    // or-pattern could name operations with different answers.
                    if self.in_alternatives == 0 {
                        self.store.assume(v, sig.answer.clone());
                    }
                } else if !matches!(self.store.prune(&answer), Ty::Var(_)) {
                    // A fixed answer: the case is possible when some instantiation of
                    // the type parameters in scope gives the operation that answer
                    // (`get -> T` against `Int` in `fn f<T>`), and the arm is checked
                    // under those equations (`T = Int`).
                    let mark = self.store.assumptions();
                    let refined = self.store.refine(&answer, &sig.answer);
                    if self.in_alternatives > 0 || refined.is_err() {
                        self.store.forget(mark);
                    }
                    let context = format!("Pattern {} can never match", format_pattern(p));
                    if !self.check(codes::PATTERN, p.span, &context, refined) {
                        return false;
                    }
                }
            }
            _ => {
                let answer = self.store.fresh();
                if !self.expect(
                    p,
                    ty,
                    &Ty::Request(
                        Box::new(Ty::Interface(effect.to_owned(), keys)),
                        Box::new(answer),
                    ),
                ) {
                    return false;
                }
            }
        }
        let mut ok = true;
        for (a, f) in args.iter().zip(&sig.params) {
            ok &= self.pattern_into(a, f, bound);
        }
        ok
    }

    fn expect(&mut self, p: &Pattern, ty: &Ty, t: &Ty) -> bool {
        let context = format!("Pattern {} cannot match", format_pattern(p));
        self.unify(codes::PATTERN, p.span, &context, ty, t)
    }

    pub(super) fn pattern_into(
        &mut self,
        p: &Pattern,
        ty: &Ty,
        bound: &mut Vec<(String, Ty)>,
    ) -> bool {
        match &p.kind {
            PatternKind::Wild => true,
            PatternKind::Bind(name) => {
                bound.push((name.name.clone(), ty.clone()));
                true
            }
            PatternKind::Lit(lit) => {
                let t = match lit {
                    Literal::Int(n) => match self.int_pattern(p, &[n], ty) {
                        Some(t) => t,
                        None => return false,
                    },
                    Literal::Str(_) => Ty::Str,
                    Literal::Bool(_) => Ty::Bool,
                };
                self.expect(p, ty, &t)
            }
            PatternKind::Range { start, end } => {
                let t = self.int_pattern(p, &[start, end], ty);
                if start > end {
                    let message = format!(
                        "The range pattern {start}..{end} matches nothing: its start is above its end"
                    );
                    self.error(codes::PATTERN, message, p.span);
                }
                // Failing the pattern skips coverage, which would also call it unreachable.
                t.is_some_and(|t| self.expect(p, ty, &t)) && start <= end
            }
            PatternKind::Tuple(items) => {
                let fresh: Vec<Ty> = items.iter().map(|_| self.store.fresh()).collect();
                if !self.expect(p, ty, &Ty::tuple(fresh.clone())) {
                    return false;
                }
                let mut ok = true;
                for (item, t) in items.iter().zip(&fresh) {
                    ok &= self.pattern_into(item, t, bound);
                }
                ok
            }
            PatternKind::Alias { pattern, name, .. } => {
                if let PatternKind::Request { effect, op, args } = &pattern.kind
                    && matches!(self.store.prune(ty), Ty::Packed(_))
                {
                    return self.request_pattern(
                        pattern,
                        (&effect.name, &op.name, args),
                        Some(&name.name),
                        ty,
                        bound,
                    );
                }
                let ok = self.pattern_into(pattern, ty, bound);
                // An alias of error constructors binds just those errors (§8.5).
                let narrowed = match (self.store.prune(ty), self.error_names(pattern)) {
                    (Ty::Error(_), Some(names)) => {
                        let row = self.store.open_row();
                        let _ = self.store.add_to_row(row, &names);
                        Ty::Error(row)
                    }
                    _ => ty.clone(),
                };
                bound.push((name.name.clone(), narrowed));
                ok
            }
            PatternKind::Request { effect, op, args } => {
                self.request_pattern(p, (&effect.name, &op.name, args), None, ty, bound)
            }
            PatternKind::Or(alts) => {
                let mut sets = Vec::new();
                let mut ok = true;
                self.in_alternatives += 1;
                for alt in alts {
                    let mut own = Vec::new();
                    ok &= self.pattern_into(alt, ty, &mut own);
                    sets.push(own);
                }
                self.in_alternatives -= 1;
                let mut sets = sets.into_iter();
                let first = sets.next().unwrap_or_default();
                let others: Vec<Vec<(String, Ty)>> = sets.collect();
                for (name, t) in &first {
                    for other in &others {
                        if let Some((_, u)) = other.iter().find(|(n, _)| n == name) {
                            let context =
                                format!("{name} in the alternatives of {}", format_pattern(p));
                            self.unify(codes::PATTERN, p.span, &context, t, u);
                        }
                    }
                }
                bound.extend(first);
                ok
            }
            PatternKind::Record { fields, rest } => {
                self.record_pattern(p, fields, rest.as_ref(), ty, bound)
            }
            PatternKind::Ctor { name, args } => {
                if p.span.start < name.span.start
                    && matches!(self.store.prune(ty), Ty::Var(_) | Ty::Unknown)
                {
                    self.error(
                        codes::PATTERN,
                        "A dotted pattern needs a known subject type",
                        p.span,
                    );
                    return false;
                }
                let union = matches!(
                    find_ctor(&self.ctors, &name.name),
                    Some(s) if matches!(s.kind, CtorKind::Union { .. })
                );
                if union {
                    let Some(fields) = self.union_pattern_fields(p, &name.name, ty) else {
                        return false;
                    };
                    if fields.len() != args.len() {
                        let message = format!(
                            "{} has {} field(s) but the pattern gives {}",
                            name.name,
                            fields.len(),
                            args.len()
                        );
                        self.error(codes::PATTERN, message, p.span);
                        return false;
                    }
                    let mut ok = true;
                    for (a, f) in args.iter().zip(&fields) {
                        ok &= self.pattern_into(a, f, bound);
                    }
                    return ok;
                }
                let Some(sig) = find_ctor(&self.ctors, &name.name).cloned() else {
                    let message = format!("Unknown constructor {} in a pattern", name.name);
                    self.error(codes::PATTERN, message, p.span);
                    return false;
                };
                if sig.info.arity != args.len() {
                    let message = format!(
                        "{} has {} field(s) but the pattern gives {}",
                        name.name,
                        sig.info.arity,
                        args.len()
                    );
                    self.error(codes::PATTERN, message, p.span);
                    return false;
                }
                let (fields, result) = self.make_ctor(&sig.kind);
                if let CtorKind::Error(error) = &sig.kind {
                    if let Ty::Error(row) = self.store.prune(ty) {
                        let names = BTreeSet::from([error.clone()]);
                        let r = self.store.add_to_row(row, &names);
                        let context = format!("Pattern {} can never match", name.name);
                        if !self.check(codes::PATTERN, p.span, &context, r) {
                            return false;
                        }
                    } else if !self.expect(p, ty, &result) {
                        return false;
                    }
                } else if !self.expect(p, ty, &result) {
                    return false;
                }
                let mut ok = true;
                for (a, f) in args.iter().zip(&fields) {
                    ok &= self.pattern_into(a, f, bound);
                }
                ok
            }
        }
    }

    /// The errors a pattern of error constructors can match; `None` when it can match
    /// other values too (a binder, a wildcard).
    pub(super) fn error_names(&self, p: &Pattern) -> Option<BTreeSet<String>> {
        match &p.kind {
            PatternKind::Ctor { name, .. } => match find_ctor(&self.ctors, &name.name) {
                Some(s) if matches!(s.kind, CtorKind::Error(_)) => {
                    Some(BTreeSet::from([name.name.clone()]))
                }
                _ => None,
            },
            PatternKind::Alias { pattern, .. } => self.error_names(pattern),
            PatternKind::Or(alts) => {
                let mut out = BTreeSet::new();
                for alt in alts {
                    out.extend(self.error_names(alt)?);
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// Fresh field types and the matched type of a constructor.
    fn make_ctor(&mut self, kind: &CtorKind) -> (Vec<Ty>, Ty) {
        match kind {
            CtorKind::Ok => {
                let ok = self.store.fresh();
                let row = self.store.open_row();
                (vec![ok.clone()], Ty::result(ok, row))
            }
            CtorKind::Err => {
                let row = self.store.open_row();
                let ok = self.store.fresh();
                (vec![Ty::Error(row)], Ty::result(ok, row))
            }
            CtorKind::Some => {
                let item = self.store.fresh();
                (vec![item.clone()], Ty::option(item))
            }
            CtorKind::None => (Vec::new(), Ty::option(self.store.fresh())),
            CtorKind::Error(name) => {
                let fields = self.errors.get(name).cloned().unwrap_or_default();
                (fields, Ty::Error(self.store.row([name.clone()], false)))
            }
            CtorKind::State { fields, state } => (fields.clone(), state.clone()),
            CtorKind::Union { owner, name } => {
                self.instantiate_ctor(owner, name).unwrap_or((Vec::new(), Ty::Unknown))
            }
            CtorKind::Request { effect, op } => {
                let (params, keys) = self
                    .effect_sig(effect)
                    .and_then(|(sig, keys)| Some((sig.op(op)?.params.clone(), keys)))
                    .unwrap_or_default();
                (
                    params,
                    Ty::Request(
                        Box::new(Ty::Interface(effect.clone(), keys)),
                        Box::new(self.store.fresh()),
                    ),
                )
            }
        }
    }

    /// Each name is bound at most once per arm or clause, and the alternatives of an
    /// or-pattern bind the same names.
    pub(super) fn check_binders(&mut self, patterns: &[Pattern], span: Span) -> bool {
        self.check_binders_as(codes::PATTERN, patterns, span)
    }

    /// [`Self::check_binders`], reported with `code` (machine clauses report `machine`).
    pub(super) fn check_binders_as(
        &mut self,
        code: telos_core::Code,
        patterns: &[Pattern],
        span: Span,
    ) -> bool {
        let mut names = Vec::new();
        for p in patterns {
            match binders(p) {
                Ok(mut found) => names.append(&mut found),
                Err(reason) => {
                    self.error(code, reason, span);
                    return false;
                }
            }
        }
        match reject_duplicates(&names) {
            Ok(()) => true,
            Err(reason) => {
                self.error(code, reason, span);
                false
            }
        }
    }

    /// The coverage families of the constructors.
    pub(super) fn ctor_infos(&self, ctors: &Ctors) -> Constructors {
        ctors.iter().map(|(n, s)| (n.clone(), s.info.clone())).collect()
    }

    /// The error rows of `columns` before their patterns are typed, each with whether
    /// its members are known then: declared, or produced by the matched expression.
    /// A row whose errors only the patterns name is the open row of a generic value.
    pub(super) fn known_rows(&self, columns: &[Ty]) -> Vec<(usize, bool)> {
        let mut rows = Vec::new();
        for c in columns {
            self.collect_rows(c, &mut rows);
        }
        rows.into_iter()
            .map(|r| (r, self.store.row_fixed(r) || !self.store.row_names(r).is_empty()))
            .collect()
    }

    /// Reachability and exhaustiveness of the rows of a `match`, a handler clause set
    /// or an irrefutable pattern over `columns` (spec §2.3.4). Operations in
    /// `impossible` are left out of coverage (§5.9.1).
    ///
    /// An inferred error set is not closed: a generic scrutinee may carry errors no
    /// pattern names (spec §2.3.4, "a generic match must also account for any unknown
    /// tail"). When the rows are exhaustive only if the set holds exactly the errors
    /// they name, the set is closed to those errors, so a caller passing another error
    /// is rejected; otherwise the rows need a catch-all.
    ///
    /// A case of a result that has no values, `Ok(_)` of `Result<Never, E>` or `Err(_)`
    /// of `Result<A, Never>`, needs no row (§8.4).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exhaustiveness(
        &mut self,
        rows: &[Vec<&Pattern>],
        guarded: &[bool],
        columns: &[Ty],
        span: Span,
        known: &[(usize, bool)],
        literals_complete: bool,
        impossible: &[String],
    ) -> Result<CoverageResult, String> {
        let empty = self.empty_cases(rows, columns);
        let result =
            self.covers(rows, guarded, columns, span, known, literals_complete, impossible)?;
        if result.missing.is_none() || empty.is_empty() {
            return Ok(result);
        }
        let impossible = [impossible, &empty].concat();
        let missing = self
            .covers(rows, guarded, columns, span, known, literals_complete, &impossible)?
            .missing;
        Ok(CoverageResult { missing, ..result })
    }

    /// The cases of a result no pattern names, `Ok` or `Err`, that have no values in any
    /// result the patterns take apart.
    fn empty_cases(&self, rows: &[Vec<&Pattern>], columns: &[Ty]) -> Vec<String> {
        // Whether every result seen has no value in its `Ok`, and in its `Err`.
        fn visit(store: &crate::types::Store, p: &Pattern, t: &Ty, empty: &mut [bool; 2]) {
            match (&p.kind, store.prune(t)) {
                (PatternKind::Alias { pattern, .. }, t) => visit(store, pattern, &t, empty),
                (PatternKind::Or(ps), t) => ps.iter().for_each(|p| visit(store, p, &t, empty)),
                (PatternKind::Tuple(ps), Ty::Tuple(ts)) => {
                    ps.iter().zip(&ts).for_each(|(p, t)| visit(store, p, t, empty));
                }
                (PatternKind::Ctor { args, .. }, Ty::Option(t)) => {
                    args.iter().for_each(|p| visit(store, p, &t, empty));
                }
                (PatternKind::Ctor { name, args }, Ty::Result(ok, row)) => {
                    empty[0] &= matches!(store.prune(&ok), Ty::Never);
                    empty[1] &= store.row_fixed(row) && store.row_names(row).is_empty();
                    if name.name == "Ok" {
                        args.iter().for_each(|p| visit(store, p, &ok, empty));
                    }
                }
                // A result inside another type: its cases are not known here.
                _ if p.names("Ok") || p.names("Err") => *empty = [false, false],
                _ => {}
            }
        }
        let named = |n: &str| rows.iter().flatten().any(|p| p.names(n));
        let named = [named("Ok"), named("Err")];
        if named[0] == named[1] {
            return Vec::new();
        }
        let mut empty = [true, true];
        for row in rows {
            row.iter().zip(columns).for_each(|(p, t)| visit(&self.store, p, t, &mut empty));
        }
        let case = usize::from(named[0]);
        empty[case].then(|| ["Ok", "Err"][case].to_owned()).into_iter().collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn covers(
        &mut self,
        rows: &[Vec<&Pattern>],
        guarded: &[bool],
        columns: &[Ty],
        span: Span,
        known: &[(usize, bool)],
        literals_complete: bool,
        impossible: &[String],
    ) -> Result<CoverageResult, String> {
        let all: Vec<&Pattern> = rows.iter().flatten().copied().collect();
        let mut ctors = self.base_ctors(columns);
        if !impossible.is_empty() {
            ctors.retain(|(name, _)| !impossible.contains(name));
        }
        let Some(row) = self.named_error_row(columns, &all, span) else {
            return coverage::analyze(rows, guarded, &ctors, &self.widths, literals_complete);
        };
        let mut closed = ctors.clone();
        self.close_errors(&mut closed, row);
        let result = coverage::analyze(rows, guarded, &closed, &self.widths, literals_complete)?;
        if self.store.row_fixed(row) {
            return Ok(result);
        }
        let open = coverage::analyze_open(rows, guarded, &ctors, &self.widths, literals_complete)?;
        if result.missing.is_none() && open.missing.is_some() {
            // Exhaustive only over the errors written or already known: no other
            // error may reach this match.
            self.store.fix_row(row);
        }
        let known = known.iter().any(|(r, k)| *k && self.store.find_row(*r) == row);
        // Reachability over a row only the patterns filled assumes nothing about it.
        let unreachable = if known { result.unreachable } else { open.unreachable };
        Ok(CoverageResult { unreachable, missing: result.missing })
    }

    /// Every constructor with its coverage family, unions specialized to `columns`.
    pub(super) fn base_ctors(&mut self, columns: &[Ty]) -> Constructors {
        let mut out = self.ctor_infos(&self.ctors.clone());
        self.union_families(columns, &mut out);
        out
    }

    /// The one error row the patterns name errors of, or `None` when they name none
    /// or name errors of several rows (then reported as not checked).
    fn named_error_row(
        &mut self,
        columns: &[Ty],
        patterns: &[&Pattern],
        span: Span,
    ) -> Option<usize> {
        if !patterns.iter().any(|p| self.names_error(p)) {
            return None;
        }
        let mut rows = Vec::new();
        for c in columns {
            self.collect_rows(c, &mut rows);
        }
        rows.sort_unstable();
        rows.dedup();
        let [row] = rows.as_slice() else {
            self.incomplete(
                "These patterns name errors from several error sets; whether every error is handled is not checked",
                span,
            );
            return None;
        };
        Some(*row)
    }

    /// Make the members of error row `row` one closed coverage family.
    fn close_errors(&self, out: &mut Constructors, row: usize) {
        let names: Vec<String> = self.store.row_names(row).iter().cloned().collect();
        let family = format!("errors {}", names.join(" | "));
        for (name, info) in out {
            if names.contains(name) && info.family == super::ERROR_FAMILY {
                *info = CtorInfo { family: family.clone(), arity: info.arity };
            }
        }
    }

    fn names_error(&self, p: &Pattern) -> bool {
        match &p.kind {
            PatternKind::Ctor { name, args } => {
                matches!(find_ctor(&self.ctors, &name.name), Some(s) if matches!(s.kind, CtorKind::Error(_)))
                    || args.iter().any(|a| self.names_error(a))
            }
            PatternKind::Tuple(items) | PatternKind::Or(items) => {
                items.iter().any(|a| self.names_error(a))
            }
            PatternKind::Alias { pattern, .. } => self.names_error(pattern),
            PatternKind::Record { fields, .. } => {
                fields.iter().filter_map(|f| f.pattern.as_ref()).any(|a| self.names_error(a))
            }
            _ => false,
        }
    }

    fn collect_rows(&self, t: &Ty, rows: &mut Vec<usize>) {
        match self.store.prune(t) {
            Ty::Result(ok, row) => {
                rows.push(self.store.find_row(row));
                self.collect_rows(&ok, rows);
            }
            Ty::Error(row) => rows.push(self.store.find_row(row)),
            Ty::Tuple(items) => items.iter().for_each(|i| self.collect_rows(i, rows)),
            Ty::Option(item) => self.collect_rows(&item, rows),
            _ => {}
        }
    }
}

/// The names a pattern binds, checking its or-alternatives agree.
fn binders(p: &Pattern) -> Result<Vec<String>, String> {
    Ok(match &p.kind {
        PatternKind::Wild | PatternKind::Lit(_) | PatternKind::Range { .. } => Vec::new(),
        PatternKind::Bind(name) => vec![name.name.clone()],
        PatternKind::Alias { pattern, name, .. } => {
            let mut out = binders(pattern)?;
            out.push(name.name.clone());
            out
        }
        PatternKind::Tuple(items)
        | PatternKind::Ctor { args: items, .. }
        | PatternKind::Request { args: items, .. } => {
            let mut out = Vec::new();
            for i in items {
                out.append(&mut binders(i)?);
            }
            out
        }
        PatternKind::Record { fields, rest } => {
            let mut out = Vec::new();
            for f in fields {
                match &f.pattern {
                    Some(p) => out.append(&mut binders(p)?),
                    None => out.push(f.name.name.clone()),
                }
            }
            if let Some(rest) = rest.as_ref().filter(|r| r.name != "_") {
                out.push(rest.name.clone());
            }
            out
        }
        PatternKind::Or(alts) => {
            let mut sets = Vec::new();
            for alt in alts {
                let names = binders(alt)?;
                reject_duplicates(&names)?;
                sets.push(names);
            }
            let key = |names: &[String]| {
                let mut sorted = names.to_vec();
                sorted.sort();
                sorted.join(", ")
            };
            let first = sets.first().cloned().unwrap_or_default();
            for names in sets.iter().skip(1) {
                if key(names) != key(&first) {
                    return Err(format!(
                        "The alternatives of a pattern must bind the same names: {{{}}} vs {{{}}}",
                        key(&first),
                        key(names)
                    ));
                }
            }
            first
        }
    })
}

fn reject_duplicates(names: &[String]) -> Result<(), String> {
    let mut seen = HashMap::new();
    for name in names {
        if seen.insert(name, ()).is_some() {
            return Err(format!("{name} is bound twice in one pattern; use a different name"));
        }
    }
    Ok(())
}
