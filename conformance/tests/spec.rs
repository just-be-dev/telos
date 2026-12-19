//! Spec mode (`conformance/spec`): the overrides validate, cannot be bent to mask a
//! discrepancy, change only what they declare, and leave every known Rust/spec
//! discrepancy visible. See `conformance/spec/README.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use telos_conformance::corpus::{self, LoadedCase};
use telos_conformance::format::{CheckStatus, Failure, FailureKind, LoadOutcome, Loc, Tier};
use telos_conformance::spec::{self, Basis, Displacement, Disposition, Overrides};
use telos_conformance::{
    CaseReport, CheckedLoad, Implementation, NoRuntime, Settings, Strictness, Subject,
    SyntaxParser, TelosChecker, Verdict, checked_parser, run_all_with,
};

type Checked = Implementation<SyntaxParser<CheckedLoad>, TelosChecker, NoRuntime>;

fn imp() -> Checked {
    Implementation { parser: checked_parser(), checker: TelosChecker, runtime: NoRuntime }
}

struct Inputs {
    core: Vec<LoadedCase>,
    splits: Vec<LoadedCase>,
    overrides: Overrides,
}

fn inputs() -> Inputs {
    let dir = spec::default_dir();
    let text = fs::read_to_string(dir.join("overrides.json")).expect("overrides.json");
    Inputs {
        core: corpus::load(&corpus::default_dir(), &[]).expect("core corpus"),
        splits: corpus::load(&dir.join("cases"), &[]).expect("split fixtures"),
        overrides: Overrides::from_json(&text).expect("decodes"),
    }
}

impl Inputs {
    fn problems(&self) -> Vec<String> {
        spec::validate(&self.core, &self.splits, &self.overrides)
    }

    fn entry(&mut self, id: &str) -> &mut spec::Override {
        self.overrides.overrides.iter_mut().find(|o| o.case == id).expect("override")
    }

    fn entry_of(&mut self, id: &str, basis: Basis) -> &mut spec::Override {
        self.overrides
            .overrides
            .iter_mut()
            .find(|o| o.case == id && o.basis == basis)
            .expect("override")
    }

    fn split(&mut self, id: &str) -> &mut LoadedCase {
        self.splits.iter_mut().find(|c| c.id == id).expect("split")
    }

    /// Validation of a mutated copy must report `rule` for `case`.
    fn rejects(&self, case: &str, rule: &str) {
        let problems = self.problems();
        assert!(
            problems.iter().any(|p| p.starts_with(case) && p.contains(rule)),
            "expected {case}: …{rule}…, got {problems:#?}"
        );
    }
}

const fn located(line: u32, col: u32) -> LoadOutcome {
    LoadOutcome::Failure(Failure {
        kind: FailureKind::Runtime,
        loc: Some(Loc { line, col }),
        message: None,
    })
}

#[test]
fn the_overrides_are_valid_and_narrow() {
    let i = inputs();
    assert_eq!(i.problems(), Vec::<String>::new());
    let mut bases: BTreeMap<Basis, usize> = BTreeMap::new();
    for o in &i.overrides.overrides {
        *bases.entry(o.basis).or_default() += 1;
    }
    assert_eq!(
        bases,
        BTreeMap::from([
            (Basis::LoadTimeTyping, 49),
            (Basis::Completion, 1),
            (Basis::DiscardedResult, 1),
            (Basis::Ambiguity, 1),
            (Basis::InstallationFailure, 1),
            (Basis::GenericCompletion, 3),
            (Basis::StaticOwnership, 3),
        ])
    );
    assert_eq!(i.splits.len(), 15);
    // Nothing but load and check can be overridden: runtime expectations stay the
    // reference's (or move unchanged to a split).
    let sneaky = r#"{"format":"telos-spec-overrides/1","overrides":[{"case":"calls/pipes",
        "basis":"load-time-typing","cite":["§2"],"reason":"r","signatures":{}}]}"#;
    assert!(Overrides::from_json(sneaky).is_err());
}

