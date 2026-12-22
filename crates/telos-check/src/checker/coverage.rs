//! Usefulness and exhaustiveness of pattern rows (§2.3.4, Maranget's algorithm): a port
//! of the coverage part of `src/patterns.ts`.

use std::fmt::Write as _;

use telos_syntax::ast::{
    FieldPattern, IntInterval, Literal, Pattern, PatternKind, split_intervals,
};

use telos_ir::{FixedInt, Widths};

use super::{CtorInfo, ERROR_FAMILY};

/// Constructors by name, in declaration order (the order missing cases are reported in).
pub(crate) type Constructors = Vec<(String, CtorInfo)>;

#[derive(Clone, Debug)]
struct Head {
    family: String,
    key: String,
    label: String,
    arity: usize,
    /// For an `Int` literal or range pattern, the integers it matches (spec §2.3.7).
    ints: Option<IntInterval>,
}

impl Head {
    /// The case of the integers `first..last` of the integer type `family`.
    fn ints(
        family: &str,
        first: &telos_syntax::ast::IntLiteral,
        last: &telos_syntax::ast::IntLiteral,
    ) -> Head {
        let label = if first == last { first.to_string() } else { format!("{first}..{last}") };
        Head {
            family: family.into(),
            key: label.clone(),
            label,
            arity: 0,
            ints: Some((first.clone(), last.clone())),
        }
    }
}

/// Whether a row headed by `row` matches every value of the case `c`. `Int` cases
/// compare as intervals, so a range covers the literals and smaller ranges inside it.
fn covers(row: &Head, c: &Head) -> bool {
    match (&row.ints, &c.ints) {
        (Some((a, b)), Some((x, y))) => a <= x && y <= b,
        _ => row.key == c.key,
    }
}

#[derive(Clone, Debug)]
enum Norm {
    Wild,
    Ctor(Head, Vec<Norm>),
    Or(Vec<Norm>),
}

#[derive(Clone, Copy)]
struct Mode {
    /// Treat open families (errors) as complete over the cases written.
    assume_open_complete: bool,
    /// Treat `Int` and `String` as complete over the literals written.
    assume_literals_complete: bool,
}

/// The coverage family of record patterns that test a field.
const RECORD_FAMILY: &str = "record";

fn wilds(n: usize) -> Vec<Norm> {
    vec![Norm::Wild; n]
}

fn is_infinite(family: &str) -> bool {
    family == "Int" || family == "String"
}

/// `JSON.stringify` of a string, for messages.
pub(crate) fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn literal_label(lit: &Literal) -> (String, &'static str) {
    match lit {
        Literal::Int(i) => (i.to_string(), "Int"),
        Literal::Str(s) => (quote(s), "String"),
        Literal::Bool(b) => (b.to_string(), "Bool"),
    }
}

/// The key a constructor or request pattern names in [`Constructors`]: `Ok`, or
/// `Directory.Find` for a request (spec §5.9.1), with its argument patterns.
pub(crate) fn ctor_key(p: &Pattern) -> (String, &[Pattern]) {
    match &p.kind {
        PatternKind::Ctor { name, args } => (name.name.clone(), args),
        PatternKind::Request { effect, op, args } => (format!("{}.{}", effect.name, op.name), args),
        _ => (String::new(), &[]),
    }
}

