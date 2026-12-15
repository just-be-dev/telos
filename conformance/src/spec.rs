//! Spec mode: the core corpus judged against the canonical spec where it is known to
//! differ from the TypeScript reference.
//!
//! The core corpus records what the reference snapshot does. In a few narrow places the
//! spec says otherwise, all of them about what is accepted when a program loads:
//!
//! - **load-time typing** (§2, §10): the spec checks a program when it loads; the
//!   reference loads ill-typed programs and fails only when the ill-typed code runs (its
//!   checker is opt-in);
//! - **completion** (§8.3.2): a tail completes a `Result` destination by inserting `Ok`;
//!   the reference inserts it only in bodies that can fail;
//! - **discarded result** (§8.2): an implicitly discarded `Result` is rejected; the
//!   reference only warns;
//! - **static ownership** (§6.3, §6.4.2, §7): an instance that outlives its
//!   installation and a one-shot continuation used twice are rejected statically; the
//!   reference checker tracks neither, and its runtime fails when the code runs.
//!
//! `conformance/spec/overrides.json` lists, per case, a human-authored replacement for
//! the case's `load` and/or `check` expectation, with spec citations and a reason. It
//! never touches signatures or runs (runtime semantics). The case files stay exactly as
//! captured from the reference; reference mode ignores the overrides.
//!
//! A program that mixes well-typed and ill-typed functions is rejected as a whole under
//! the spec, which would hide every run of its well-typed part. Such a case is split,
//! line for line, into fixtures under `conformance/spec/cases/<case>/`: `typed` (the
//! ill-typed functions blanked out) and one program per ill-typed function. The splits
//! are ordinary corpus cases captured from the reference (`node conformance/run.ts
//! --spec`), so their runs are reference observations too.
//!
//! [`validate`] guards against masking: an override must cite the spec, must change the
//! expectation it replaces, must agree with the reference checker's own normative report
//! where the case has one (so an override is never derived from the Rust checker's
//! output), may only use its basis's shape, and must account for every run and signature
//! it displaces: moved unchanged to a split, or superseded by the static rejection.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};

use crate::adapter::{Checker, Implementation, Parser, Runtime};
use crate::corpus::{self, CorpusError, LoadedCase};
use crate::format::{
    CheckExpect, CheckStatus, Diagnostic, Failure, FailureKind, LoadOutcome, Loc, Severity, Tier,
};
use crate::runner::{CaseReport, Settings, Subject, Summary, run_all_with};

/// The overrides file's format tag.
pub const OVERRIDES_FORMAT: &str = "telos-spec-overrides/1";

/// `conformance/spec`: `overrides.json` and the split fixtures in `cases/`.
#[must_use]
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("spec")
}

/// Why the spec differs from the reference for a case.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Basis {
    /// The spec rejects an ill-typed program when it loads (§2, §10).
    LoadTimeTyping,
    /// A tail completes a `Result` destination with `Ok` (§8.3.2).
    Completion,
    /// An implicitly discarded `Result` is rejected (§8.2).
    DiscardedResult,
    /// A constraint nothing in its declaration group decides is genuinely ambiguous and
    /// rejected at its source (§5 "Inference and interfaces" 3), where the reference
    /// reports it as `incomplete`.
    Ambiguity,
    /// A failure in an implementation's setup (or a machine's `initial`) goes to the
    /// function that installs it (§6.1.8, §6.2, §6.5 "Initialization"); the reference
    /// leaves that destination unchecked (`incomplete`).
    InstallationFailure,
    /// Completion is decided at the generic definition with rigid parameters (§8.3.3);
    /// the reference leaves a generic payload's completion to run time (`incomplete`).
    GenericCompletion,
    /// A scoped instance outliving its installation (§6.3, §6.4.2) or a one-shot
    /// continuation used twice (§7) is rejected statically; the reference checker does
    /// not track either and its runtime fails when the offending code runs. Only for a
    /// split fixture whose every run is such a reference runtime failure, rejected on
    /// the line of one of them.
    StaticOwnership,
}