#[test]
fn an_override_needs_a_citation_and_a_reason() {
    let mut i = inputs();
    i.entry("checker/arity").cite.clear();
    i.entry("checker/arity").reason.clear();
    i.rejects("checker/arity", "cites no spec section");
    i.rejects("checker/arity", "gives no reason");
    let mut i = inputs();
    i.entry("checker/arity").cite = vec!["the reference does this".into()];
    i.rejects("checker/arity", "cites no spec section");
}

/// The location of a static rejection comes from the reference checker's normative report,
/// never from the Rust checker: moving it to where `telos-check` reports fails validation.
#[test]
fn a_static_rejection_agrees_with_the_reference_check() {
    let mut i = inputs();
    // telos-check reports if-branch-mismatch at 1:35; the reference at 1:17.
    i.entry("checker/if-branch-mismatch").load = Some(located(1, 35));
    i.rejects("checker/if-branch-mismatch", "the reference check's first error is at 1:17");

    // A mixed case rejects at its first ill-typed split.
    let mut i = inputs();
    i.entry("calls/direct-calls").load = Some(located(77, 6));
    i.rejects("calls/direct-calls", "first ill-typed split is rejected at 75:23");
}

/// `aliases/pattern-aliases` is rejected by `telos-check` (an `unreachable` false
/// positive); with no reference check to back it, an override blessing that is refused.
#[test]
fn no_override_without_reference_support() {
    let mut i = inputs();
    let mut o = i.entry("checker/arity").clone();
    o.case = "aliases/pattern-aliases".into();
    o.load = Some(located(11, 9));
    o.runs = Some(Disposition::RejectedAtLoad);
    i.overrides.overrides.push(o);
    i.rejects("aliases/pattern-aliases", "no reference check");
}

#[test]
fn an_override_must_change_its_expectation_and_fit_its_basis() {
    // A no-op check override.
    let mut i = inputs();
    let reference = i.core.iter().find(|c| c.id == "checker/missing-ok").expect("test input");
    let same = reference.case.check.clone();
    i.entry("checker/missing-ok").check = same;
    i.rejects("checker/missing-ok", "a no-op override");

    // Completion cannot reject, and cannot touch the load.
    let mut i = inputs();
    i.entry("checker/missing-ok").load = Some(located(2, 26));
    i.rejects("checker/missing-ok", "completion turns a reference rejection");

    // Load-time typing cannot rewrite a check report.
    let mut i = inputs();
    let check = i.entry("checker/missing-ok").check.clone();
    let arity = i.entry("checker/arity");
    arity.check = check;
    i.rejects("checker/arity", "load-time typing leaves the check report alone");

    // A discarded result raises exactly the reference warning.
    let mut i = inputs();
    let o = i.entry("checker/unused-result-warning");
    o.check.as_mut().expect("test input").diagnostics[0].code = "something-else".into();
    i.rejects("checker/unused-result-warning", "discarded result raises the reference warning");

    // A static rejection is a located runtime-kind load failure.
    let mut i = inputs();
    i.entry("checker/arity").load =
        Some(LoadOutcome::Failure(Failure { kind: FailureKind::Syntax, loc: None, message: None }));
    i.rejects("checker/arity", "kind runtime");
    i.rejects("checker/arity", "is located");
}

