//! The runner against the oracle (answers from the case itself): every case passes, and
//! synthetic mismatches are reported at the right path, in the right tier.

mod support;

use support::{Quirks, corpus, find, mutate, oracle};
use telos_conformance::corpus::LoadedCase;
use telos_conformance::format::{
    CheckStatus, Exchange, FailureKind, IntText, LoadOutcome, Loc, Mode, Outcome, Request, Tier,
    Value,
};
use telos_conformance::{
    CaseReport, Component, Failed, Implementation, Item, NoChecker, NoRuntime, Parser, Pending,
    Policy, Step, Strictness, Subject, Summary, Verdict, run_case,
};
use telos_core::{Source, Span};

fn judge(expected: &LoadedCase, oracle_of: &LoadedCase, quirks: Quirks) -> CaseReport {
    run_case(&mut oracle(&oracle_of.case, quirks), expected, Strictness::Informative)
}

/// The paths of every mismatch in `report`.
fn paths(report: &CaseReport) -> Vec<String> {
    report
        .items
        .iter()
        .flat_map(|i| match &i.verdict {
            Verdict::Fail(ms) => ms.iter().map(|m| m.path.clone()).collect(),
            _ => Vec::new(),
        })
        .collect()
}

fn item<'a>(report: &'a CaseReport, subject: &Subject) -> &'a Item {
    report.items.iter().find(|i| &i.subject == subject).expect("item present")
}

/// The index of the first run in `case` matching `pred`.
fn run_where(c: &LoadedCase, pred: impl Fn(&telos_conformance::format::Run) -> bool) -> usize {
    c.case.runs.iter().position(pred).expect("a matching run")
}

#[test]
fn every_case_passes_against_its_oracle_informatively() {
    let cases = corpus();
    let reports: Vec<CaseReport> = cases.iter().map(|c| judge(c, c, Quirks::default())).collect();
    for r in &reports {
        assert!(r.items.iter().all(|i| i.verdict == Verdict::Pass), "{}: {:?}", r.id, r.items);
    }
    let s = Summary::of(&reports);
    assert_eq!((s.normative_runs.pass, s.legacy_runs.pass), (77, 21));
    assert!(s.passes(Policy::Strict));
}

#[test]
fn a_changed_value_is_a_normative_failure() {
    let cases = corpus();
    let c = find(&cases, "calls/direct-calls");
    let i = run_where(c, |r| {
        r.mode == Mode::Call && matches!(r.expect, Outcome::Value { value: Value::Int(_), .. })
    });
    let bad = mutate(c, |case| {
        if let Outcome::Value { value, .. } = &mut case.runs[i].expect {
            *value = Value::Int(IntText::new("123456789012345678901234567890").expect("int"));
        }
    });
    let report = judge(&bad, c, Quirks::default());
    assert_eq!(paths(&report), [format!("$.runs[{i}].expect.value.int")]);
    let s = Summary::of(&[report]);
    assert_eq!(s.normative.fail, 1);
    assert!(!s.passes(Policy::Lenient));
}

#[test]
fn a_shifted_column_fails_on_the_column() {
    let cases = corpus();
    let c = cases
        .iter()
        .find(|c| {
            c.case.runs.iter().any(|r| matches!(&r.expect, Outcome::Failure(f) if f.loc.is_some()))
        })
        .expect("a located runtime failure");
    let i = run_where(c, |r| matches!(&r.expect, Outcome::Failure(f) if f.loc.is_some()));
    let bad = mutate(c, |case| {
        if let Outcome::Failure(f) = &mut case.runs[i].expect {
            f.loc = f.loc.map(|l| Loc { line: l.line, col: l.col + 1 });
        }
    });
    assert_eq!(
        paths(&judge(&bad, c, Quirks::default())),
        [format!("$.runs[{i}].expect.failure.loc.col")]
    );
}

#[test]
fn messages_only_matter_in_informative_mode() {
    let cases = corpus();
    let c = find(&cases, "effects/host-boundary");
    let i = run_where(c, |r| matches!(&r.expect, Outcome::Failure(f) if f.message.is_some()));
    let bad = mutate(c, |case| {
        if let Outcome::Failure(f) = &mut case.runs[i].expect {
            f.message = Some("reworded".into());
        }
    });
    let normative = run_case(&mut oracle(&c.case, Quirks::default()), &bad, Strictness::Normative);
    assert!(paths(&normative).is_empty());
    assert_eq!(
        paths(&judge(&bad, c, Quirks::default())),
        [format!("$.runs[{i}].expect.failure.message")]
    );
}

