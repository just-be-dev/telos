//! `bracket(acquire, release, use)` (provisional: audit decision P4) beyond the
//! conformance cases: cleanup that the host must answer after a cancel, masking,
//! secondary causes of a failing release, and discarded continuations holding
//! scopes, nested far beyond any native stack.

use telos_core::Source;
use telos_runtime::{Cancel, Limits, Program, Run, Step, Token, Value, codes, value::format_value};

const PRELUDE: &str = r#"
effect Log =
    | Ev(label: String) -> Unit
effect Ask =
    | Question -> Int
error Boom
error Closing

fn open(acq: String, rel: String, body) {
    bracket(fn() { Log.Ev(acq) }, fn(_) { Log.Ev(rel) }, body)
}

impl abort() for Ask {
    Question, resume => 0
}

fn waiting() {
    open("acq a", "rel a", fn(_) { open("acq b", "rel b", fn(_) { Ask.Question }) })
}

fn releasing() {
    open("acq a", "rel a", fn(_) { 1 })
}

fn release_fails_after_failure() {
    bracket(fn() { 0 }, fn(_) { Closing }, fn(_) { Boom })
}

fn release_fails_after_success() {
    bracket(fn() { 0 }, fn(_) { Closing }, fn(_) { 7 })
}

fn nest(n: Int) {
    if n == 0 { Ask.Question } else { bracket(fn() { n }, fn(_) { () }, fn(_) { nest(n - 1) }) }
}

fn deep_discard(n: Int) {
    nest(n) given abort()
}

fn go(k: Int, on_release) {
    if k == 0 { Ask.Question } else {
        bracket(fn() { k }, fn(_) { on_release() }, fn(_) { go(k - 1, on_release) })
    }
}

fn down(n: Int) -> Int {
    1 + down(n + 1)
}

fn limited() {
    open("acq a", "rel a", fn(_) { down(0) })
}

fn divides() {
    open("acq a", "rel a", fn(_) { 1 / 0 })
}

fn release_defects_too() {
    bracket(fn() { 0 }, fn(_) { down(0) }, fn(_) { 1 / 0 })
}

impl fails() for Ask {
    Question, resume => 1 / 0
}

fn clause_defect() {
    open("acq a", "rel a", fn(_) { Ask.Question }) given fails()
}

fn count_releases(n: Int) {
    mut released = 0
    let r = go(n, fn() { released = released + 1 }) given abort()
    (r, released)
}
"#;

fn program() -> Program {
    let source = Source::new("test", PRELUDE.to_owned()).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads")
}

fn step(run: &mut Run) -> Step {
    loop {
        match run.step(u64::MAX) {
            Step::Paused => {}
            other => return other,
        }
    }
}

fn request(run: &mut Run) -> (Token, String) {
    match step(run) {
        Step::Suspended { token, request } => {
            let args: Vec<String> = request.args.iter().map(format_value).collect();
            (token, format!("{}.{}({})", request.effect, request.op, args.join(", ")))
        }
        other => panic!("expected a request, got {other:?}"),
    }
}