impl Basis {
    /// The kebab-case name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LoadTimeTyping => "load-time-typing",
            Self::Completion => "completion",
            Self::DiscardedResult => "discarded-result",
            Self::Ambiguity => "ambiguity",
            Self::InstallationFailure => "installation-failure",
            Self::GenericCompletion => "generic-completion",
            Self::StaticOwnership => "static-ownership",
        }
    }

    /// For a basis that decides what the reference leaves `incomplete`: the text that
    /// marks the reference's incomplete diagnostics of that kind (diagnostic messages
    /// are informative, but the reference names what it could not establish only there).
    #[must_use]
    pub const fn incomplete_marker(self) -> Option<&'static str> {
        match self {
            Self::Ambiguity => Some("Cannot tell which effect's"),
            Self::InstallationFailure => Some("propagates to the function that installs it"),
            Self::GenericCompletion => Some("has a generic type here"),
            Self::LoadTimeTyping
            | Self::Completion
            | Self::DiscardedResult
            | Self::StaticOwnership => None,
        }
    }
}

/// The diagnostic codes of a static ownership rejection (§6.3, §6.4.2, §7).
pub const OWNERSHIP_CODES: [&str; 2] = ["capture", "affine"];

/// The diagnostic code of a static ambiguity (§5 "Inference and interfaces" 3).
pub const AMBIGUOUS_CODE: &str = "ambiguous";

/// What happens to the runs and signatures of a case whose spec load fails.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum Disposition {
    /// `"rejected-at-load"`: the program never loads, so its runs (runtime failures of
    /// the ill-typed code, in the reference) cannot happen.
    #[serde(rename = "rejected-at-load")]
    RejectedAtLoad,
    /// `{ "split": [ids] }`: they move, unchanged, to these split fixtures.
    #[serde(rename = "split")]
    Split(Vec<String>),
}

/// One reviewed override. A case has at most one per basis; two overrides of a case
/// replace different parts (one the load, the other the check).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Override {
    /// A core case id or a split id.
    pub case: String,
    /// Why.
    pub basis: Basis,
    /// Spec sections, each starting with `§`.
    pub cite: Vec<String>,
    /// For the reviewer: what the reference does and why the spec differs.
    pub reason: String,
    /// The spec's load outcome, replacing the case's.
    #[serde(default)]
    pub load: Option<LoadOutcome>,
    /// The spec's checker report, replacing the case's.
    #[serde(default)]
    pub check: Option<CheckExpect>,
    /// Where the runs and signatures go when the spec load fails.
    #[serde(default)]
    pub runs: Option<Disposition>,
}

/// `conformance/spec/overrides.json`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overrides {
    /// Always [`OVERRIDES_FORMAT`].
    #[serde(deserialize_with = "format_tag")]
    pub format: (),
    /// In case order.
    pub overrides: Vec<Override>,
}

fn format_tag<'de, D: Deserializer<'de>>(d: D) -> Result<(), D::Error> {
    let tag = String::deserialize(d)?;
    if tag == OVERRIDES_FORMAT {
        Ok(())
    } else {
        Err(serde::de::Error::custom(format!("format {tag:?}, expected {OVERRIDES_FORMAT:?}")))
    }
}

impl Overrides {
    /// Decode the overrides file's text (shape only; see [`validate`]).
    ///
    /// # Errors
    ///
    /// When the text is not well-formed.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}

/// The normative part of a check report: status and `(code, severity, loc)` in order.
/// A diagnostic's normative part: code, severity, location.
type NormativeDiagnostic<'a> = (&'a str, Severity, Option<Loc>);

fn normative_check(c: &CheckExpect) -> (CheckStatus, Vec<NormativeDiagnostic<'_>>) {
    (c.status, c.diagnostics.iter().map(|d| (d.code.as_str(), d.severity, d.loc)).collect())
}

fn load_loc(load: &LoadOutcome) -> Option<Loc> {
    match load {
        LoadOutcome::Failure(Failure { loc, .. }) => *loc,
        LoadOutcome::Ok => None,
    }
}

fn first_error(check: &CheckExpect) -> Option<&Diagnostic> {
    check.diagnostics.iter().find(|d| d.severity == Severity::Error)
}

