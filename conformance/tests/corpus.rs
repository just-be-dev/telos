//! The shipped corpus decodes, validates and round-trips; malformed cases are rejected.

mod support;

use serde_json::{Value as Json, json};
use telos_conformance::corpus;
use telos_conformance::format::{Case, CaseError, Mode, Tier};
use telos_conformance::{Component, Implementation, Policy, Strictness, Verdict, run_all};

/// Update these when the corpus grows (`node conformance/run.ts` prints the same totals).
const CASES: usize = 83;
const RUNS: usize = 95;
const NORMATIVE_RUNS: usize = 73;
const LEGACY_RUNS: usize = 22;

#[test]
fn every_case_decodes_with_the_reference_totals() {
    let cases = support::corpus();
    assert_eq!(cases.len(), CASES);
    let runs: Vec<_> =
        cases.iter().flat_map(|c| c.case.runs.iter().map(|r| c.case.run_tier(r))).collect();
    assert_eq!(runs.len(), RUNS);
    assert_eq!(runs.iter().filter(|t| **t == Tier::Normative).count(), NORMATIVE_RUNS);
    assert_eq!(runs.iter().filter(|t| **t == Tier::Legacy).count(), LEGACY_RUNS);
    // Every area is present and ids are sorted.
    let ids: Vec<&str> = cases.iter().map(|c| c.id.as_str()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted);
    for area in ["aliases", "calls", "checker", "effects", "failures", "machines", "patterns"] {
        assert!(ids.iter().any(|id| id.starts_with(&format!("{area}/"))), "no {area} case");
    }
    assert!(cases.iter().any(|c| c.case.runs.iter().any(|r| r.mode == Mode::Start)));
}

#[test]
fn every_case_round_trips_to_the_same_json() {
    // Nothing in a case file is dropped or reshaped by the Rust types.
    for file in corpus::list(&corpus::default_dir()).expect("list") {
        let text = std::fs::read_to_string(&file.path).expect("read");
        let original: Json = serde_json::from_str(&text).expect("json");
        let case = Case::from_json(&text).expect("decodes");
        assert_eq!(serde_json::to_value(&case).expect("serializes"), original, "{}", file.id);
    }
}

#[test]
fn every_fixture_location_lies_in_its_source() {
    use telos_conformance::loc::{loc_of, offset_of};
    let mut count = 0;
    for c in support::corpus() {
        let json = serde_json::to_value(&c.case).expect("serializes");
        let mut stack = vec![&json];
        while let Some(v) = stack.pop() {
            match v {
                Json::Object(m) => {
                    if let Some(loc @ Json::Object(_)) = m.get("loc") {
                        let loc = serde_json::from_value(loc.clone()).expect("a loc");
                        let offset = offset_of(&c.source, loc)
                            .unwrap_or_else(|| panic!("{}: {loc:?} is outside the source", c.id));
                        assert_eq!(loc_of(&c.source, offset), loc, "{}", c.id);
                        count += 1;
                    }
                    stack.extend(m.values());
                }
                Json::Array(a) => stack.extend(a),
                _ => {}
            }
        }
    }
    assert_eq!(count, 136, "locations in the corpus");
}

#[test]
fn without_an_implementation_everything_is_pending() {
    let cases = support::corpus();
    let (reports, summary) = run_all(&mut Implementation::pending(), &cases, Strictness::Normative);
    assert!(
        reports.iter().flat_map(|r| &r.items).all(|i| matches!(i.verdict, Verdict::Pending(_)))
    );
    assert_eq!(summary.cases, CASES);
    assert_eq!(summary.normative_runs.pending, NORMATIVE_RUNS);
    assert_eq!(summary.legacy_runs.pending, LEGACY_RUNS);
    assert_eq!(summary.pending(Component::Runtime), 0, "runs wait on the parser");
    assert!(summary.pending(Component::Checker) > 0);
    // Lenient: nothing fails. Strict: missing normative coverage fails.
    assert!(summary.passes(Policy::Lenient));
    assert!(!summary.passes(Policy::Strict));
}

#[test]
fn strict_fails_when_no_case_is_selected() {
    let (_, summary) = run_all(&mut Implementation::pending(), &[], Strictness::Normative);
    assert!(summary.passes(Policy::Lenient));
    assert!(!summary.passes(Policy::Strict));
}