/// A pattern as written, for messages.
pub(crate) fn format_pattern(p: &Pattern) -> String {
    match &p.kind {
        PatternKind::Wild => "_".into(),
        PatternKind::Bind(name) => name.name.clone(),
        PatternKind::Lit(lit) => literal_label(lit).0,
        PatternKind::Range { start, end } => format!("{start}..{end}"),
        PatternKind::Alias { pattern, name, .. } => {
            let inner = format_pattern(pattern);
            if matches!(pattern.kind, PatternKind::Or(_)) {
                format!("({inner}) as {}", name.name)
            } else {
                format!("{inner} as {}", name.name)
            }
        }
        PatternKind::Or(alts) => alts.iter().map(format_pattern).collect::<Vec<_>>().join(" | "),
        PatternKind::Tuple(items) => {
            format!("({})", items.iter().map(format_pattern).collect::<Vec<_>>().join(", "))
        }
        PatternKind::Record { fields, rest } => {
            let mut parts: Vec<String> = fields
                .iter()
                .map(|f| match &f.pattern {
                    Some(p) => format!("{}: {}", f.name.name, format_pattern(p)),
                    None => f.name.name.clone(),
                })
                .collect();
            if let Some(rest) = rest {
                parts.push(format!("..{}", rest.name));
            }
            format!("{{ {} }}", parts.join(", "))
        }
        PatternKind::Request { effect, op, args } if args.is_empty() => {
            format!("{}.{}", effect.name, op.name)
        }
        PatternKind::Request { effect, op, args } => format!(
            "{}.{}({})",
            effect.name,
            op.name,
            args.iter().map(format_pattern).collect::<Vec<_>>().join(", ")
        ),
        PatternKind::Ctor { name, args } if args.is_empty() => name.name.clone(),
        PatternKind::Ctor { name, args } => {
            format!(
                "{}({})",
                name.name,
                args.iter().map(format_pattern).collect::<Vec<_>>().join(", ")
            )
        }
    }
}

/// The alternatives of a pattern with aliases removed, flattening nested or-patterns.
pub(crate) fn top_alternatives(p: &Pattern) -> Vec<&Pattern> {
    match &p.kind {
        PatternKind::Alias { pattern, .. } => top_alternatives(pattern),
        PatternKind::Or(alts) => alts.iter().flat_map(top_alternatives).collect(),
        _ => vec![p],
    }
}

struct Coverage<'a> {
    /// The fixed-width types of integer patterns, by pattern span.
    widths: &'a Widths,
    ctors: &'a Constructors,
}