/// Every rule an override set breaks against the core cases and the split fixtures.
/// Empty when the overrides are usable.
#[must_use]
pub fn validate(core: &[LoadedCase], splits: &[LoadedCase], overrides: &Overrides) -> Vec<String> {
    let mut out = Vec::new();
    let core_ids: BTreeMap<&str, &LoadedCase> = core.iter().map(|c| (c.id.as_str(), c)).collect();
    let split_ids: BTreeMap<&str, &LoadedCase> =
        splits.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut by_case: BTreeMap<&str, &Override> = BTreeMap::new();
    let mut parts: BTreeMap<&str, (bool, bool, bool)> = BTreeMap::new();
    for o in &overrides.overrides {
        let seen = parts.entry(o.case.as_str()).or_default();
        let twice = (seen.0 && o.load.is_some())
            || (seen.1 && o.check.is_some())
            || (seen.2 && o.runs.is_some());
        if twice {
            out.push(format!("{}: two overrides replace the same part", o.case));
        }
        seen.0 |= o.load.is_some();
        seen.1 |= o.check.is_some();
        seen.2 |= o.runs.is_some();
        // The one that replaces the load (a split's rejection is looked up here).
        if o.load.is_some() || !by_case.contains_key(o.case.as_str()) {
            by_case.insert(o.case.as_str(), o);
        }
    }
    let mut claimed: BTreeSet<&str> = BTreeSet::new();

    for o in &overrides.overrides {
        let mut bad = |rule: String| out.push(format!("{}: {rule}", o.case));
        let loaded = match (core_ids.get(o.case.as_str()), split_ids.get(o.case.as_str())) {
            (Some(c), None) | (None, Some(c)) => *c,
            (Some(_), Some(_)) => {
                bad("is both a core case and a split".into());
                continue;
            }
            (None, None) => {
                bad("names no core case or split".into());
                continue;
            }
        };
        let case = &loaded.case;
        if o.cite.is_empty() || o.cite.iter().any(|c| !c.starts_with('§')) {
            bad("cites no spec section (each citation starts with §)".into());
        }
        if o.reason.trim().is_empty() {
            bad("gives no reason".into());
        }
        if o.load.is_none() && o.check.is_none() {
            bad("replaces neither load nor check".into());
        }
        if o.load.as_ref() == Some(&case.load) {
            bad("its load equals the reference's (a no-op override)".into());
        }
        if let (Some(spec), Some(reference)) = (&o.check, &case.check)
            && normative_check(spec) == normative_check(reference)
        {
            bad("its check equals the reference's (a no-op override)".into());
        }
        if o.check.is_some() && case.check.is_none() {
            bad("overrides a check the case does not record".into());
        }
        if let Some(LoadOutcome::Failure(f)) = &o.load {
            if f.kind != FailureKind::Runtime {
                bad("a static rejection is a load failure of kind runtime".into());
            }
            if f.loc.is_none() {
                bad("a static rejection is located".into());
            }
        }
        let spec_load = o.load.as_ref().unwrap_or(&case.load);
        let reference_error = case.check.as_ref().and_then(first_error);

        match o.basis {
            Basis::LoadTimeTyping => {
                // A reference load failure stands for its own load-time rejection (of
                // kind runtime, outside the checker); under the spec the program is
                // rejected where its check rejects it.
                let reference_rejects =
                    case.check.as_ref().is_some_and(|c| c.status == CheckStatus::Rejected);
                let relocates = matches!(
                    &case.load,
                    LoadOutcome::Failure(Failure { kind: FailureKind::Runtime, .. })
                ) && reference_rejects;
                if !(case.load == LoadOutcome::Ok || relocates)
                    || !matches!(o.load, Some(LoadOutcome::Failure(_)))
                {
                    bad("load-time typing turns a reference load of ok (or a load rejection outside a rejecting check) into a failure".into());
                }
                if o.check.is_some() {
                    bad("load-time typing leaves the check report alone".into());
                }
                let at = o.load.as_ref().and_then(load_loc);
                // A split rejected for static ownership may come before the reference
                // check's first error: the program is rejected at the earlier one.
                let ownership_first = match &o.runs {
                    Some(Disposition::Split(ids)) => ids
                        .iter()
                        .filter_map(|id| by_case.get(id.as_str()))
                        .filter(|s| s.basis == Basis::StaticOwnership)
                        .filter_map(|s| s.load.as_ref().and_then(load_loc))
                        .min(),
                    _ => None,
                };
                match (reference_error, &o.runs) {
                    (Some(d), _) => {
                        let expected = match (d.loc, ownership_first) {
                            (Some(r), Some(f)) => Some(r.min(f)),
                            (r, f) => r.or(f),
                        };
                        if at != expected {
                            let what = if expected == d.loc {
                                "the reference check's first error"
                            } else {
                                "a static-ownership split's rejection, before the reference check's first error,"
                            };
                            bad(format!(
                                "rejects at {} but {what} is at {}",
                                show_loc(at),
                                show_loc(expected)
                            ));
                        }
                    }
                    (None, Some(Disposition::Split(ids))) => {
                        let first = ids
                            .iter()
                            .filter_map(|id| by_case.get(id.as_str()))
                            .filter_map(|s| s.load.as_ref().and_then(load_loc))
                            .min();
                        if first.is_none() || at != first {
                            bad(format!(
                                "rejects at {} but its first ill-typed split is rejected at {}",
                                show_loc(at),
                                show_loc(first)
                            ));
                        }
                    }
                    (None, _) => {
                        bad("no reference check (its own or a split's) supports the rejection"
                            .into())
                    }
                }
            }
            Basis::StaticOwnership => {
                let rule = if split_ids.contains_key(o.case.as_str()) {
                    static_ownership_split(loaded, o)
                } else {
                    // A core case: its check gains the errors of its static-ownership
                    // splits, at the places they are rejected.
                    let at: BTreeSet<Loc> = match by_case.get(o.case.as_str()).map(|l| &l.runs) {
                        Some(Some(Disposition::Split(ids))) => ids
                            .iter()
                            .filter_map(|id| by_case.get(id.as_str()))
                            .filter(|s| s.basis == Basis::StaticOwnership)
                            .filter_map(|s| s.load.as_ref().and_then(load_loc))
                            .collect(),
                        _ => BTreeSet::new(),
                    };
                    static_ownership_core(loaded, o, &at)
                };
                if let Some(rule) = rule {
                    bad(rule);
                }
            }
            Basis::Completion => {
                let rejected =
                    case.check.as_ref().is_some_and(|c| c.status == CheckStatus::Rejected);
                let accepted = o
                    .check
                    .as_ref()
                    .is_some_and(|c| c.status == CheckStatus::Verified && first_error(c).is_none());
                if !rejected || !accepted || o.load.is_some() {
                    bad("completion turns a reference rejection into a verified check, with the load left ok".into());
                }
            }
            Basis::DiscardedResult => {
                let warning = case
                    .check
                    .as_ref()
                    .and_then(|c| c.diagnostics.iter().find(|d| d.severity == Severity::Warning));
                let raised = warning.map(|w| (w.code.as_str(), Severity::Error, w.loc));
                let ok = o.check.as_ref().is_some_and(|c| {
                    c.status == CheckStatus::Rejected
                        && first_error(c).map(|d| (d.code.as_str(), d.severity, d.loc)) == raised
                });
                if case.load != LoadOutcome::Ok
                    || !ok
                    || o.load.as_ref().and_then(load_loc) != warning.and_then(|w| w.loc)
                {
                    bad("discarded result raises the reference warning to an error and rejects the load there".into());
                }
            }
            Basis::Ambiguity => {
                let ok = case.load == LoadOutcome::Ok
                    && case.check.as_ref().zip(o.check.as_ref()).is_some_and(|(r, c)| {
                        raises_ambiguity(r, c)
                            && o.load.as_ref().and_then(load_loc)
                                == first_error(c).and_then(|d| d.loc)
                    });
                if !ok {
                    bad("ambiguity raises the reference's incomplete ambiguity reports to ambiguous errors, in place, and rejects the load at the first".into());
                }
            }
            Basis::InstallationFailure | Basis::GenericCompletion => {
                let marker = o.basis.incomplete_marker().unwrap_or_default();
                let ok = o.load.is_none()
                    && case
                        .check
                        .as_ref()
                        .zip(o.check.as_ref())
                        .is_some_and(|(r, c)| decides(r, c, marker));
                if !ok {
                    bad(format!(
                        "{} removes the reference's incomplete reports marked {marker:?} and nothing else, with the load left alone",
                        o.basis.as_str()
                    ));
                }
            }
        }

        // Runs and signatures displaced by a failing spec load.
        let displaced = !case.runs.is_empty() || case.signatures.is_some();
        let fails = matches!(spec_load, LoadOutcome::Failure(_));
        match (&o.runs, fails && displaced) {
            (None, true) => bad("its spec load fails, so it must say where its runs go".into()),
            (Some(_), false) => bad("has a runs disposition but nothing is displaced".into()),
            (Some(Disposition::Split(ids)), true) => {
                for id in ids {
                    claimed.insert(id.as_str());
                }
                check_split(loaded, ids, &split_ids, &mut bad);
            }
            _ => {}
        }
    }

    for s in splits {
        if !claimed.contains(s.id.as_str()) {
            out.push(format!("{}: a split no override lists", s.id));
        }
    }
    out
}

