//! Argument patterns of operation clauses: the seam between
//! [`handlers`](crate::handlers) and [`patterns`](crate::patterns).
//!
//! A clause `Op(p1, p2) => body` is selected by matching its patterns against the
//! operation's arguments, left to right; the first clause of the operation that
//! matches runs, with the names its patterns bind in a scope on top of the
//! installation's (the reference's `matchAll`). Machine transitions (state pattern and
//! argument patterns) will select clauses the same way.
//!
//! Matching is owned by `patterns` (the `match` work). This module is the interface
//! handlers use, so that work can replace the matcher without touching handlers:
//!
//! - [`ArgPatterns::lower`] at load time, once per clause;
//! - [`ArgPatterns::bind`] at each request, with a constructor lookup (the globals'
//!   `Ok`, `Err` and `error` constructors for an impl; a machine adds its states).
//!
//! Until then it carries a small matcher of its own for every pattern form (`_`,
//! names, literals, tuples, constructors, `as`, `|`). It recurses over the *pattern*,
//! whose depth the parser bounds, never over the value beyond it. The load-time
//! checks on clause patterns (unknown constructors, binder consistency) are also
//! `patterns`' to add; they are not made here.

use std::rc::Rc;

use telos_syntax::ast::{self, Literal, PatternKind};

use crate::heap::Binding;
use crate::int::Int;
use crate::value::{Constructor, Name, Value, values_equal};

/// The lowered argument patterns of one clause.
#[derive(Debug)]
pub(crate) struct ArgPatterns {
    patterns: Box<[ast::Pattern]>,
}

impl ArgPatterns {
    /// Lower a clause's argument patterns.
    pub(crate) fn lower(patterns: &[ast::Pattern]) -> Self {
        Self { patterns: patterns.into() }
    }

    /// The number of patterns (the clause's arity).
    pub(crate) fn len(&self) -> usize {
        self.patterns.len()
    }

    /// Match `args` (as many as [`len`](Self::len)). On success, the bindings in the
    /// order the patterns introduce them, all immutable.
    pub(crate) fn bind(
        &self,
        args: &[Value],
        ctors: &dyn Fn(&str) -> Option<Rc<Constructor>>,
    ) -> Option<Vec<Binding>> {
        let mut out = Vec::new();
        for (pattern, value) in self.patterns.iter().zip(args) {
            if !match_pattern(pattern, value, ctors, &mut out) {
                return None;
            }
        }
        Some(out)
    }
}

fn bind(out: &mut Vec<Binding>, name: &str, value: &Value) {
    out.push(Binding { name: Name::from(name), value: value.clone(), mutable: false });
}

/// `matchPattern`: whether `value` matches, appending bindings. On failure `out` may
/// hold bindings of the failed attempt; callers discard it (an `|` alternative
/// truncates back).
fn match_pattern(
    pattern: &ast::Pattern,
    value: &Value,
    ctors: &dyn Fn(&str) -> Option<Rc<Constructor>>,
    out: &mut Vec<Binding>,
) -> bool {
    match &pattern.kind {
        PatternKind::Wild => true,
        PatternKind::Bind(name) => {
            bind(out, name.as_str(), value);
            true
        }
        PatternKind::Lit(lit) => {
            let lit = match lit {
                Literal::Int(n) => Value::Int(Int::from_literal(n)),
                Literal::Str(s) => Value::str(s),
                Literal::Bool(b) => Value::Bool(*b),
            };
            values_equal(&lit, value)
        }
        PatternKind::Alias { pattern, name, .. } => {
            let matched = match_pattern(pattern, value, ctors, out);
            if matched {
                bind(out, name.as_str(), value);
            }
            matched
        }
        PatternKind::Or(alternatives) => {
            let mark = out.len();
            for alternative in alternatives {
                if match_pattern(alternative, value, ctors, out) {
                    return true;
                }
                out.truncate(mark);
            }
            false
        }
        PatternKind::Tuple(items) => {
            if items.is_empty() {
                return matches!(value, Value::Unit);
            }
            let Value::Tuple(t) = value else { return false };
            t.items().len() == items.len()
                && items.iter().zip(t.items()).all(|(p, v)| match_pattern(p, v, ctors, out))
        }
        PatternKind::Ctor { name, args } => {
            let Some(ctor) = ctors(name.as_str()) else { return false };
            let Value::Variant(v) = value else { return false };
            v.family() == &ctor.family
                && v.tag() == name.as_str()
                && v.fields().len() == args.len()
                && args.iter().zip(v.fields()).all(|(p, f)| match_pattern(p, f, ctors, out))
        }
    }
}