/// The bases that decide what the reference leaves `incomplete` only touch the
/// reference's incomplete reports of their own kind, in place.
#[test]
fn deciding_an_incomplete_report_changes_only_that_report() {
    // Ambiguity: the error stays where the reference reported the ambiguity, and the
    // load fails there.
    let mut i = inputs();
    let o = i.entry("checker/incomplete-ambiguous-operation");
    o.check.as_mut().expect("test input").diagnostics[0].loc = Some(Loc { line: 5, col: 11 });
    o.load = Some(located(5, 11));
    i.rejects("checker/incomplete-ambiguous-operation", "ambiguity raises");
    let mut i = inputs();
    i.entry("checker/incomplete-ambiguous-operation").load = Some(located(1, 1));
    i.rejects("checker/incomplete-ambiguous-operation", "rejects the load at the first");
    // Only an ambiguity report can be raised: not the failing setup's.
    let mut i = inputs();
    let mut o = i.entry("checker/incomplete-ambiguous-operation").clone();
    o.case = "checker/incomplete-failing-setup".into();
    i.overrides.overrides.retain(|x| x.case != o.case);
    i.overrides.overrides.push(o);
    i.rejects("checker/incomplete-failing-setup", "ambiguity raises");

    // Installation failure and generic completion: drop the marked incomplete reports,
    // keep every other report, leave the load alone.
    let mut i = inputs();
    let o = i.entry_of("failures/intrinsic-errors", Basis::GenericCompletion);
    o.check.as_mut().expect("test input").diagnostics.clear();
    o.check.as_mut().expect("test input").status = CheckStatus::Verified;
    i.rejects("failures/intrinsic-errors", "generic-completion removes");
    let mut i = inputs();
    i.entry("checker/incomplete-failing-setup").load = Some(located(5, 13));
    i.rejects("checker/incomplete-failing-setup", "with the load left alone");
    let mut i = inputs();
    i.entry("checker/incomplete-failing-setup").basis = Basis::GenericCompletion;
    i.rejects("checker/incomplete-failing-setup", "generic-completion removes");
    // The status follows the reports that are left.
    let mut i = inputs();
    let o = i.entry("failures/intrinsic-errors/typed");
    o.check.as_mut().expect("test input").status = CheckStatus::Incomplete;
    i.rejects("failures/intrinsic-errors/typed", "generic-completion removes");
}

/// Two overrides of one case replace different parts; a load-time rejection may move
/// a reference load rejection only to the reference check's first error.
#[test]
fn overrides_of_one_case_do_not_overlap() {
    let mut i = inputs();
    let mut o = i.entry_of("failures/intrinsic-errors", Basis::GenericCompletion).clone();
    o.basis = Basis::Completion;
    i.overrides.overrides.push(o);
    i.rejects("failures/intrinsic-errors", "two overrides replace the same part");

    // Not where the reference loader rejects it, nor anywhere but the check's error.
    let mut i = inputs();
    i.entry("patterns/mixed-pattern-kinds").load = Some(located(2, 5));
    i.rejects("patterns/mixed-pattern-kinds", "the reference check's first error is at 4:9");
    let mut i = inputs();
    i.entry("patterns/mixed-pattern-kinds").load = Some(located(5, 9));
    i.rejects("patterns/mixed-pattern-kinds", "the reference check's first error is at 4:9");
}