#[test]
fn a_wrong_request_argument_is_reported_in_the_script() {
    let cases = corpus();
    let c = find(&cases, "calls/direct-calls");
    let i = run_where(c, |r| r.mode == Mode::Start && !r.script.as_ref().is_none_or(Vec::is_empty));
    let bad = mutate(c, |case| {
        if let Some(Exchange::Resume { request, .. }) =
            case.runs[i].script.as_mut().and_then(|s| s.first_mut())
        {
            request.op = "other".into();
        }
    });
    assert_eq!(
        paths(&judge(&bad, c, Quirks::default())),
        [format!("$.runs[{i}].script[0].request.op")]
    );
}

#[test]
fn a_script_longer_than_the_execution_fails_without_panicking() {
    let cases = corpus();
    let c = find(&cases, "calls/direct-calls");
    let i = run_where(c, |r| r.mode == Mode::Start);
    let n = c.case.runs[i].script.as_ref().map_or(0, Vec::len);
    let bad = mutate(c, |case| {
        case.runs[i].script.get_or_insert_with(Vec::new).push(Exchange::Resume {
            request: Request { effect: "Io".into(), op: "more".into(), args: vec![] },
            resume: Value::Unit,
        });
    });
    let report = judge(&bad, c, Quirks::default());
    assert_eq!(paths(&report), [format!("$.runs[{i}].script[{n}].request")]);
    let Verdict::Fail(ms) =
        &item(&report, &Subject::Run { index: i, name: c.case.runs[i].name.clone() }).verdict
    else {
        panic!("run fails");
    };
    assert!(ms[0].observed.contains("execution ended"), "{}", ms[0]);
}

#[test]
fn reusable_tokens_are_caught() {
    let cases = corpus();
    let c = find(&cases, "effects/host-boundary");
    let reuses: Vec<usize> = (0..c.case.runs.len())
        .filter(|&i| {
            c.case.runs[i].script.iter().flatten().any(|e| matches!(e, Exchange::Reuse { .. }))
        })
        .collect();
    assert_eq!(reuses.len(), 3, "resume-resume, resume-cancel and cancel-resume");
    let report = judge(c, c, Quirks { reusable_tokens: true, ..Quirks::default() });
    let failing: Vec<usize> = report
        .items
        .iter()
        .filter_map(|i| match (&i.subject, &i.verdict) {
            (Subject::Run { index, .. }, Verdict::Fail(ms)) => {
                assert!(ms.iter().any(|m| m.observed == "reusing the token succeeded"), "{ms:?}");
                Some(*index)
            }
            _ => None,
        })
        .collect();
    assert_eq!(failing, reuses);
}

#[test]
fn checker_diagnostics_are_compared_by_code_severity_and_loc() {
    let cases = corpus();
    let c = cases
        .iter()
        .find(|c| c.case.check.as_ref().is_some_and(|k| k.diagnostics.len() >= 2))
        .expect("a check with two diagnostics");
    let bad = mutate(c, |case| {
        let check = case.check.as_mut().expect("check");
        check.diagnostics[0].code = "made-up".into();
        check.diagnostics.pop();
        check.status = CheckStatus::Verified;
    });
    let report = judge(&bad, c, Quirks::default());
    let n = c.case.check.as_ref().map_or(0, |k| k.diagnostics.len()) - 1;
    assert_eq!(
        paths(&report),
        // Keys in JSON order of serde_json's sorted maps: diagnostics before status.
        [
            "$.check.diagnostics[0].code".to_owned(),
            format!("$.check.diagnostics[{n}]"),
            "$.check.status".to_owned()
        ]
    );
    assert_eq!(item(&report, &Subject::Check).tier, c.case.tier);
}