// --- malformed cases -----------------------------------------------------------------

fn base() -> Json {
    json!({
        "format": "telos-conformance/1",
        "title": "t",
        "source": "t.telos",
        "tier": "normative",
        "load": "ok",
        "runs": [
            { "name": "call", "mode": "call", "entry": "f", "args": [{ "int": "-12" }],
              "expect": { "value": { "tuple": ["unit", { "ok": { "bool": true } }] }, "display": "x" } },
            { "name": "start", "mode": "start", "entry": "g", "args": [], "capabilities": ["Io"],
              "script": [
                { "request": { "effect": "Io", "op": "read", "args": [] }, "resume": { "string": "a" } },
                { "reuse": "resume", "answer": "unit",
                  "expect": { "kind": "host", "loc": null, "message": "used" } }
              ],
              "expect": { "failure": { "kind": "runtime", "loc": { "line": 1, "col": 2 } } } }
        ]
    })
}

type Edit = Box<dyn FnOnce(&mut Json)>;

fn decode(v: &Json) -> Result<Case, CaseError> {
    Case::from_json(&v.to_string())
}

#[track_caller]
fn rejects(edit: impl FnOnce(&mut Json)) -> String {
    let mut v = base();
    edit(&mut v);
    match decode(&v) {
        Ok(_) => panic!("accepted malformed case: {v}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn the_base_case_is_valid() {
    let case = decode(&base()).expect("valid");
    assert_eq!(case.runs.len(), 2);
}

#[test]
fn rejects_shape_errors() {
    let cases: Vec<(&str, Edit)> = vec![
        ("not json", Box::new(|v| *v = json!("{"))),
        ("wrong format", Box::new(|v| v["format"] = json!("telos-conformance/2"))),
        ("missing format", Box::new(|v| drop(v.as_object_mut().map(|m| m.remove("format"))))),
        ("unknown key", Box::new(|v| v["extra"] = json!(1))),
        ("null optional key", Box::new(|v| v["note"] = Json::Null)),
        ("bad tier", Box::new(|v| v["tier"] = json!("maybe"))),
        ("unknown run key", Box::new(|v| v["runs"][0]["skip"] = json!(true))),
        ("bad mode", Box::new(|v| v["runs"][0]["mode"] = json!("spawn"))),
        ("int as number", Box::new(|v| v["runs"][0]["args"][0] = json!({ "int": -12 }))),
        ("int with leading zero", Box::new(|v| v["runs"][0]["args"][0] = json!({ "int": "012" }))),
        ("int with plus", Box::new(|v| v["runs"][0]["args"][0] = json!({ "int": "+1" }))),
        ("int as float text", Box::new(|v| v["runs"][0]["args"][0] = json!({ "int": "1.0" }))),
        ("empty int", Box::new(|v| v["runs"][0]["args"][0] = json!({ "int": "" }))),
        (
            "two-key value",
            Box::new(|v| v["runs"][0]["args"][0] = json!({ "int": "1", "bool": true })),
        ),
        ("unknown value tag", Box::new(|v| v["runs"][0]["args"][0] = json!({ "real": "1" }))),
        ("float as number", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": 1.5 }))),
        ("float overflow", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": "1e400" }))),
        ("float nan", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": "NaN" }))),
        ("float infinity", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": "inf" }))),
        ("float leading dot", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": ".5" }))),
        ("float trailing dot", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": "1." }))),
        ("float leading zero", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": "01.5" }))),
        ("float with plus", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": "+1.5" }))),
        ("float bare exponent", Box::new(|v| v["runs"][0]["args"][0] = json!({ "float": "1e" }))),
        ("list not an array", Box::new(|v| v["runs"][0]["args"][0] = json!({ "list": {} }))),
        ("list of raw json", Box::new(|v| v["runs"][0]["args"][0] = json!({ "list": [1, 2] }))),
        ("bare unit typo", Box::new(|v| v["runs"][0]["args"][0] = json!("Unit"))),
        (
            "error without fields",
            Box::new(|v| v["runs"][0]["args"][0] = json!({ "error": { "name": "E" } })),
        ),
        (
            "value and failure",
            Box::new(|v| {
                v["runs"][0]["expect"]["failure"] = json!({ "kind": "host", "loc": null })
            }),
        ),
        ("display without value", Box::new(|v| v["runs"][1]["expect"]["display"] = json!("x"))),
        ("cancelled false", Box::new(|v| v["runs"][1]["expect"] = json!({ "cancelled": false }))),
        ("empty outcome", Box::new(|v| v["runs"][1]["expect"] = json!({}))),
        ("null value outcome", Box::new(|v| v["runs"][0]["expect"] = json!({ "value": null }))),
        (
            "missing loc",
            Box::new(|v| {
                drop(v["runs"][1]["expect"]["failure"].as_object_mut().map(|m| m.remove("loc")))
            }),
        ),
        ("zero column", Box::new(|v| v["runs"][1]["expect"]["failure"]["loc"]["col"] = json!(0))),
        (
            "negative line",
            Box::new(|v| v["runs"][1]["expect"]["failure"]["loc"]["line"] = json!(-1)),
        ),
        (
            "loc extra key",
            Box::new(|v| v["runs"][1]["expect"]["failure"]["loc"]["offset"] = json!(3)),
        ),
        (
            "bad failure kind",
            Box::new(|v| v["runs"][1]["expect"]["failure"]["kind"] = json!("panic")),
        ),
        ("resume and cancel", Box::new(|v| v["runs"][1]["script"][0]["cancel"] = json!(true))),
        (
            "step without request",
            Box::new(|v| v["runs"][1]["script"][0] = json!({ "resume": "unit" })),
        ),
        (
            "reuse without expect",
            Box::new(|v| v["runs"][1]["script"][1] = json!({ "reuse": "resume" })),
        ),
        ("bad reuse kind", Box::new(|v| v["runs"][1]["script"][1]["reuse"] = json!("again"))),
        (
            "bad severity",
            Box::new(
                |v| v["check"] = json!({ "status": "verified", "diagnostics": [{ "code": "c", "severity": "info", "loc": null }] }),
            ),
        ),
        ("bad status", Box::new(|v| v["check"] = json!({ "status": "ok", "diagnostics": [] }))),
        (
            "signature extra key",
            Box::new(|v| {
                v["signatures"] = json!({ "f": { "params": [], "requirements": [], "pure": true } })
            }),
        ),
        ("load typo", Box::new(|v| v["load"] = json!("OK"))),
    ];
    for (what, edit) in cases {
        let mut v = base();
        edit(&mut v);
        let result = if what == "not json" { Case::from_json("{") } else { decode(&v) };
        assert!(matches!(result, Err(CaseError::Json(_))), "{what}: {result:?}");
    }
}

#[test]
fn rejects_rule_violations() {
    let rules: Vec<(&str, Edit)> = vec![
        ("a call has no script", Box::new(|v| v["runs"][0]["script"] = json!([]))),
        ("a call has no capabilities", Box::new(|v| v["runs"][0]["capabilities"] = json!([]))),
        (
            "a call completes or fails",
            Box::new(|v| v["runs"][0]["expect"] = json!({ "cancelled": true })),
        ),
        (
            "a start run has a script",
            Box::new(|v| drop(v["runs"][1].as_object_mut().map(|m| m.remove("script")))),
        ),
        (
            "a reuse step follows",
            Box::new(|v| v["runs"][1]["script"] = json!([v["runs"][1]["script"][1].clone()])),
        ),
        (
            "reusing a token is a host failure",
            Box::new(|v| v["runs"][1]["script"][1]["expect"]["kind"] = json!("runtime")),
        ),
        (
            "a reused cancel takes no answer",
            Box::new(|v| v["runs"][1]["script"][1]["reuse"] = json!("cancel")),
        ),
        (
            "does not load has no runs",
            Box::new(|v| v["load"] = json!({ "failure": { "kind": "syntax", "loc": null } })),
        ),
        (
            "ends cancelled",
            Box::new(|v| {
                v["runs"][1]["script"][0] = json!({ "request": { "effect": "Io", "op": "read", "args": [] }, "cancel": true });
            }),
        ),
    ];
    for (rule, edit) in rules {
        let message = rejects(edit);
        assert!(message.contains(rule), "expected {rule:?}, got {message:?}");
    }
}
