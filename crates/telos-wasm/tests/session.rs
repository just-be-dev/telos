//! The JSON protocol, driven natively through the same `Session` the Wasm module
//! exports.

use telos_wasm::Session;

fn ask(session: &mut Session, op: &str, request: &str) -> String {
    session.handle(op, request.as_bytes())
}

fn approval() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/approval.telos");
    let source = std::fs::read_to_string(path).expect("examples/approval.telos");
    let mut quoted = String::new();
    telos_wasm::json::write_string(&mut quoted, &source);
    quoted
}

#[test]
fn load_call_and_dispose() {
    let mut s = Session::new();
    let loaded = ask(&mut s, "load", &format!(r#"{{"source":{}}}"#, approval()));
    assert!(loaded.starts_with(r#"{"ok":{"program":1,"effects":["#), "{loaded}");
    let main = ask(&mut s, "call", r#"{"program":1,"entry":"main"}"#);
    assert_eq!(
        main,
        r#"{"ok":{"value":{"t":"tuple","items":[{"t":"tuple","items":[{"t":"int","v":"10"},{"t":"int","v":"11"}]},{"t":"tuple","items":[{"t":"int","v":"12"},{"t":"int","v":"13"}]}]}}}"#
    );
    assert_eq!(ask(&mut s, "drop_program", r#"{"program":1}"#), r#"{"ok":{"dropped":true}}"#);
    let gone = ask(&mut s, "call", r#"{"program":1,"entry":"main"}"#);
    assert!(gone.contains(r#""code":"unknown-handle""#), "{gone}");
    assert_eq!(s.counts(), (0, 0));
}

#[test]
fn suspension_answer_and_one_shot_token() {
    let mut s = Session::new();
    ask(&mut s, "load", &format!(r#"{{"source":{}}}"#, approval()));
    let started = ask(
        &mut s,
        "start",
        r#"{"program":1,"entry":"ticket_review","args":[{"t":"string","v":"ship it"}],"capabilities":["Approval"]}"#,
    );
    assert_eq!(started, r#"{"ok":{"execution":1}}"#);
    let step = ask(&mut s, "step", r#"{"execution":1}"#);
    assert_eq!(
        step,
        r#"{"ok":{"status":"suspended","token":"1:0","request":{"effect":"Approval","op":"Wait","args":[{"t":"string","v":"ship it"}]}}}"#
    );
    // An ill-typed answer is refused and the run stays suspended.
    let wrong =
        ask(&mut s, "complete", r#"{"execution":1,"token":"1:0","answer":{"t":"int","v":"1"}}"#);
    assert!(wrong.starts_with(r#"{"error":"#), "{wrong}");
    let pending = ask(&mut s, "pending", r#"{"execution":1}"#);
    assert!(pending.contains(r#""token":"1:0""#), "{pending}");
    let ok =
        ask(&mut s, "complete", r#"{"execution":1,"token":"1:0","answer":{"t":"bool","v":true}}"#);
    assert_eq!(ok, r#"{"ok":{}}"#);
    let again =
        ask(&mut s, "complete", r#"{"execution":1,"token":"1:0","answer":{"t":"bool","v":true}}"#);
    assert!(again.starts_with(r#"{"error":"#), "{again}");
    let done = ask(&mut s, "step", r#"{"execution":1}"#);
    assert_eq!(
        done,
        r#"{"ok":{"status":"done","value":{"t":"tuple","items":[{"t":"tuple","items":[{"t":"int","v":"100"},{"t":"int","v":"101"}]},{"t":"bool","v":true}]}}}"#
    );
}

#[test]
fn big_ints_round_trip_exactly() {
    let mut s = Session::new();
    ask(&mut s, "load", r#"{"source":"fn double(n: Int) -> Int { n * 2 }"}"#);
    let out = ask(
        &mut s,
        "call",
        r#"{"program":1,"entry":"double","args":[{"t":"int","v":"-123456789012345678901234567890"}]}"#,
    );
    assert_eq!(out, r#"{"ok":{"value":{"t":"int","v":"-246913578024691357802469135780"}}}"#);
}

#[test]
fn malformed_requests_are_errors_not_panics() {
    let mut s = Session::new();
    for (op, request) in [
        ("load", "\u{0}"),
        ("load", "[]"),
        ("load", "{"),
        ("load", r#"{"source":1}"#),
        ("nope", "{}"),
        ("call", r#"{"program":"x"}"#),
        ("call", r#"{"program":9,"entry":"main"}"#),
        ("complete", r#"{"execution":1,"token":"zz","answer":{"t":"unit"}}"#),
        ("step", r#"{"execution":1,"budget":-1}"#),
    ] {
        let out = ask(&mut s, op, request);
        assert!(out.starts_with(r#"{"error":{"kind":"host""#), "{op} {request}: {out}");
    }
    let bad_utf8 = s.handle("load", b"\xff");
    assert!(bad_utf8.contains("not UTF-8"), "{bad_utf8}");
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(ask(&mut s, "load", &deep).starts_with(r#"{"error":"#));
}

#[test]
fn load_gates_report_diagnostics_with_locations() {
    let mut s = Session::new();
    let syntax = ask(&mut s, "load", r#"{"source":"fn main( {"}"#);
    assert!(syntax.contains(r#""kind":"syntax""#), "{syntax}");
    assert!(syntax.contains(r#""loc":{"line":1"#), "{syntax}");
    let check = ask(&mut s, "check", r#"{"source":"fn main() -> Int { true }"}"#);
    assert!(check.starts_with(r#"{"ok":{"status":"rejected""#), "{check}");
    let rejected = ask(&mut s, "load", r#"{"source":"fn main() -> Int { true }"}"#);
    assert!(rejected.contains(r#""reason":"rejected""#), "{rejected}");
    assert_eq!(s.counts(), (0, 0));
}

#[test]
fn step_budget_pauses_and_cancel_cleans_up() {
    let mut s = Session::new();
    ask(&mut s, "load", &format!(r#"{{"source":{}}}"#, approval()));
    ask(
        &mut s,
        "start",
        r#"{"program":1,"entry":"ticket_review","args":[{"t":"string","v":"x"}],"capabilities":["Approval"]}"#,
    );
    assert_eq!(
        ask(&mut s, "step", r#"{"execution":1,"budget":1}"#),
        r#"{"ok":{"status":"paused"}}"#
    );
    let step = ask(&mut s, "step", r#"{"execution":1}"#);
    assert!(step.contains(r#""status":"suspended""#), "{step}");
    assert_eq!(ask(&mut s, "cancel", r#"{"execution":1,"token":"1:0"}"#), r#"{"ok":{}}"#);
    let after = ask(&mut s, "step", r#"{"execution":1}"#);
    assert!(after.starts_with(r#"{"error":"#), "{after}");
    assert_eq!(ask(&mut s, "drop_execution", r#"{"execution":1}"#), r#"{"ok":{"dropped":true}}"#);
    assert_eq!(s.counts(), (1, 0));
}