#[test]
fn every_displaced_run_is_accounted_for() {
    // A failing spec load must say where the runs go.
    let mut i = inputs();
    i.entry("failures/runtime-defects").runs = None;
    i.rejects("failures/runtime-defects", "must say where its runs go");

    // A split that drops or changes a run is refused.
    let mut i = inputs();
    i.split("calls/pipes/typed").case.runs.pop();
    i.rejects("calls/pipes", "is in no split unchanged");
    let mut i = inputs();
    let run = &mut i.split("calls/direct-calls/typed").case.runs[0];
    run.tier = Some(Tier::Legacy);
    i.rejects("calls/direct-calls", "run 0 (a call runs now, a callback repeats) is in no split");

    // A signature too.
    let mut i = inputs();
    i.split("calls/pipes/typed").case.signatures = None;
    i.rejects("calls/pipes", "signature flow is in no split unchanged");

    // A split may only blank lines of the original, and together they cover it.
    let mut i = inputs();
    let s = i.split("machines/instances/typed");
    let text = s.source.text().replacen("Off, Flip => On", "Off, Flip => Off", 1);
    s.source = telos_core::Source::new(s.source.name(), text).expect("test input");
    i.rejects("machines/instances", "line 80 is not the original line");
    let mut i = inputs();
    let s = i.split("machines/instances/private-state");
    let text = s.source.text().replacen("fn private_state() { On }", "", 1);
    s.source = telos_core::Source::new(s.source.name(), text).expect("test input");
    i.rejects("machines/instances", "line 96 is in no split");

    // An unlisted split, and a listed one that is missing.
    let mut i = inputs();
    let Some(Disposition::Split(ids)) = &mut i.entry("calls/pipes").runs else { panic!() };
    ids.retain(|id| !id.ends_with("overfull"));
    ids.push("calls/pipes/elsewhere".into());
    i.rejects("calls/pipes/overfull", "a split no override lists");
    i.rejects("calls/pipes", "split calls/pipes/elsewhere does not exist");

    // A disposition where nothing is displaced.
    let mut i = inputs();
    i.entry("checker/arity").runs = Some(Disposition::RejectedAtLoad);
    i.rejects("checker/arity", "nothing is displaced");
}

fn reports(r: &[CaseReport]) -> BTreeMap<(String, String), (Tier, Verdict)> {
    r.iter()
        .flat_map(|c| {
            c.items
                .iter()
                .map(|i| ((c.id.clone(), i.subject.to_string()), (i.tier, i.verdict.clone())))
        })
        .collect()
}

/// Spec mode changes only the items its overrides declare; every other reference item
/// keeps its tier and verdict, and every reference item is still judged or accounted for.
#[test]
fn spec_mode_changes_only_what_it_declares() {
    let i = inputs();
    let (reference, _) = run_all_with(&mut imp(), &i.core, Settings::from(Strictness::Normative));
    let corpus = spec::open(&corpus::default_dir(), &spec::default_dir()).expect("opens");
    let (spec_reports, _) = corpus.run(&mut imp(), Settings::from(Strictness::Normative));
    let before = reports(&reference);
    let after = reports(&spec_reports);
    let displaced: BTreeSet<(String, String)> = corpus
        .displaced
        .iter()
        .map(|d| (d.case.clone(), format!("run {} ({})", d.index, d.name)))
        .collect();
    let split_ids: BTreeSet<&str> = i.splits.iter().map(|c| c.id.as_str()).collect();

    let mut changed = BTreeSet::new();
    for (key, was) in &before {
        let (id, subject) = key;
        let applied = corpus.applied.get(id);
        let declared = applied
            .is_some_and(|a| (subject == "load" && a.load) || (subject == "check" && a.check));
        match after.get(key) {
            Some(now) if now == was => {}
            Some(now) => {
                assert!(declared, "{id} {subject} changed without an override: {was:?} -> {now:?}");
                assert_eq!(now.0, Tier::Normative, "{id} {subject}: overrides are normative");
                changed.insert(key.clone());
            }
            None => {
                let signature_of_moved = subject.starts_with("signature ")
                    && corpus.displaced.iter().any(|d| &d.case == id);
                assert!(
                    displaced.contains(key) || signature_of_moved,
                    "{id} {subject} vanished from spec mode"
                );
            }
        }
    }
    // Spec mode adds only the split fixtures.
    for (id, _) in after.keys().filter(|k| !before.contains_key(*k)) {
        assert!(split_ids.contains(id.as_str()), "{id}: new in spec mode");
    }
    // Every load or check an override declares is judged against it (changed or not).
    let declared: usize =
        corpus.applied.values().map(|a| usize::from(a.load) + usize::from(a.check)).sum();
    assert_eq!(declared, 63);
    let unchanged: Vec<&(String, String)> = before
        .keys()
        .filter(|(id, s)| {
            corpus
                .applied
                .get(id)
                .is_some_and(|a| (s == "load" && a.load) || (s == "check" && a.check))
        })
        .filter(|k| !changed.contains(*k))
        .collect();
    // 14 of the 63 belong to split fixtures, which reference mode does not run; each of
    // the other 49 changes its verdict.
    assert!(unchanged.is_empty(), "{unchanged:#?}");
    assert_eq!(changed.len(), 49);
}