/// What a static-ownership override of a core case breaks, if anything: it leaves the
/// load and runs to the case's load-time-typing override and replaces only the check:
/// the reference's diagnostics, in order, plus at least one capture or affine error,
/// each where one of the case's static-ownership splits is rejected (`at`).
fn static_ownership_core(loaded: &LoadedCase, o: &Override, at: &BTreeSet<Loc>) -> Option<String> {
    let shape = "static ownership of a core case replaces only its check: the reference's \
                 diagnostics plus capture or affine errors where its static-ownership splits \
                 are rejected, with the types unchanged";
    let reference = loaded.case.check.as_ref()?;
    let spec = o.check.as_ref()?;
    let mut kept = reference.diagnostics.iter().peekable();
    let mut extra = 0;
    for d in &spec.diagnostics {
        let same = kept.peek().is_some_and(|r| {
            (r.code.as_str(), r.severity, r.loc) == (d.code.as_str(), d.severity, d.loc)
        });
        if same {
            kept.next();
        } else if OWNERSHIP_CODES.contains(&d.code.as_str())
            && d.severity == Severity::Error
            && d.loc.is_some_and(|l| at.contains(&l))
        {
            extra += 1;
        } else {
            return Some(shape.to_owned());
        }
    }
    let ok = o.load.is_none()
        && o.runs.is_none()
        && kept.next().is_none()
        && extra > 0
        && spec.types == reference.types
        && spec.status == status_of(&spec.diagnostics);
    if ok { None } else { Some(shape.to_owned()) }
}

