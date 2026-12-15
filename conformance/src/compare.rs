//! Comparing expected and observed fixture data.
//!
//! Normative parts (kinds, locations, values, requests, outcomes, signatures and
//! diagnostic code/severity/loc) must match exactly. Informative parts (`message`,
//! `display`, `types`) are ignored, or in [`Strictness::Informative`] mode compared
//! only where the expectation has them, as the reference runner does.

use std::fmt;

use serde::Serialize;
use serde_json::Value as Json;

use crate::format::{CheckExpect, Diagnostic, Exchange, Failure, LoadOutcome, Outcome};

/// Whether informative fields take part in comparisons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Strictness {
    /// Compare normative fields only (what a conforming implementation must match).
    #[default]
    Normative,
    /// Also compare informative fields the expectation has (to catch wording drift).
    Informative,
}

/// One difference, at a JSON path of the case file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    /// JSON path, e.g. `$.runs[1].expect.failure.loc.col`.
    pub path: String,
    /// The expected part, as JSON (`(absent)` when missing).
    pub expected: String,
    /// The observed part, as JSON (`(absent)` when missing).
    pub observed: String,
}

impl Mismatch {
    /// A mismatch between two arbitrary descriptions.
    #[must_use]
    pub fn new(
        path: impl Into<String>,
        expected: impl Into<String>,
        observed: impl Into<String>,
    ) -> Self {
        Self { path: path.into(), expected: expected.into(), observed: observed.into() }
    }
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: expected {}, observed {}", self.path, self.expected, self.observed)
    }
}

/// Data with informative fields.
pub trait Informative {
    /// Drop informative fields: all of them when `reference` is `None`, else the ones
    /// `reference` lacks.
    fn retain_informative(&mut self, reference: Option<&Self>);
}

fn keep<T>(field: &mut Option<T>, reference: Option<&Option<T>>) {
    if !matches!(reference, Some(Some(_))) {
        *field = None;
    }
}

impl Informative for Failure {
    fn retain_informative(&mut self, reference: Option<&Self>) {
        keep(&mut self.message, reference.map(|r| &r.message));
    }
}

impl Informative for Diagnostic {
    fn retain_informative(&mut self, reference: Option<&Self>) {
        keep(&mut self.message, reference.map(|r| &r.message));
    }
}

impl Informative for CheckExpect {
    fn retain_informative(&mut self, reference: Option<&Self>) {
        keep(&mut self.types, reference.map(|r| &r.types));
        for (i, d) in self.diagnostics.iter_mut().enumerate() {
            d.retain_informative(reference.and_then(|r| r.diagnostics.get(i)));
        }
    }
}

impl Informative for Outcome {
    fn retain_informative(&mut self, reference: Option<&Self>) {
        match (self, reference) {
            (Self::Value { display, .. }, Some(Self::Value { display: d, .. })) => {
                keep(display, Some(d));
            }
            (Self::Value { display, .. }, _) => *display = None,
            (Self::Failure(f), Some(Self::Failure(r))) => f.retain_informative(Some(r)),
            (Self::Failure(f), _) => f.retain_informative(None),
            (Self::Cancelled | Self::Pending(_), _) => {}
        }
    }
}

impl Informative for LoadOutcome {
    fn retain_informative(&mut self, reference: Option<&Self>) {
        if let Self::Failure(f) = self {
            let r = match reference {
                Some(Self::Failure(r)) => Some(r),
                _ => None,
            };
            f.retain_informative(r);
        }
    }
}

impl Informative for Exchange {
    fn retain_informative(&mut self, reference: Option<&Self>) {
        if let Self::Reuse { expect, .. } = self {
            let r = match reference {
                Some(Self::Reuse { expect, .. }) => Some(expect),
                _ => None,
            };
            expect.retain_informative(r);
        }
    }
}

/// Compare data without informative fields.
pub trait Comparable: Serialize + Clone {}
impl<T: Serialize + Clone> Comparable for T {}

/// Differences between `expected` and `observed` at `path`, with informative fields
/// handled according to `strictness`. Empty when they agree.
#[must_use]
pub fn compare<T: Informative + Comparable>(
    path: &str,
    expected: &T,
    observed: &T,
    strictness: Strictness,
) -> Vec<Mismatch> {
    let mut e = expected.clone();
    let mut o = observed.clone();
    match strictness {
        Strictness::Normative => {
            e.retain_informative(None);
            o.retain_informative(None);
        }
        Strictness::Informative => o.retain_informative(Some(expected)),
    }
    compare_plain(path, &e, &o)
}

/// Differences between two serializable values, field by field.
#[must_use]
pub fn compare_plain<T: Serialize>(path: &str, expected: &T, observed: &T) -> Vec<Mismatch> {
    let mut out = Vec::new();
    diff(path, Some(&to_json(expected)), Some(&to_json(observed)), &mut out);
    out
}