impl Coverage<'_> {
    fn info(&self, name: &str) -> Option<&CtorInfo> {
        self.ctors.iter().find(|(n, _)| n == name).map(|(_, i)| i)
    }

    /// The type an integer pattern matches, as a coverage family.
    fn int_family(&self, p: &Pattern) -> &'static str {
        self.widths.get(&p.span).map_or("Int", |t| t.name())
    }

    fn normalize(&self, p: &Pattern) -> Norm {
        match &p.kind {
            PatternKind::Wild | PatternKind::Bind(_) => Norm::Wild,
            // Aliases do not change what a pattern matches.
            PatternKind::Alias { pattern, .. } => self.normalize(pattern),
            PatternKind::Or(alts) => Norm::Or(alts.iter().map(|a| self.normalize(a)).collect()),
            PatternKind::Lit(Literal::Int(n)) => {
                Norm::Ctor(Head::ints(self.int_family(p), n, n), Vec::new())
            }
            PatternKind::Range { start, end } => {
                Norm::Ctor(Head::ints(self.int_family(p), start, end), Vec::new())
            }
            PatternKind::Lit(lit) => {
                let (label, family) = literal_label(lit);
                let head =
                    Head { family: family.into(), key: label.clone(), label, arity: 0, ints: None };
                Norm::Ctor(head, Vec::new())
            }
            PatternKind::Tuple(items) if items.is_empty() => {
                let head = Head {
                    family: "Unit".into(),
                    key: "()".into(),
                    label: "()".into(),
                    arity: 0,
                    ints: None,
                };
                Norm::Ctor(head, Vec::new())
            }
            PatternKind::Tuple(items) => {
                let head = Head {
                    family: format!("tuple/{}", items.len()),
                    key: "tuple".into(),
                    label: String::new(),
                    arity: items.len(),
                    ints: None,
                };
                Norm::Ctor(head, items.iter().map(|i| self.normalize(i)).collect())
            }
            PatternKind::Record { fields, .. } => self.record(fields),
            PatternKind::Ctor { .. } | PatternKind::Request { .. } => {
                let (key, args) = ctor_key(p);
                let name = key.as_str();
                let info = self.info(name);
                let head = Head {
                    family: info.map_or_else(|| format!("unknown {name}"), |i| i.family.clone()),
                    key: name.to_owned(),
                    label: name.to_owned(),
                    arity: info.map_or(args.len(), |i| i.arity),
                    ints: None,
                };
                Norm::Ctor(head, args.iter().map(|a| self.normalize(a)).collect())
            }
        }
    }

    /// A record pattern: a wildcard when every field pattern is irrefutable, else one
    /// constructor per set of named fields, its fields in name order (§2.3.2).
    fn record(&self, fields: &[FieldPattern]) -> Norm {
        let mut named: Vec<(&str, Norm)> = fields
            .iter()
            .map(|f| {
                (f.name.name.as_str(), f.pattern.as_ref().map_or(Norm::Wild, |p| self.normalize(p)))
            })
            .collect();
        if named.iter().all(|(_, n)| matches!(n, Norm::Wild)) {
            return Norm::Wild;
        }
        named.sort_by(|a, b| a.0.cmp(b.0));
        let names: Vec<&str> = named.iter().map(|(n, _)| *n).collect();
        let head = Head {
            family: RECORD_FAMILY.into(),
            key: format!("{{{}}}", names.join(",")),
            label: names.join(","),
            arity: named.len(),
            ints: None,
        };
        Norm::Ctor(head, named.into_iter().map(|(_, n)| n).collect())
    }

    /// The complete list of cases of a family, or `None` when open or infinite.
    fn signature(&self, family: &str, mode: Mode, written: &[Head]) -> Option<Vec<Head>> {
        if family == "Bool" {
            return Some(
                ["true", "false"]
                    .iter()
                    .map(|k| Head {
                        family: family.into(),
                        key: (*k).into(),
                        label: (*k).into(),
                        arity: 0,
                        ints: None,
                    })
                    .collect(),
            );
        }
        if family == RECORD_FAMILY {
            // One set of named fields is a single case; several sets are not compared.
            let first = written.first()?;
            return written.iter().all(|h| h.key == first.key).then(|| vec![first.clone()]);
        }
        if family == "Unit" || family.starts_with("tuple/") {
            return Some(written.iter().take(1).cloned().collect());
        }
        if written.first().is_some_and(|h| h.ints.is_some())
            && let fixed = FixedInt::named(family)
            && (fixed.is_some() || mode.assume_literals_complete)
        {
            // Assumed complete over what is written: the pieces of its union. A
            // fixed-width type is complete over its values (§2.3.7).
            let limits = fixed.filter(|_| !mode.assume_literals_complete).map(FixedInt::limits);
            let written: Vec<IntInterval> = written.iter().filter_map(|h| h.ints.clone()).collect();
            let pieces = split_intervals(limits.as_ref(), &written);
            return Some(pieces.iter().map(|(a, b)| Head::ints(family, a, b)).collect());
        }
        if family == ERROR_FAMILY || is_infinite(family) {
            let assume = if is_infinite(family) {
                mode.assume_literals_complete
            } else {
                mode.assume_open_complete
            };
            return assume.then(|| written.to_vec());
        }
        Some(
            self.ctors
                .iter()
                .filter(|(_, i)| i.family == family)
                .map(|(k, i)| Head {
                    family: family.into(),
                    key: k.clone(),
                    label: k.clone(),
                    arity: i.arity,
                    ints: None,
                })
                .collect(),
        )
    }

    /// The constructors heading the first column, checking they share one family.
    fn heads(&self, rows: &[Vec<Norm>], extra: Option<&Norm>) -> Result<Vec<Head>, String> {
        fn visit(p: &Norm, out: &mut Vec<Head>) -> Result<(), String> {
            match p {
                Norm::Wild => Ok(()),
                Norm::Or(alts) => alts.iter().try_for_each(|a| visit(a, out)),
                Norm::Ctor(h, _) => {
                    if let Some(other) = out.first()
                        && other.family != h.family
                    {
                        let a = if other.label.is_empty() { "(…)" } else { &other.label };
                        let b = if h.label.is_empty() { "(…)" } else { &h.label };
                        return Err(format!(
                            "Patterns of different kinds in one position: {a} and {b}"
                        ));
                    }
                    if !out.iter().any(|x| x.key == h.key) {
                        out.push(h.clone());
                    }
                    Ok(())
                }
            }
        }
        let mut out = Vec::new();
        for row in rows {
            if let Some(h) = row.first() {
                visit(h, &mut out)?;
            }
        }
        if let Some(extra) = extra {
            visit(extra, &mut out)?;
        }
        Ok(out)
    }

    fn expand(rows: &[Vec<Norm>]) -> Vec<Vec<Norm>> {
        let mut out = Vec::new();
        for row in rows {
            match row.first() {
                Some(Norm::Or(alts)) => {
                    let alts: Vec<Vec<Norm>> = alts
                        .iter()
                        .map(|a| {
                            std::iter::once(a.clone()).chain(row[1..].iter().cloned()).collect()
                        })
                        .collect();
                    out.extend(Self::expand(&alts));
                }
                _ => out.push(row.clone()),
            }
        }
        out
    }

    fn specialize(rows: &[Vec<Norm>], c: &Head) -> Vec<Vec<Norm>> {
        let mut out = Vec::new();
        for row in Self::expand(rows) {
            let Some((h, rest)) = row.split_first() else { continue };
            match h {
                Norm::Wild => {
                    out.push(wilds(c.arity).into_iter().chain(rest.iter().cloned()).collect())
                }
                Norm::Ctor(head, args) if covers(head, c) => {
                    out.push(args.iter().cloned().chain(rest.iter().cloned()).collect());
                }
                _ => {}
            }
        }
        out
    }

    fn defaults(rows: &[Vec<Norm>]) -> Vec<Vec<Norm>> {
        Self::expand(rows)
            .into_iter()
            .filter_map(|row| match row.split_first() {
                Some((Norm::Wild, rest)) => Some(rest.to_vec()),
                _ => None,
            })
            .collect()
    }

    fn rebuild(c: &Head, mut w: Vec<Norm>) -> Vec<Norm> {
        let rest = w.split_off(c.arity.min(w.len()));
        std::iter::once(Norm::Ctor(c.clone(), w)).chain(rest).collect()
    }

    /// A value vector `q` matches but no row does (usefulness), or `None`.
    fn useful(
        &self,
        rows: &[Vec<Norm>],
        q: &[Norm],
        mode: Mode,
    ) -> Result<Option<Vec<Norm>>, String> {
        let Some((h, rest)) = q.split_first() else {
            return Ok(rows.is_empty().then(Vec::new));
        };
        if let Norm::Or(alts) = h {
            for alt in alts {
                let q2: Vec<Norm> =
                    std::iter::once(alt.clone()).chain(rest.iter().cloned()).collect();
                if let Some(w) = self.useful(rows, &q2, mode)? {
                    return Ok(Some(w));
                }
            }
            return Ok(None);
        }
        let heads = self.heads(rows, Some(h))?;
        if let Norm::Ctor(c, _) = h
            && let Some(split) = split_ints(c, &heads)
        {
            // An `Int` case the rows cover only in part: try each piece (spec §2.3.7).
            let q2: Vec<Norm> = std::iter::once(split).chain(rest.iter().cloned()).collect();
            return self.useful(rows, &q2, mode);
        }
        if let Norm::Ctor(c, args) = h {
            let q2: Vec<Norm> = args.iter().cloned().chain(rest.iter().cloned()).collect();
            let w = self.useful(&Self::specialize(rows, c), &q2, mode)?;
            return Ok(w.map(|w| Self::rebuild(c, w)));
        }
        let sig = heads.first().and_then(|first| self.signature(&first.family, mode, &heads));
        if let Some(sig) = &sig
            && sig.iter().all(|c| heads.iter().any(|x| covers(x, c)))
        {
            for c in sig {
                let q2: Vec<Norm> =
                    wilds(c.arity).into_iter().chain(rest.iter().cloned()).collect();
                if let Some(w) = self.useful(&Self::specialize(rows, c), &q2, mode)? {
                    return Ok(Some(Self::rebuild(c, w)));
                }
            }
            return Ok(None);
        }
        let Some(w) = self.useful(&Self::defaults(rows), rest, mode)? else { return Ok(None) };
        let missing =
            sig.and_then(|sig| sig.into_iter().find(|c| !heads.iter().any(|x| covers(x, c))));
        let first = match missing {
            Some(m) => {
                let args = wilds(m.arity);
                Norm::Ctor(m, args)
            }
            None => Norm::Wild,
        };
        Ok(Some(std::iter::once(first).chain(w).collect()))
    }
}