/// The discrepancies spec mode leaves visible, by case and item. Fixing one changes
/// this list on purpose.
#[test]
fn spec_mode_keeps_the_known_discrepancies_visible() {
    let corpus = spec::open(&corpus::default_dir(), &spec::default_dir()).expect("opens");
    let (reports, summary) = corpus.run(&mut imp(), Settings::from(Strictness::Normative));
    let mut failing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in &reports {
        for item in &r.items {
            if item.tier == Tier::Normative && matches!(item.verdict, Verdict::Fail(_)) {
                let subject = match &item.subject {
                    Subject::Run { .. } => "runs".to_owned(),
                    s => s.to_string(),
                };
                let entry = failing.entry(r.id.clone()).or_default();
                if !entry.contains(&subject) {
                    entry.push(subject);
                }
            }
        }
    }
    // None is left: every normative item of the checker passes or is pending.
    assert_eq!(failing, BTreeMap::new());
    assert_eq!(summary.cases, 103);
    assert_eq!(
        (summary.normative.pass, summary.normative.fail, summary.normative.pending),
        (183, 0, 93)
    );
    // Legacy aliases/type-alias-declaration, failures/catch-block and patterns/guard
    // expect the prototype's rejection of `type` declarations, `catch` and match guards;
    // telos-check accepts them, as their quirks say a conforming implementation should.
    assert_eq!((summary.legacy.pass, summary.legacy.fail, summary.legacy.pending), (5, 3, 1));
    // Nothing runs, so no run passes in either mode.
    assert_eq!(summary.normative_runs.pass + summary.legacy_runs.pass, 0);

    // Four normative runs expect a runtime failure of an ill-typed function, a second
    // resume or an escaped instance reference; under the spec the program never loads,
    // and their split's load item checks that instead.
    let rejected: Vec<&str> = corpus
        .displaced
        .iter()
        .filter(|d| d.to == Displacement::Rejected && d.tier == Tier::Normative)
        .map(|d| d.case.as_str())
        .collect();
    assert_eq!(
        rejected,
        [
            "calls/direct-calls/invalid-partial",
            "calls/pipes/overfull",
            "effects/handlers/escaped-reference",
            "effects/handlers/resume-twice",
        ]
    );
    for id in rejected {
        let r = reports.iter().find(|r| r.id == id).expect("test input");
        assert_eq!(r.items[0].subject, Subject::Load);
        assert_eq!(r.items[0].verdict, Verdict::Pass, "{id}");
    }
}

#[test]
fn completion_and_discarded_result_overrides_hold() {
    let corpus = spec::open(&corpus::default_dir(), &spec::default_dir()).expect("opens");
    let case = |id: &str| corpus.cases.iter().find(|c| c.id == id).expect("test input");
    let ok = case("checker/missing-ok");
    assert_eq!(ok.case.load, LoadOutcome::Ok);
    assert_eq!(ok.case.check.as_ref().expect("test input").status, CheckStatus::Verified);
    let discarded = case("checker/unused-result-warning");
    assert_eq!(discarded.case.load, located(3, 10));
    assert_eq!(discarded.case.check.as_ref().expect("test input").status, CheckStatus::Rejected);
    let (reports, _) = corpus
        .select(&["checker/missing-ok".into(), "checker/unused-result-warning".into()])
        .run(&mut imp(), Settings::from(Strictness::Normative));
    for r in &reports {
        for item in &r.items {
            assert_eq!(item.verdict, Verdict::Pass, "{} {}", r.id, item.subject);
        }
    }
}