/// Answer `Log.Ev` requests with unit until another request; the labels logged.
fn log_until_other(run: &mut Run) -> (Vec<String>, Option<(Token, String)>) {
    let mut logged = Vec::new();
    loop {
        match step(run) {
            Step::Suspended { token, request } if &*request.op == "Ev" => {
                logged.push(format_value(&request.args[0]));
                run.complete(token, Value::Unit).expect("accepted");
            }
            Step::Suspended { token, request } => {
                return (logged, Some((token, format!("{}.{}", request.effect, request.op))));
            }
            Step::Cancelled => return (logged, None),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn cancelling_releases_every_open_scope_once_innermost_first() {
    let p = program();
    let mut run = p.start("waiting", vec![]).expect("starts");
    let (logged, waiting) = log_until_other(&mut run);
    assert_eq!(logged, ["\"acq a\"", "\"acq b\""]);
    let (token, req) = waiting.expect("waits");
    assert_eq!(req, "Ask.Question");
    assert_eq!(run.cancel(token).expect("cancels"), Cancel::Unwinding);
    // The releases are requests the host answers after the cancel.
    let (logged, waiting) = log_until_other(&mut run);
    assert_eq!(logged, ["\"rel b\"", "\"rel a\""]);
    assert!(waiting.is_none(), "the run ended cancelled");
    assert_eq!(run.machine().depth(), 0);
    assert!(run.complete(token, Value::int(0)).is_err(), "the token is consumed");
}

#[test]
fn a_cancel_during_a_release_waits_for_it() {
    let p = program();
    let mut run = p.start("releasing", vec![]).expect("starts");
    let (acq, _) = request(&mut run);
    run.complete(acq, Value::Unit).expect("accepted");
    let (rel, req) = request(&mut run);
    assert_eq!(req, "Log.Ev(\"rel a\")");
    // Masked: the request stays pending under the same token.
    assert_eq!(run.cancel(rel).expect("deferred"), Cancel::Deferred);
    assert!(run.pending(rel).is_some(), "the release still waits");
    run.complete(rel, Value::Unit).expect("the release completes");
    // Then the cancellation takes effect instead of returning 1.
    assert!(matches!(step(&mut run), Step::Cancelled));
}

#[test]
fn a_release_failure_is_secondary_to_the_use_failure() {
    let p = program();
    let mut run = p.start("release_fails_after_failure", vec![]).expect("starts");
    match step(&mut run) {
        Step::Done(v) => assert_eq!(format_value(&v), "Err(Boom)"),
        other => panic!("unexpected {other:?}"),
    }
    let causes: Vec<String> = run.secondary_causes().iter().map(format_value).collect();
    assert_eq!(causes, ["Closing"]);
}

#[test]
fn a_release_failure_after_success_is_the_result() {
    let p = program();
    let mut run = p.start("release_fails_after_success", vec![]).expect("starts");
    match step(&mut run) {
        Step::Done(v) => assert_eq!(format_value(&v), "Err(Closing)"),
        other => panic!("unexpected {other:?}"),
    }
    assert!(run.secondary_causes().is_empty());
}

#[test]
fn a_discarded_continuation_releases_each_scope_it_holds_once() {
    let p = program();
    let v = p.call("count_releases", vec![Value::int(3)]).expect("runs");
    assert_eq!(format_value(&v), "(0, 3)");
}

#[test]
fn discarding_a_hundred_thousand_open_scopes() {
    let p = program();
    let v = p.call("count_releases", vec![Value::int(100_000)]).expect("runs");
    assert_eq!(format_value(&v), "(0, 100000)");
    let v = p.call("deep_discard", vec![Value::int(100_000)]).expect("runs");
    assert_eq!(format_value(&v), "0");
}

/// Drive `run` answering `Log.Ev`; the labels logged and the defect it ends with.
fn log_until_defect(run: &mut Run) -> (Vec<String>, telos_core::Diagnostic) {
    let mut logged = Vec::new();
    loop {
        match step(run) {
            Step::Suspended { token, request } if &*request.op == "Ev" => {
                logged.push(format_value(&request.args[0]));
                run.complete(token, Value::Unit).expect("accepted");
            }
            Step::Failed(d) => return (logged, d),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn a_defect_releases_open_scopes_then_ends_the_run() {
    let p = program();
    let mut run = p.start("divides", vec![]).expect("starts");
    let (logged, d) = log_until_defect(&mut run);
    assert_eq!(logged, ["\"acq a\"", "\"rel a\""]);
    assert_eq!(d.code, codes::DIVISION_BY_ZERO);
    assert_eq!(run.machine().depth(), 0);
}

#[test]
fn the_frame_limit_releases_open_scopes_once() {
    let p = program();
    let limits = Limits { max_frames: 10_000, ..Limits::default() };
    let mut run = p.start_with("limited", vec![], limits).expect("starts");
    let (logged, d) = log_until_defect(&mut run);
    assert_eq!(logged, ["\"acq a\"", "\"rel a\""]);
    assert_eq!(d.code, codes::FRAME_LIMIT);
}

#[test]
fn a_defect_in_a_release_during_a_defect_is_secondary() {
    let p = program();
    let limits = Limits { max_frames: 10_000, ..Limits::default() };
    let mut run = p.start_with("release_defects_too", vec![], limits).expect("starts");
    let (_, d) = log_until_defect(&mut run);
    assert_eq!(d.code, codes::DIVISION_BY_ZERO, "the first defect stays primary");
    let causes: Vec<String> = run.secondary_causes().iter().map(format_value).collect();
    assert_eq!(causes.len(), 1);
    assert!(causes[0].starts_with("\"frame-limit: "), "{causes:?}");
}

#[test]
fn a_defect_in_a_clause_releases_the_scopes_its_continuation_holds() {
    let p = program();
    let mut run = p.start("clause_defect", vec![]).expect("starts");
    let (logged, d) = log_until_defect(&mut run);
    assert_eq!(logged, ["\"acq a\"", "\"rel a\""]);
    assert_eq!(d.code, codes::DIVISION_BY_ZERO);
}

#[test]
fn a_cancel_during_a_release_after_a_defect_keeps_the_defect() {
    let p = program();
    let mut run = p.start("divides", vec![]).expect("starts");
    let (acq, _) = request(&mut run);
    run.complete(acq, Value::Unit).expect("accepted");
    let (rel, req) = request(&mut run);
    assert_eq!(req, "Log.Ev(\"rel a\")");
    assert_eq!(run.cancel(rel).expect("deferred"), Cancel::Deferred);
    run.complete(rel, Value::Unit).expect("the release completes");
    let Step::Failed(d) = step(&mut run) else { panic!("expected the defect") };
    assert_eq!(d.code, codes::DIVISION_BY_ZERO);
}

#[test]
fn failing_a_request_the_host_cannot_serve_releases_first() {
    let p = program();
    let mut run = p.start("waiting", vec![]).expect("starts");
    let (_, waiting) = log_until_other(&mut run);
    let (token, _) = waiting.expect("waits");
    let d = telos_core::Diagnostic::error(
        telos_core::Phase::Host,
        codes::HOST_CALL,
        "the host does not provide Ask",
    );
    run.fail(token, d).expect("fails");
    let (logged, d) = log_until_defect(&mut run);
    assert_eq!(logged, ["\"rel b\"", "\"rel a\""]);
    assert_eq!(d.code, codes::HOST_CALL);
    assert!(run.complete(token, Value::int(0)).is_err(), "the token is consumed");
}

#[test]
fn wildcard_continuation_discards_before_the_clause_body() {
    let src = Source::new(
        "wildcard",
        r#"
effect Ask = | Question -> Int
effect Log = | Ev(label: String)
impl stop() for Ask {
    Question, _ => {
        Log.Ev("clause")
        7
    }
}
fn main() {
    bracket(fn() { Log.Ev("acquire") }, fn(_) { Log.Ev("release") }, fn(_) {
        let value = Ask.Question
        Log.Ev("unreachable")
        value * 2
    }) given stop()
}
"#
        .to_owned(),
    )
    .expect("source");
    let ast = telos_syntax::parse(&src).expect("parse");
    let p = telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("load");
    let mut run = p.start("main", vec![]).expect("start");
    for label in ["acquire", "release", "clause"] {
        let (token, req) = request(&mut run);
        assert_eq!(req, format!("Log.Ev(\"{label}\")"));
        run.complete(token, Value::Unit).expect("accepted");
    }
    match step(&mut run) {
        Step::Done(value) => assert_eq!(format_value(&value), "7"),
        other => panic!("expected completion, got {other:?}"),
    }
}