/// What a static-ownership override of a split breaks, if anything: it applies to a split whose
/// reference load is ok and whose reference check finds no error (the reference does not
/// track ownership); every run is a located reference runtime failure, so the
/// reference catches the violation dynamically; the spec load fails on the line of one
/// of those failures, and the spec check is the reference's (same types) with exactly
/// one ownership error there.
fn static_ownership_split(loaded: &LoadedCase, o: &Override) -> Option<String> {
    let case = &loaded.case;
    let shape = "static ownership applies to a split the reference loads and checks without error, \
                 whose every run is a reference runtime failure; it rejects the load on the line of \
                 one of them, with one capture or affine error there and the reference's check \
                 otherwise unchanged";
    let at = o.load.as_ref().and_then(load_loc)?;
    let reference = case.check.as_ref()?;
    let spec = o.check.as_ref()?;
    let failure_lines: Vec<u32> = case
        .runs
        .iter()
        .filter_map(|r| match &r.expect {
            crate::format::Outcome::Failure(Failure {
                kind: FailureKind::Runtime,
                loc: Some(l),
                ..
            }) => Some(l.line),
            _ => None,
        })
        .collect();
    let ok = case.load == LoadOutcome::Ok
        && first_error(reference).is_none()
        && !case.runs.is_empty()
        && failure_lines.len() == case.runs.len()
        && failure_lines.contains(&at.line)
        && o.runs == Some(Disposition::RejectedAtLoad)
        && spec.status == CheckStatus::Rejected
        && spec.types == reference.types
        && spec.diagnostics.len() == reference.diagnostics.len() + 1
        && spec.diagnostics.iter().any(|d| {
            OWNERSHIP_CODES.contains(&d.code.as_str())
                && d.severity == Severity::Error
                && d.loc == Some(at)
        })
        && reference.diagnostics.iter().all(|r| {
            spec.diagnostics.iter().any(|d| {
                (d.code.as_str(), d.severity, d.loc) == (r.code.as_str(), r.severity, r.loc)
            })
        });
    if ok { None } else { Some(shape.to_owned()) }
}

