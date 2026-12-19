//! `telos-check` behind the seams ([`TelosChecker`], [`CheckedLoad`]) against both
//! corpora. These pin where the Rust checker agrees with the corpus and every place it
//! does not, so a change in either shows up here. `conformance/README.md` explains each
//! group; nothing is executed (no runtime exists).

mod support;

use telos_conformance::check::CHECK_INCOMPLETE;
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
    assert_eq!(pass, 67);
    assert_eq!(
        fail,
        [
            // §5 "Inference and interfaces" 3: a genuinely ambiguous constraint is an
            // error at its source (the prototype reports it incomplete).
            "checker/incomplete-ambiguous-operation",
            // §6.1.8, §6.2, §6.5: setup failures go to the installer, which is checked
            // (the prototype leaves that destination unchecked).
            "checker/incomplete-failing-setup",
            // §8.3.2 inserts the `Ok`: the program is valid under the spec.
            "checker/missing-ok",
            // §8.2: a discarded Result is an error (the prototype warns).
            "checker/unused-result-warning",
            // §6.3, §7: a second resume and an instance escaping its installation are
            // load-time errors (the prototype fails at run time).
            "effects/handlers",
            // §8.3.3: a generic payload's completion is decided at its definition (the
            // prototype decides it at run time and reports it incomplete).
            "failures/intrinsic-errors",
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
        if matches!(
            c.id.as_str(),
            "aliases/type-alias-declaration" | "failures/catch-block" | "patterns/guard"
        ) {
            // Legacy: the prototype rejects every `type` declaration, `catch` and match
            // guards; the spec accepts them (§8.2, §8.4, §2.3.4), so the expected syntax
            // failure does not happen.
            assert!(expects(c, FailureKind::Syntax) && c.case.tier == Tier::Legacy);
            assert!(matches!(load, Verdict::Fail(_)), "{}", c.id);
        } else if expects(c, FailureKind::Syntax) {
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
    assert_eq!(syntax, 8);
    // aliases/pattern-aliases, checker/incomplete-failing-setup,
    // checker/literal-clause-coverage-warning, checker/missing-ok, effects/host-boundary,
    // machines/atm, machines/dispatch, machines/door-complete, machines/tuple-state-answers,
    // machines/tuple-state-counter, patterns/match.
    assert_eq!(loaded, 11);
    // No core case is left incomplete (see `incomplete_checks_stay_pending_and_rows_load`).
    assert_eq!(pending, Vec::<String>::new());
    // The prototype's load-time rejections: all but one at the same location.
    let wrong: Vec<_> = rejected_at_load.iter().filter(|(_, ok)| !ok).map(|(id, _)| id).collect();
    assert_eq!(wrong, ["patterns/mixed-pattern-kinds"]);
    // effects/row-violation among them: its row violation is found at load.
    assert_eq!(rejected_at_load.len(), 24);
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
    // checker/incomplete-ambiguous-operation among them (§5: ambiguous at its source).
    assert_eq!(statically_rejected.len() - legacy.len(), 37);
}

#[test]
fn incomplete_checks_stay_pending_and_rows_load() {
    let cases = support::corpus();
    let find = |id: &str| cases.iter().find(|c| c.id == id).expect("case");
    let load = |id| verdict(&run(find(id), NORMATIVE), &Subject::Load);
    // A receiver whose effect a later function of its group decides: `x.Get` was not
    // checked against it, so the load is pending on the checker, never passed.
    let mut later = support::corpus()
        .into_iter()
        .find(|c| c.id == "checker/incomplete-ambiguous-operation")
        .expect("case");
    let text = "effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x) {\n    let n = x.Get\n    g(x)\n}\nfn g(y: A) -> Int { f(y) }\n";
    later.source = telos_core::Source::new(later.source.name(), text).expect("test input");
    later.case.check = None;
    let v = verdict(&run(&later, NORMATIVE), &Subject::Load);
    assert!(pending_on(&v, CHECK_INCOMPLETE), "{v:?}");
    assert_eq!(load("checker/incomplete-failing-setup"), Verdict::Pass);
    // Its `requires` rows are checked, so the load passes.
    assert_eq!(load("effects/host-boundary"), Verdict::Pass);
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
    // No total: other features add cases and passes. The pinned ids are regressions.
    assert!(pending.is_empty(), "{pending:?}");
    for id in [
        // Records, tagged unions and Option load as the spec says, positive and negative.
        "coverage/option-covered",
        "coverage/option-missing-none",
        "coverage/union-missing-constructor",
        "data/ambiguous-constructor",
        "data/record-duplicate-field",
        "data/record-missing-field",
        "data/record-update-through-let",
        "data/records",
        "data/tagged-unions",
        "data/union-spread-cycle",
        "option/absence-type-mismatch",
        "option/find-name",
        "option/propagation",
        "option/question-on-result",
        "option/question-without-absence-target",
        "option/values",
        // The spec-derived load-time-checking feature passes whole.
        "static/completion-insertion",
        "static/well-typed-script",
        "static/completion-no-insertion-inside-constructor",
        "static/completion-not-in-initializers",
        "static/if-without-else-type",
        "static/operand-type-mismatch",
        "static/unknown-name",
        // Control transfers and numerics (provisional: audit decisions P2, P6, P9).
        "control/reserved-keyword",
        "control/loops",
        "control/break-type-mismatch",
        "control/transfer-without-target",
        "control/boundary-result-mismatch",
        "numerics/division-operand-type",
        // Answer contracts and request descriptions (§5.9, §13.1; provisional
        // completion clause spelling `return(pattern) => body`).
        "contracts/answer-changing-handler",
        "contracts/answer-mismatch",
        "contracts/refutable-completion",
        "descriptions/construct",
        "descriptions/packed",
        "descriptions/hidden-answer",
        "descriptions/explicit-receiver",
        "descriptions/hole",
        "descriptions/match-coverage",
        "generics/rigid-parameter",
        "numerics/division-by-zero",
        "numerics/float",
        "numerics/int-width",
        "numerics/remainder-and-negatives",
        // Interpolation (provisional: audit decision P7).
        "interpolation/basic",
        "interpolation/display",
        "interpolation/escape-and-rejection",
        "interpolation/not-displayable",
        // §7: a second resume is a load-time error.
        "ownership/resume-twice",
        // §9 (provisional API `Task.scope`, `Task.Fork`, `tasks.Fork`, `Join`).
        "concurrency/task-scope",
        "concurrency/child-outlives-capability",
        "concurrency/child-reads-parent-mut",
        "concurrency/exit-from-child",
        "concurrency/handle-escapes-scope",
        "concurrency/scope-escapes-scope",
        // §9.2: handlers with `mut` state are installed per task.
        "concurrency/inherited-mut-handler",
        "concurrency/shared-mut-instance",
        "concurrency/per-task-handlers",
        // §9.4 (provisional result shape: f's value once the owner settles).
        "concurrency/actor",
    ] {
        assert!(pass.iter().any(|p| p == id), "{id}");
    }
    assert!(!fail.iter().any(|f| f.starts_with("concurrency/")), "{fail:?}");
}
