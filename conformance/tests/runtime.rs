//! The `telos` façade behind the runner ([`TelosRuntime`]) against both corpora.
//!
//! Totals move as the corpus and the crates grow, so these tests do not count. They
//! pin two invariants over every case and the exact verdict of the runs the façade
//! supports today:
//!
//! - no signature or run fails in a case whose load passes: every executed run agrees
//!   with the corpus, and a run that fails does so only because its load did (a static
//!   rejection, judged by `tests/check.rs`);
//! - whatever the façade cannot run is pending with a reason (unchecked requirement
//!   rows, an incomplete check, requirements not established), never a failure and
//!   never a fallback to the TypeScript reference.

use telos_conformance::check::{CHECK_INCOMPLETE, REQUIREMENT_ROWS};
use telos_conformance::corpus::{self, LoadedCase};
use telos_conformance::spec;
use telos_conformance::{
    CaseReport, CheckedLoad, Component, Implementation, LoadLocations, Settings, Strictness,
    Subject, SyntaxParser, TelosChecker, TelosRuntime, Verdict, checked_parser, run_case_with,
};

type Telos = Implementation<SyntaxParser<CheckedLoad>, TelosChecker, TelosRuntime>;

fn imp() -> Telos {
    Implementation {
        parser: checked_parser(),
        checker: TelosChecker,
        runtime: TelosRuntime::default(),
    }
}

const NORMATIVE: Settings =
    Settings { strictness: Strictness::Normative, load_locations: LoadLocations::Pinned };

fn core() -> Vec<LoadedCase> {
    corpus::load(&corpus::default_dir(), &[]).expect("the corpus loads")
}

fn spec_reports() -> Vec<CaseReport> {
    let corpus = spec::open(&corpus::default_dir(), &spec::default_dir()).expect("opens");
    corpus.run(&mut imp(), NORMATIVE).0
}

fn core_reports() -> Vec<CaseReport> {
    core().iter().map(|c| run_case_with(&mut imp(), c, NORMATIVE)).collect()
}

fn executes(subject: &Subject) -> bool {
    matches!(subject, Subject::Signature(_) | Subject::Run { .. })
}

/// Why `verdict` is an acceptable pending for an executed item.
fn known_pending(verdict: &Verdict) -> bool {
    let Verdict::Pending(p) = verdict else { return true };
    match p.component {
        Component::Checker => {
            p.feature.starts_with(CHECK_INCOMPLETE) || p.feature == REQUIREMENT_ROWS
        }
        Component::Runtime => p.feature.starts_with("The requirements of "),
        Component::Parser => false,
    }
}

fn check_invariants(reports: &[CaseReport]) {
    let mut problems = Vec::new();
    for report in reports {
        let load = report.items.iter().find(|i| i.subject == Subject::Load);
        let loaded = load.is_none_or(|i| !matches!(i.verdict, Verdict::Fail(_)));
        for item in report.items.iter().filter(|i| executes(&i.subject)) {
            if loaded && matches!(item.verdict, Verdict::Fail(_)) {
                problems.push(format!("{} {:?}: {:?}", report.id, item.subject, item.verdict));
            }
            if !known_pending(&item.verdict) {
                problems.push(format!("{} {:?}: {:?}", report.id, item.subject, item.verdict));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn executed_items_agree_with_the_reference_corpus() {
    check_invariants(&core_reports());
}

#[test]
fn executed_items_agree_with_the_spec_corpus() {
    check_invariants(&spec_reports());
}

fn run_verdict<'a>(report: &'a CaseReport, name: &str) -> &'a Verdict {
    report
        .items
        .iter()
        .find(|i| matches!(&i.subject, Subject::Run { name: n, .. } if n == name))
        .map(|i| &i.verdict)
        .unwrap_or_else(|| panic!("{}: no run {name}", report.id))
}

/// `patterns/match` runs pure entries (literals, tuples, host-built `Ok` and `Err`
/// arguments, nested error patterns, a located run-time defect) and entries that
/// install handlers or use machines: all of them pass.
#[test]
fn match_runs_pass_with_handlers_and_machines() {
    for reports in [core_reports(), spec_reports()] {
        let report = reports.iter().find(|r| r.id == "patterns/match").expect("case");
        for name in [
            "first matching arm; Int, String, Bool, tuple and () patterns",
            "matching a captured Result with nested error patterns",
            "a host-built Ok matches",
            "a host-built Err of a declared error matches",
            "an unlisted error is a defect at run time",
            "the scrutinee is evaluated once, before any arm",
            "() in arms, impl arguments and machine states",
        ] {
            assert_eq!(run_verdict(report, name), &Verdict::Pass, "{name}");
        }
    }
}

/// Machines run through the façade with the checker's completions, host effects
/// included: every run of `machines/atm` passes in both corpora.
#[test]
fn machine_runs_pass() {
    for reports in [core_reports(), spec_reports()] {
        let report = reports.iter().find(|r| r.id == "machines/atm").expect("case");
        let runs: Vec<_> =
            report.items.iter().filter(|i| matches!(i.subject, Subject::Run { .. })).collect();
        assert!(runs.len() >= 6);
        for item in runs {
            assert_eq!(item.verdict, Verdict::Pass, "{:?}", item.subject);
        }
    }
}

/// The spec splits of `calls/direct-calls` hold pure host-call runs (arity, argument
/// types, missing entries), but the program declares effects and writes `requires`
/// rows, which `telos-check` does not check yet: the load stays pending, so nothing
/// runs. When rows are checked this test must change to expect those runs to pass.
#[test]
fn typed_splits_with_requirement_rows_wait_for_the_row_check() {
    let reports = spec_reports();
    let report = reports.iter().find(|r| r.id == "calls/direct-calls/typed").expect("split");
    let load = report.items.iter().find(|i| i.subject == Subject::Load).expect("load");
    assert!(
        matches!(&load.verdict, Verdict::Pending(p) if p.feature == REQUIREMENT_ROWS),
        "{:?}",
        load.verdict
    );
}