fn check_split(
    original: &LoadedCase,
    ids: &[String],
    splits: &BTreeMap<&str, &LoadedCase>,
    bad: &mut impl FnMut(String),
) {
    let prefix = format!("{}/", original.id);
    let mut parts = Vec::new();
    for id in ids {
        match splits.get(id.as_str()) {
            Some(s) if id.starts_with(&prefix) => parts.push(*s),
            Some(_) => bad(format!("split {id} is not below {prefix}")),
            None => bad(format!("split {id} does not exist")),
        }
    }
    let lines: Vec<&str> = original.source.text().lines().collect();
    let mut covered = vec![false; lines.len()];
    for s in &parts {
        for (i, line) in s.source.text().lines().enumerate() {
            match lines.get(i) {
                Some(o) if *o == line => covered[i] = true,
                _ if line.trim().is_empty() => {}
                _ => bad(format!(
                    "split {} line {} is not the original line (only blanking is allowed)",
                    s.id,
                    i + 1
                )),
            }
        }
    }
    for (i, line) in lines.iter().enumerate() {
        if !covered[i] && !line.trim().is_empty() {
            bad(format!("line {} is in no split", i + 1));
        }
    }
    for (i, run) in original.case.runs.iter().enumerate() {
        let tier = original.case.run_tier(run);
        let kept = parts
            .iter()
            .any(|s| s.case.runs.iter().any(|r| r == run && s.case.run_tier(r) == tier));
        if !kept {
            bad(format!("run {i} ({}) is in no split unchanged", run.name));
        }
    }
    for (name, sig) in original.case.signatures.iter().flatten() {
        let kept =
            parts.iter().any(|s| s.case.signatures.as_ref().and_then(|m| m.get(name)) == Some(sig));
        if !kept {
            bad(format!("signature {name} is in no split unchanged"));
        }
    }
}

fn is_marked(d: &Diagnostic, marker: &str) -> bool {
    d.severity == Severity::Incomplete && d.message.as_deref().is_some_and(|m| m.contains(marker))
}

/// The status a report with these diagnostics has.
fn status_of(diagnostics: &[Diagnostic]) -> CheckStatus {
    if diagnostics.iter().any(|d| d.severity == Severity::Error) {
        CheckStatus::Rejected
    } else if diagnostics.iter().any(|d| d.severity == Severity::Incomplete) {
        CheckStatus::Incomplete
    } else {
        CheckStatus::Verified
    }
}

/// `spec` is `reference` with at least one incomplete report marked `marker` removed,
/// and nothing else changed.
fn decides(reference: &CheckExpect, spec: &CheckExpect, marker: &str) -> bool {
    let kept: Vec<&Diagnostic> =
        reference.diagnostics.iter().filter(|d| !is_marked(d, marker)).collect();
    kept.len() < reference.diagnostics.len()
        && kept.len() == spec.diagnostics.len()
        && kept.iter().zip(&spec.diagnostics).all(|(r, s)| {
            (r.code.as_str(), r.severity, r.loc) == (s.code.as_str(), s.severity, s.loc)
        })
        && spec.status == status_of(&spec.diagnostics)
}

