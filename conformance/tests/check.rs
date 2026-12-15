//! `telos-check` behind the seams ([`TelosChecker`], [`CheckedLoad`]) against both
//! corpora. These pin where the Rust checker agrees with the corpus and every place it
//! does not, so a change in either shows up here. `conformance/README.md` explains each
//! group; nothing is executed (no runtime exists).

mod support;

use telos_conformance::check::{CHECK_INCOMPLETE, REQUIREMENT_ROWS};
use telos_conformance::corpus::{self, LoadedCase};
use telos_conformance::extensions::{self, Extensions};
use telos_conformance::format::{FailureKind, LoadOutcome, Tier};
use telos_conformance::{
    CaseReport, CheckedLoad, Component, Implementation, LoadLocations, NoRuntime, Settings,
    Strictness, Subject, SyntaxParser, TelosChecker, Verdict, checked_parser, run_case_with,
};

type Checked = Implementation<SyntaxParser<CheckedLoad>, TelosChecker, NoRuntime>;

fn imp() -> Checked {
    Implementation { parser: checked_parser(), checker: TelosChecker, runtime: NoRuntime }
}

fn run(c: &LoadedCase, settings: Settings) -> CaseReport {
    run_case_with(&mut imp(), c, settings)
}

fn verdict(report: &CaseReport, subject: &Subject) -> Verdict {
    report.items.iter().find(|i| &i.subject == subject).expect("item").verdict.clone()
}

fn expects_ok(c: &LoadedCase) -> bool {
    matches!(c.case.load, LoadOutcome::Ok)
}

fn expects(c: &LoadedCase, kind: FailureKind) -> bool {
    matches!(&c.case.load, LoadOutcome::Failure(f) if f.kind == kind)
}

fn pending_on(v: &Verdict, feature: &str) -> bool {
    matches!(v, Verdict::Pending(p) if p.component == Component::Checker && p.feature.starts_with(feature))
}

const NORMATIVE: Settings =
    Settings { strictness: Strictness::Normative, load_locations: LoadLocations::Pinned };

/// Check items: the report's status and each diagnostic's code, severity and location.
#[test]
fn core_check_reports() {
    let mut fail = Vec::new();
    let mut pass = 0;
    for c in &support::corpus() {
        if c.case.check.is_none() {
            continue;
        }
        match verdict(&run(c, NORMATIVE), &Subject::Check) {
            Verdict::Pass => pass += 1,
            Verdict::Fail(_) => fail.push(c.id.as_str().to_owned()),
            v => panic!("{}: every source with a check parses: {v:?}", c.id),
        }
    }
    assert_eq!(pass, 58);
    assert_eq!(
        fail,
        [
            // A narrower span than the prototype: the name, not the declaration or body.
            "checker/error-type-position",
            "checker/if-branch-mismatch",
            // §8.3.2 inserts the `Ok`: the program is valid under the spec.
            "checker/missing-ok",
            "checker/return-type-mismatch",
            "checker/unknown-type",
            // §8.2: a discarded Result is an error (the prototype warns).
            "checker/unused-result-warning",
            // Requirement rows are not ported (telos-check COVERAGE).
            "effects/row-violation",
            // The generic `raise` tail is incomplete at another position.
            "failures/intrinsic-errors",
            // Other codes for machine patterns.
            "machines/door-alternatives-bind-different-names",
            "machines/door-unknown-state",
        ]
    );
}