#[test]
fn legacy_divergences_do_not_fail_the_corpus() {
    let cases = corpus();
    let c = cases
        .iter()
        .find(|c| {
            c.case.runs.iter().any(|r| c.case.run_tier(r) == Tier::Legacy && r.mode == Mode::Call)
        })
        .expect("a legacy call");
    let i = run_where(c, |r| c.case.run_tier(r) == Tier::Legacy && r.mode == Mode::Call);
    let bad = mutate(c, |case| {
        case.runs[i].expect = Outcome::Value { value: Value::Unit, display: None }
    });
    let s = Summary::of(&[judge(&bad, c, Quirks::default())]);
    assert_eq!((s.legacy_runs.fail, s.normative.fail), (1, 0));
    assert!(s.passes(Policy::Lenient));
    assert!(s.passes(Policy::Strict));
}

#[test]
fn a_program_that_does_not_load_fails_its_runs() {
    let cases = corpus();
    let c = find(&cases, "calls/direct-calls");
    let report = judge(c, c, Quirks { fail_load: true, ..Quirks::default() });
    assert!(matches!(item(&report, &Subject::Load).verdict, Verdict::Fail(_)));
    for r in report.runs() {
        let Verdict::Fail(ms) = &r.verdict else { panic!("{r:?}") };
        assert_eq!(ms[0].path, "$.load");
    }
}

#[test]
fn a_partial_runtime_leaves_start_runs_pending() {
    let cases = corpus();
    let reports: Vec<CaseReport> =
        cases.iter().map(|c| judge(c, c, Quirks { no_start: true, ..Quirks::default() })).collect();
    let s = Summary::of(&reports);
    let starts = cases.iter().flat_map(|c| &c.case.runs).filter(|r| r.mode == Mode::Start).count();
    assert_eq!(s.normative_runs.pending + s.legacy_runs.pending, starts);
    assert_eq!(s.pending(Component::Runtime), starts);
    assert_eq!(s.normative.fail + s.legacy.fail, 0);
    assert!(s.passes(Policy::Lenient));
    assert!(!s.passes(Policy::Strict));
}

// --- locations end to end ------------------------------------------------------------

/// A parser that fails at the first `boom`, reporting it with `offset`.
struct Boom(fn(&Source, u32) -> u32);

impl Parser for Boom {
    type Program = ();
    fn load(&mut self, source: &Source) -> Step<Result<(), Failed>> {
        let at = u32::try_from(
            source.text().find("boom").ok_or_else(|| Pending::new(Component::Parser, "no boom"))?,
        )
        .expect("small");
        Ok(Err(Failed::new(FailureKind::Syntax, Some(Span::empty((self.0)(source, at))))))
    }
}

fn boom_case() -> LoadedCase {
    let text = "let s = \"é😀\"\nlet t = \"😀😀\" boom\n";
    let json = serde_json::json!({
        "format": "telos-conformance/1", "title": "t", "source": "t.telos", "tier": "normative",
        // Scalar columns: `let t = "` is 9, two emoji and `" ` make 13, so `boom` is 14.
        "load": { "failure": { "kind": "syntax", "loc": { "line": 2, "col": 14 } } },
        "runs": []
    });
    LoadedCase {
        id: "synthetic/boom".into(),
        case: telos_conformance::format::Case::from_json(&json.to_string()).expect("valid"),
        source: Source::new("t.telos", text).expect("small"),
        modules: Vec::new(),
    }
}

#[test]
fn fixture_columns_are_scalar_values_end_to_end() {
    let c = boom_case();
    let verdict = |offset: fn(&Source, u32) -> u32| {
        let mut imp =
            Implementation { parser: Boom(offset), checker: NoChecker, runtime: NoRuntime };
        run_case(&mut imp, &c, Strictness::Normative).items[0].verdict.clone()
    };
    // The right byte offset passes.
    assert_eq!(verdict(|_, at| at), Verdict::Pass);
    // Two bytes further (as if the emoji were counted twice in UTF-16 and mapped back
    // naively) lands mid-line elsewhere and fails on the column.
    let Verdict::Fail(ms) = verdict(|_, at| at + 2) else { panic!("fails") };
    assert_eq!(ms[0].path, "$.load.failure.loc.col");
    // The JS column of the same point differs from the fixture column.
    let pos = c
        .source
        .position(u32::try_from(c.source.text().find("boom").expect("boom")).expect("small"));
    assert_eq!((pos.utf16_column, pos.utf8_column), (16, 20));
    assert!(matches!(c.case.load, LoadOutcome::Failure(_)));
}