/// `spec` is `reference` with at least one incomplete ambiguity report turned into an
/// `ambiguous` error at the same place, and nothing else changed.
fn raises_ambiguity(reference: &CheckExpect, spec: &CheckExpect) -> bool {
    let marker = Basis::Ambiguity.incomplete_marker().unwrap_or_default();
    let mut raised = 0;
    let same = reference.diagnostics.len() == spec.diagnostics.len()
        && reference.diagnostics.iter().zip(&spec.diagnostics).all(|(r, s)| {
            if (r.code.as_str(), r.severity, r.loc) == (s.code.as_str(), s.severity, s.loc) {
                true
            } else {
                raised += 1;
                is_marked(r, marker)
                    && (s.code.as_str(), s.severity, s.loc)
                        == (AMBIGUOUS_CODE, Severity::Error, r.loc)
            }
        });
    same && raised > 0 && spec.status == status_of(&spec.diagnostics)
}

fn show_loc(loc: Option<Loc>) -> String {
    loc.map_or_else(|| "nowhere".to_owned(), |l| format!("{}:{}", l.line, l.col))
}

/// A run that spec mode does not execute, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Displaced {
    /// The case.
    pub case: String,
    /// Its index in the case.
    pub index: usize,
    /// Its name.
    pub name: String,
    /// Its tier.
    pub tier: Tier,
    /// Where it went.
    pub to: Displacement,
}

/// Where a displaced run went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Displacement {
    /// Unchanged into split fixtures (one of these ids).
    Moved(Vec<String>),
    /// Superseded by the case's static rejection.
    Rejected,
}

/// What spec mode changed in one case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    /// The overrides' bases, in file order.
    pub bases: Vec<Basis>,
    /// Its citations.
    pub cite: Vec<String>,
    /// Whether it replaced the load expectation.
    pub load: bool,
    /// Whether it replaced the check expectation.
    pub check: bool,
}

/// The corpus as spec mode judges it.
#[derive(Debug)]
pub struct SpecCorpus {
    /// Core cases then splits, sorted by id, with overrides applied.
    pub cases: Vec<LoadedCase>,
    /// Applied overrides by case id.
    pub applied: BTreeMap<String, Applied>,
    /// Runs not executed in spec mode.
    pub displaced: Vec<Displaced>,
}

/// Read the core corpus, the splits and the overrides, validate them, and apply the
/// overrides.
///
/// # Errors
///
/// When a file is unreadable or malformed, or the overrides break a rule of [`validate`].
pub fn open(core_dir: &Path, spec_dir: &Path) -> Result<SpecCorpus, CorpusError> {
    let core = corpus::load(core_dir, &[])?;
    let splits_dir = spec_dir.join("cases");
    let splits = corpus::load(&splits_dir, &[])?;
    let path = spec_dir.join("overrides.json");
    let text = fs::read_to_string(&path).map_err(|error| CorpusError::Io { path, error })?;
    let overrides = Overrides::from_json(&text)
        .map_err(|e| CorpusError::Spec { problems: vec![format!("overrides.json: {e}")] })?;
    let problems = validate(&core, &splits, &overrides);
    if !problems.is_empty() {
        return Err(CorpusError::Spec { problems });
    }
    Ok(apply(core, splits, &overrides))
}

/// Apply validated overrides: replace load and check, drop displaced runs and signatures.
#[must_use]
pub fn apply(core: Vec<LoadedCase>, splits: Vec<LoadedCase>, overrides: &Overrides) -> SpecCorpus {
    let mut by_case: BTreeMap<&str, Vec<&Override>> = BTreeMap::new();
    for o in &overrides.overrides {
        by_case.entry(o.case.as_str()).or_default().push(o);
    }
    let mut applied = BTreeMap::new();
    let mut displaced = Vec::new();
    let mut cases: Vec<LoadedCase> = core.into_iter().chain(splits).collect();
    cases.sort_by(|a, b| a.id.cmp(&b.id));
    for loaded in &mut cases {
        let Some(os) = by_case.get(loaded.id.as_str()) else { continue };
        let mut a = Applied { bases: Vec::new(), cite: Vec::new(), load: false, check: false };
        for o in os {
            let case = &mut loaded.case;
            if let Some(load) = &o.load {
                case.load = load.clone();
            }
            if let Some(check) = &o.check {
                case.check = Some(check.clone());
            }
            if let Some(disposition) = &o.runs {
                let to = match disposition {
                    Disposition::RejectedAtLoad => Displacement::Rejected,
                    Disposition::Split(ids) => Displacement::Moved(ids.clone()),
                };
                for (index, run) in case.runs.iter().enumerate() {
                    displaced.push(Displaced {
                        case: loaded.id.clone(),
                        index,
                        name: run.name.clone(),
                        tier: case.run_tier(run),
                        to: to.clone(),
                    });
                }
                case.runs.clear();
                case.signatures = None;
            }
            a.bases.push(o.basis);
            a.cite
                .extend(o.cite.iter().filter(|c| !a.cite.contains(c)).cloned().collect::<Vec<_>>());
            a.load |= o.load.is_some();
            a.check |= o.check.is_some();
        }
        applied.insert(loaded.id.clone(), a);
    }
    SpecCorpus { cases, applied, displaced }
}