/// Load items: static rejection replaces the prototype's load and run behaviour.
#[test]
fn core_loads_through_the_checker() {
    let (mut rejected_at_load, mut statically_rejected, mut pending) =
        (Vec::new(), Vec::new(), Vec::new());
    let (mut loaded, mut syntax) = (0, 0);
    for c in &support::corpus() {
        let report = run(c, NORMATIVE);
        let load = verdict(&report, &Subject::Load);
        // Nothing runs: every signature and run is pending on the runtime or blocked by
        // the load, never passed.
        for item in report.items.iter().filter(|i| i.subject != Subject::Load) {
            if item.subject != Subject::Check {
                assert!(item.verdict != Verdict::Pass, "{}: {:?}", c.id, item.subject);
            }
        }
        if expects(c, FailureKind::Syntax) {
            assert_eq!(load, Verdict::Pass, "{}", c.id);
            syntax += 1;
        } else if let Verdict::Pending(_) = load {
            pending.push(c.id.as_str().to_owned());
        } else if expects(c, FailureKind::Runtime) {
            rejected_at_load.push((c.id.as_str().to_owned(), load == Verdict::Pass));
        } else if load == Verdict::Pass {
            assert!(expects_ok(c));
            loaded += 1;
        } else {
            statically_rejected.push((c.id.as_str().to_owned(), c.case.tier));
        }
    }
    assert_eq!(syntax, 11);
    // checker/literal-clause-coverage-warning, checker/missing-ok, machines/atm,
    // machines/dispatch, machines/door-complete, patterns/match.
    assert_eq!(loaded, 6);
    assert_eq!(
        pending,
        [
            "checker/incomplete-ambiguous-operation",
            "checker/incomplete-failing-setup",
            "effects/host-boundary",
            "effects/row-violation",
        ]
    );
    // The prototype's load-time rejections: all but one at the same location.
    let wrong: Vec<_> = rejected_at_load.iter().filter(|(_, ok)| !ok).map(|(id, _)| id).collect();
    assert_eq!(wrong, ["patterns/mixed-pattern-kinds"]);
    assert_eq!(rejected_at_load.len(), 21);
    // Expected to load; the checker rejects them.
    let legacy: Vec<_> =
        statically_rejected.iter().filter(|(_, t)| *t == Tier::Legacy).map(|(id, _)| id).collect();
    assert_eq!(
        legacy,
        [
            "failures/runtime-defects",
            "machines/door-missing-reply",
            "machines/door-state-is-not-a-variable",
            "machines/door-undeclared-error",
            "machines/door-unexpected-pair",
        ]
    );
    assert_eq!(statically_rejected.len() - legacy.len(), 36);
}

#[test]
fn incomplete_and_requirement_rows_stay_pending() {
    let cases = support::corpus();
    let find = |id: &str| cases.iter().find(|c| c.id == id).expect("case");
    let load = |id| verdict(&run(find(id), NORMATIVE), &Subject::Load);
    assert!(pending_on(&load("checker/incomplete-failing-setup"), CHECK_INCOMPLETE));
    assert!(pending_on(&load("effects/host-boundary"), REQUIREMENT_ROWS));
}

/// Extension negatives are static rejections (`loc: null` is not pinned yet).
#[test]
fn extension_loads_through_the_checker() {
    let ext = Extensions::open(&extensions::default_dir()).expect("the index loads");
    let cases = corpus::load(&ext.cases_dir(), &[]).expect("extension cases decode");
    let settings = Settings {
        strictness: Strictness::Normative,
        load_locations: LoadLocations::UnpinnedWhenNull,
    };
    let (mut pass, mut fail, mut pending) = (Vec::new(), Vec::new(), Vec::new());
    for c in &cases {
        let id = c.id.as_str().to_owned();
        match verdict(&run(c, settings), &Subject::Load) {
            Verdict::Pass => pass.push(id),
            Verdict::Fail(_) => fail.push(id),
            Verdict::Pending(_) => pending.push(id),
        }
    }
    assert_eq!((pass.len(), fail.len()), (21, 58));
    assert_eq!(pending, ["durability/deterministic-requests"]);
    for id in [
        // The spec-derived load-time-checking feature passes whole.
        "static/completion-insertion",
        "static/well-typed-script",
        "static/completion-no-insertion-inside-constructor",
        "static/completion-not-in-initializers",
        "static/if-without-else-type",
        "static/operand-type-mismatch",
        "static/unknown-name",
    ] {
        assert!(pass.iter().any(|p| p == id), "{id}");
    }
    for id in [
        // The parser takes `while` as a name; the checker finds nothing wrong.
        "control/reserved-keyword",
        // Continuation ownership is not checked.
        "ownership/resume-twice",
        // `Task` is not a built-in yet.
        "concurrency/task-scope",
    ] {
        assert!(fail.iter().any(|f| f == id), "{id}");
    }
}