/// The JSON text of fixture data, for messages.
#[must_use]
pub fn show<T: Serialize>(value: &T) -> String {
    to_json(value).to_string()
}

fn to_json<T: Serialize>(value: &T) -> Json {
    // Fixture types serialize infallibly: string keys, no non-finite floats.
    serde_json::to_value(value).unwrap_or(Json::Null)
}

fn diff(path: &str, expected: Option<&Json>, observed: Option<&Json>, out: &mut Vec<Mismatch>) {
    match (expected, observed) {
        (Some(Json::Array(e)), Some(Json::Array(o))) => {
            for i in 0..e.len().max(o.len()) {
                diff(&format!("{path}[{i}]"), e.get(i), o.get(i), out);
            }
        }
        // Objects that share a key are compared key by key; objects with no key in common
        // (tagged values with different tags, `{"int": ..}` vs `{"bool": ..}`) are
        // reported whole.
        (Some(Json::Object(e)), Some(Json::Object(o))) if e.keys().any(|k| o.contains_key(k)) => {
            for (key, value) in e {
                diff(&format!("{path}.{key}"), Some(value), o.get(key), out);
            }
            for (key, value) in o {
                if !e.contains_key(key) {
                    diff(&format!("{path}.{key}"), None, Some(value), out);
                }
            }
        }
        (e, o) if e == o => {}
        (e, o) => out.push(Mismatch::new(path, render(e), render(o))),
    }
}

fn render(v: Option<&Json>) -> String {
    v.map_or_else(|| "(absent)".to_owned(), ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{FailureKind, Loc, Value};

    fn failure(col: u32, message: Option<&str>) -> Failure {
        Failure {
            kind: FailureKind::Runtime,
            loc: Some(Loc { line: 2, col }),
            message: message.map(str::to_owned),
        }
    }

    #[test]
    fn equal_data_has_no_mismatch() {
        let f = Outcome::Failure(failure(3, Some("boom")));
        assert!(compare("$", &f, &f, Strictness::Normative).is_empty());
    }

    #[test]
    fn location_mismatch_names_the_column() {
        let e = Outcome::Failure(failure(3, None));
        let o = Outcome::Failure(failure(4, None));
        assert_eq!(
            compare("$.expect", &e, &o, Strictness::Normative),
            [Mismatch::new("$.expect.failure.loc.col", "3", "4")]
        );
    }

    #[test]
    fn messages_are_informative() {
        let e = Outcome::Failure(failure(3, Some("expected")));
        let o = Outcome::Failure(failure(3, Some("observed")));
        assert!(compare("$", &e, &o, Strictness::Normative).is_empty());
        assert_eq!(
            compare("$", &e, &o, Strictness::Informative),
            [Mismatch::new("$.failure.message", "\"expected\"", "\"observed\"")]
        );
        // An expectation without a message accepts any wording, in either mode.
        let bare = Outcome::Failure(failure(3, None));
        assert!(compare("$", &bare, &o, Strictness::Informative).is_empty());
    }

    #[test]
    fn display_is_informative() {
        let e = Outcome::Value { value: Value::int(1), display: Some("1".into()) };
        let o = Outcome::Value { value: Value::int(1), display: None };
        assert!(compare("$", &e, &o, Strictness::Normative).is_empty());
        assert_eq!(compare("$", &e, &o, Strictness::Informative).len(), 1);
    }

    #[test]
    fn different_outcome_kinds_are_reported_whole() {
        let e = Outcome::Value { value: Value::int(1), display: None };
        let o = Outcome::Cancelled;
        let m = compare("$.expect", &e, &o, Strictness::Normative);
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(m[0].path, "$.expect");
        assert_eq!(m[0].observed, r#"{"cancelled":true}"#);
    }

    #[test]
    fn different_value_tags_are_reported_whole() {
        let e = Value::Tuple(vec![Value::int(1), Value::Bool(true)]);
        let o = Value::Tuple(vec![Value::int(1), Value::string("true")]);
        assert_eq!(
            compare_plain("$", &e, &o),
            [Mismatch::new("$.tuple[1]", r#"{"bool":true}"#, r#"{"string":"true"}"#)]
        );
    }

    #[test]
    fn missing_and_extra_elements() {
        let e = vec![Value::int(1), Value::int(2)];
        let o = vec![Value::int(1)];
        assert_eq!(
            compare_plain("$", &e, &o),
            [Mismatch::new("$[1]", r#"{"int":"2"}"#, "(absent)")]
        );
        assert_eq!(
            compare_plain("$", &o, &e),
            [Mismatch::new("$[1]", "(absent)", r#"{"int":"2"}"#)]
        );
    }
}