impl SpecCorpus {
    /// Keep the cases (and their bookkeeping) whose id starts with one of `filters`.
    #[must_use]
    pub fn select(mut self, filters: &[String]) -> Self {
        let keep = |id: &str| filters.is_empty() || filters.iter().any(|p| id.starts_with(p));
        self.cases.retain(|c| keep(&c.id));
        self.applied.retain(|id, _| keep(id));
        self.displaced.retain(|d| keep(&d.case));
        self
    }

    /// Run every case. Items whose expectation an override supplies are normative: the
    /// spec's expectation, whatever the tier of the reference case it replaces.
    pub fn run<P, C, R>(
        &self,
        imp: &mut Implementation<P, C, R>,
        settings: Settings,
    ) -> (Vec<CaseReport>, Summary)
    where
        P: Parser,
        C: Checker,
        R: Runtime<P::Program>,
    {
        let (mut reports, _) = run_all_with(imp, &self.cases, settings);
        for r in &mut reports {
            let Some(a) = self.applied.get(&r.id) else { continue };
            for item in &mut r.items {
                let overridden = match item.subject {
                    Subject::Load => a.load,
                    Subject::Check => a.check,
                    _ => false,
                };
                if overridden {
                    item.tier = Tier::Normative;
                }
            }
        }
        let summary = Summary::of(&reports);
        (reports, summary)
    }

    /// The spec-mode bookkeeping: overrides applied and runs displaced.
    #[must_use]
    pub fn render_ledger(&self, verbose: bool) -> String {
        let mut out = String::new();
        let mut bases: BTreeMap<Basis, usize> = BTreeMap::new();
        for b in self.applied.values().flat_map(|a| &a.bases) {
            *bases.entry(*b).or_default() += 1;
        }
        let by_basis: Vec<String> =
            bases.iter().map(|(b, n)| format!("{} {n}", b.as_str())).collect();
        let _ = writeln!(
            out,
            "spec overrides applied: {} ({})",
            self.applied.len(),
            by_basis.join(", ")
        );
        if verbose {
            for (id, a) in &self.applied {
                let what = match (a.load, a.check) {
                    (true, true) => "load+check",
                    (true, false) => "load",
                    _ => "check",
                };
                let bases: Vec<&str> = a.bases.iter().map(|b| b.as_str()).collect();
                let _ =
                    writeln!(out, "  {id}: {what} ({}) {}", bases.join(", "), a.cite.join("; "));
            }
        }
        let count = |moved: bool, tier: Tier| {
            self.displaced
                .iter()
                .filter(|d| matches!(d.to, Displacement::Moved(_)) == moved && d.tier == tier)
                .count()
        };
        let _ = writeln!(
            out,
            "runs moved unchanged to split fixtures: normative {}, legacy {}",
            count(true, Tier::Normative),
            count(true, Tier::Legacy)
        );
        let _ = writeln!(
            out,
            "runs superseded by a static rejection (not executed): normative {}, legacy {}",
            count(false, Tier::Normative),
            count(false, Tier::Legacy)
        );
        for d in self.displaced.iter().filter(|d| d.to == Displacement::Rejected) {
            if verbose || d.tier == Tier::Normative {
                let _ = writeln!(
                    out,
                    "  {} / run {} ({}) [{}]",
                    d.case,
                    d.index,
                    d.name,
                    d.tier.as_str()
                );
            }
        }
        out
    }
}