/// For an `Int` case `c` that the `heads` of a column split, the or-pattern of its
/// pieces; `None` when each head covers all of `c` or none of it.
fn split_ints(c: &Head, heads: &[Head]) -> Option<Norm> {
    let whole = c.ints.as_ref()?;
    let cuts: Vec<IntInterval> = heads.iter().filter_map(|h| h.ints.clone()).collect();
    let pieces = split_intervals(Some(whole), &cuts);
    if pieces.len() == 1 && pieces[0] == *whole {
        return None;
    }
    Some(Norm::Or(
        pieces.iter().map(|(a, b)| Norm::Ctor(Head::ints(&c.family, a, b), Vec::new())).collect(),
    ))
}

fn format_norm(p: &Norm) -> String {
    match p {
        Norm::Wild => "_".into(),
        Norm::Or(alts) => alts.iter().map(format_norm).collect::<Vec<_>>().join(" | "),
        Norm::Ctor(h, args) if h.family.starts_with("tuple/") => {
            format!("({})", args.iter().map(format_norm).collect::<Vec<_>>().join(", "))
        }
        Norm::Ctor(h, args) if &*h.family == RECORD_FAMILY => {
            let fields: Vec<String> = h
                .label
                .split(',')
                .zip(args)
                .map(|(n, a)| format!("{n}: {}", format_norm(a)))
                .collect();
            format!("{{ {} }}", fields.join(", "))
        }
        Norm::Ctor(h, _) if h.arity == 0 => h.label.clone(),
        Norm::Ctor(h, args) => {
            format!("{}({})", h.label, args.iter().map(format_norm).collect::<Vec<_>>().join(", "))
        }
    }
}

/// The outcome of [`analyze`].
#[derive(Debug)]
pub(crate) struct CoverageResult {
    /// Indexes of rows that no value can reach, because earlier rows match first.
    pub(crate) unreachable: Vec<usize>,
    /// One uncovered value vector, formatted per column, or `None` when covered.
    pub(crate) missing: Option<Vec<String>>,
}

/// Usefulness and exhaustiveness for rows of patterns (one row per arm or clause, one
/// column per matched position). `literals_complete` leaves uncovered `Int` and
/// `String` literals to dispatch.
///
/// # Errors
///
/// A message when one position mixes patterns of different kinds.
///
/// A row marked in `guarded` (an arm with `if`, §2.3.4) may itself be unreachable but
/// never covers anything: later rows and exhaustiveness see only the unguarded rows.
pub(crate) fn analyze(
    rows: &[Vec<&Pattern>],
    guarded: &[bool],
    ctors: &Constructors,
    widths: &Widths,
    literals_complete: bool,
) -> Result<CoverageResult, String> {
    analyze_in(rows, guarded, ctors, widths, literals_complete, true)
}

/// [`analyze`] without assuming the open error family complete over the written
/// errors: an error set whose members are not all known needs a catch-all.
pub(crate) fn analyze_open(
    rows: &[Vec<&Pattern>],
    guarded: &[bool],
    ctors: &Constructors,
    widths: &Widths,
    literals_complete: bool,
) -> Result<CoverageResult, String> {
    analyze_in(rows, guarded, ctors, widths, literals_complete, false)
}

fn analyze_in(
    rows: &[Vec<&Pattern>],
    guarded: &[bool],
    ctors: &Constructors,
    widths: &Widths,
    literals_complete: bool,
    open_complete: bool,
) -> Result<CoverageResult, String> {
    let cov = Coverage { widths, ctors };
    let width = rows.first().map_or(0, Vec::len);
    let norm: Vec<Vec<Norm>> =
        rows.iter().map(|r| r.iter().map(|p| cov.normalize(p)).collect()).collect();
    let reach = Mode { assume_open_complete: false, assume_literals_complete: false };
    let mut unreachable = Vec::new();
    let mut covering: Vec<Vec<Norm>> = Vec::new();
    for (i, row) in norm.iter().enumerate() {
        if cov.useful(&covering, row, reach)?.is_none() {
            unreachable.push(i);
        }
        if !guarded.get(i).copied().unwrap_or(false) {
            covering.push(row.clone());
        }
    }
    let exhaust =
        Mode { assume_open_complete: open_complete, assume_literals_complete: literals_complete };
    let witness = cov.useful(&covering, &wilds(width), exhaust)?;
    Ok(CoverageResult {
        unreachable,
        missing: witness.map(|w| w.iter().map(format_norm).collect()),
    })
}
