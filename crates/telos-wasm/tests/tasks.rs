//! Tasks and selective waiting over the JSON protocol (spec §9, §9.5; provisional
//! host protocol): several outstanding requests with task paths, answers in any
//! order, runtime withdrawals reported with their tokens, `complete_together` for
//! alternatives ready at once, refusal of late answers, and cancellation that runs
//! every task's cleanup.

use telos_wasm::Session;
use telos_wasm::json::{self, Json};

/// Send `op`; the `ok` payload, or panic with the error.
fn ok(s: &mut Session, op: &str, request: &str) -> Json {
    let text = s.handle(op, request.as_bytes());
    let response = json::parse(&text).expect("JSON");
    match response.get("ok") {
        Some(v) => v.clone(),
        None => panic!("{op} {request} failed: {text}"),
    }
}

/// Send `op`; the error message, or panic if it succeeded.
fn refused(s: &mut Session, op: &str, request: &str) -> String {
    let text = s.handle(op, request.as_bytes());
    let response = json::parse(&text).expect("JSON");
    match response.get("error").and_then(|e| e.get("message")) {
        Some(Json::String(m)) => m.clone(),
        _ => panic!("{op} {request} should fail: {text}"),
    }
}

fn text(j: &Json) -> String {
    match j {
        Json::String(s) => s.clone(),
        other => other.encode(),
    }
}

/// `{token, task, request}` items as `"task Effect.Op(args) @token"`.
fn listed(items: Option<&Json>) -> Vec<String> {
    let Some(Json::Array(items)) = items else { return Vec::new() };
    items
        .iter()
        .map(|i| {
            let r = i.get("request").expect("request");
            let args: Vec<String> = match r.get("args") {
                Some(Json::Array(a)) => a.iter().map(|v| text(v.get("v").expect("v"))).collect(),
                _ => Vec::new(),
            };
            format!(
                "{} {}.{}({}) @{}",
                text(i.get("task").expect("task")),
                text(r.get("effect").expect("effect")),
                text(r.get("op").expect("op")),
                args.join(", "),
                text(i.get("token").expect("token")),
            )
        })
        .collect()
}

fn start(s: &mut Session, source: &str, capabilities: &str) -> u32 {
    let mut quoted = String::new();
    json::write_string(&mut quoted, source);
    let program = ok(s, "load", &format!(r#"{{"source":{quoted}}}"#));
    let program = text(program.get("program").expect("program"));
    let started = ok(
        s,
        "start",
        &format!(r#"{{"program":{program},"entry":"main","capabilities":{capabilities}}}"#),
    );
    text(started.get("execution").expect("execution")).parse().expect("handle")
}

fn step(s: &mut Session, id: u32) -> Json {
    ok(s, "step", &format!(r#"{{"execution":{id}}}"#))
}

fn outstanding(s: &mut Session, id: u32) -> Vec<String> {
    listed(ok(s, "outstanding", &format!(r#"{{"execution":{id}}}"#)).get("requests"))
}

fn status(j: &Json) -> String {
    text(j.get("status").expect("status"))
}

fn complete(s: &mut Session, id: u32, token: &str, answer: &str) -> Json {
    ok(s, "complete", &format!(r#"{{"execution":{id},"token":"{token}","answer":{answer}}}"#))
}

const UNIT: &str = r#"{"t":"unit"}"#;

const FORK_ORDER: &str = r#"
effect Log =
    | Ev(label: String) -> Unit

fn main() requires Log {
    Task.scope(fn() {
        let a = Task.Fork(fn() { Log.Ev("a") })
        let b = Task.Fork(fn() { Log.Ev("b") })
        (a.Join, b.Join)
    })!
}
"#;

#[test]
fn forked_tasks_wait_at_once_and_are_answered_in_any_order() {
    let mut s = Session::new();
    let id = start(&mut s, FORK_ORDER, r#"["Log"]"#);
    let first = step(&mut s, id);
    assert_eq!(status(&first), "suspended");
    assert_eq!(text(first.get("task").expect("task")), "0.0");
    assert_eq!(outstanding(&mut s, id), [r#"0.0 Log.Ev(a) @1:0"#, r#"0.1 Log.Ev(b) @1:1"#]);
    // `pending` is the first outstanding request.
    let pending = ok(&mut s, "pending", &format!(r#"{{"execution":{id}}}"#));
    assert_eq!(text(pending.get("suspension").and_then(|p| p.get("token")).expect("token")), "1:0");
    // Answer b first: a still waits.
    assert_eq!(complete(&mut s, id, "1:1", UNIT).encode(), "{}");
    let again = step(&mut s, id);
    assert_eq!(status(&again), "suspended");
    assert_eq!(outstanding(&mut s, id), [r#"0.0 Log.Ev(a) @1:0"#]);
    complete(&mut s, id, "1:0", UNIT);
    let done = step(&mut s, id);
    assert_eq!(
        done.encode(),
        r#"{"status":"done","value":{"t":"tuple","items":[{"t":"unit"},{"t":"unit"}]}}"#
    );
    // One-shot tokens.
    let spent = refused(
        &mut s,
        "complete",
        &format!(r#"{{"execution":{id},"token":"1:0","answer":{UNIT}}}"#),
    );
    assert_eq!(spent, "This suspension token was already resumed; a token is one-shot");
}

const SELECT: &str = r#"
type Next =
    | Received(String)
    | TimedOut

fn next(incoming: Effect<Wait, String>) -> Effect<Wait, Next> {
    let message = describe Wait.Map(incoming, Received)
    let delay = describe Wait.Sleep(seconds(5))
    let timeout = describe Wait.Map(delay, fn(unit) { TimedOut })
    describe Wait.Choose([message, timeout])
}

fn main() requires Wait {
    Effect.perform(next(describe Wait.Receive("inbox")))
}
"#;

#[test]
fn the_first_answer_wins_a_wait_and_a_late_answer_is_refused() {
    let mut s = Session::new();
    let id = start(&mut s, SELECT, r#"["Wait"]"#);
    assert_eq!(status(&step(&mut s, id)), "suspended");
    assert_eq!(outstanding(&mut s, id), ["0 Wait.Receive(inbox) @1:0", "0 Wait.Sleep(5) @1:1"]);
    // The timer fires first: the receive is withdrawn in the same response.
    let answered = complete(&mut s, id, "1:1", UNIT);
    assert_eq!(listed(answered.get("withdrawn")), ["0 Wait.Receive(inbox) @1:0"]);
    let late = refused(
        &mut s,
        "complete",
        &format!(r#"{{"execution":{id},"token":"1:0","answer":{{"t":"string","v":"hi"}}}}"#),
    );
    assert_eq!(
        late,
        "This suspension token was already withdrawn by the runtime; a token is one-shot"
    );
    let done = step(&mut s, id);
    assert_eq!(text(done.get("value").and_then(|v| v.get("tag")).expect("tag")), "TimedOut");
}

#[test]
fn alternatives_ready_together_resolve_in_list_order() {
    let mut s = Session::new();
    let id = start(&mut s, SELECT, r#"["Wait"]"#);
    step(&mut s, id);
    // Timer and message seen in the same instant, timer listed first: the receive
    // (first in the choice) still wins and the timer is withdrawn.
    let together = ok(
        &mut s,
        "complete_together",
        &format!(
            r#"{{"execution":{id},"answers":[{{"token":"1:1","answer":{UNIT}}},{{"token":"1:0","answer":{{"t":"string","v":"hi"}}}}]}}"#
        ),
    );
    assert_eq!(together.get("delivered").map(Json::encode).as_deref(), Some(r#"["1:0"]"#));
    assert_eq!(listed(together.get("withdrawn")), ["0 Wait.Sleep(5) @1:1"]);
    let late = refused(
        &mut s,
        "complete",
        &format!(r#"{{"execution":{id},"token":"1:1","answer":{UNIT}}}"#),
    );
    assert!(late.contains("withdrawn by the runtime"), "{late}");
    let done = step(&mut s, id);
    assert_eq!(
        done.encode(),
        r#"{"status":"done","value":{"t":"variant","named":"Next","tag":"Received","fields":[{"t":"string","v":"hi"}]}}"#
    );
}

#[test]
fn a_refused_batch_changes_nothing() {
    let mut s = Session::new();
    let id = start(&mut s, SELECT, r#"["Wait"]"#);
    step(&mut s, id);
    // The receive's answer is ill-typed: nothing is delivered.
    let message = refused(
        &mut s,
        "complete_together",
        &format!(
            r#"{{"execution":{id},"answers":[{{"token":"1:1","answer":{UNIT}}},{{"token":"1:0","answer":{UNIT}}}]}}"#
        ),
    );
    assert!(message.contains("answer to Wait.Receive"), "{message}");
    assert_eq!(outstanding(&mut s, id).len(), 2);
    let malformed =
        refused(&mut s, "complete_together", &format!(r#"{{"execution":{id},"answers":[1]}}"#));
    assert!(malformed.contains("answers must be"), "{malformed}");
    let duplicate = refused(
        &mut s,
        "complete_together",
        &format!(
            r#"{{"execution":{id},"answers":[{{"token":"1:1","answer":{UNIT}}},{{"token":"1:1","answer":{UNIT}}}]}}"#
        ),
    );
    assert!(!duplicate.is_empty());
    assert_eq!(outstanding(&mut s, id).len(), 2);
}

const FAIL_FAST: &str = r#"
effect Log =
    | Ev(label: String) -> Unit

error Boom

fn main() requires Log {
    Task.scope(fn() {
        let b = Task.Fork(fn() {
            bracket(fn() { 0 }, fn(_) { Log.Ev("b released") }, fn(_) { Log.Ev("b") })
        })
        let a = Task.Fork(fn() { Boom })
        (a.Join!, b.Join)
    })!
}
"#;

#[test]
fn a_failing_sibling_withdraws_requests_and_runs_cleanup() {
    let mut s = Session::new();
    let id = start(&mut s, FAIL_FAST, r#"["Log"]"#);
    // b parks on Log.Ev("b"); a fails in the same step: b's request is withdrawn
    // and its release asks the host.
    let first = step(&mut s, id);
    assert_eq!(status(&first), "suspended");
    assert_eq!(listed(first.get("withdrawn")), ["0.0 Log.Ev(b) @1:0"]);
    assert_eq!(outstanding(&mut s, id), ["0.0 Log.Ev(b released) @1:1"]);
    let late = refused(
        &mut s,
        "complete",
        &format!(r#"{{"execution":{id},"token":"1:0","answer":{UNIT}}}"#),
    );
    assert!(late.contains("withdrawn by the runtime"), "{late}");
    complete(&mut s, id, "1:1", UNIT);
    let done = step(&mut s, id);
    assert_eq!(
        done.encode(),
        r#"{"status":"done","value":{"t":"variant","family":"Result","tag":"Err","fields":[{"t":"variant","family":"error","tag":"Boom","fields":[]}]}}"#
    );
    assert_eq!(s.counts().1, 1);
}

const CLEANUP: &str = r#"
effect Log =
    | Ev(label: String) -> Unit

fn main() requires Log {
    Task.scope(fn() {
        let a = Task.Fork(fn() {
            bracket(fn() { 0 }, fn(_) { Log.Ev("a released") }, fn(_) { Log.Ev("a") })
        })
        bracket(fn() { 0 }, fn(_) { Log.Ev("root released") }, fn(_) { Log.Ev("root") })
        a.Join
    })
}
"#;

#[test]
fn cancelling_one_request_unwinds_every_task_and_runs_every_release() {
    let mut s = Session::new();
    let id = start(&mut s, CLEANUP, r#"["Log"]"#);
    step(&mut s, id);
    assert_eq!(outstanding(&mut s, id), ["0 Log.Ev(root) @1:0", "0.0 Log.Ev(a) @1:1"]);
    let cancel = ok(&mut s, "cancel", &format!(r#"{{"execution":{id},"token":"1:0"}}"#));
    assert_eq!(cancel.encode(), r#"{"cancel":"unwinding"}"#);
    let mut withdrawn = Vec::new();
    let mut released = Vec::new();
    loop {
        let st = step(&mut s, id);
        withdrawn.extend(listed(st.get("withdrawn")));
        match status(&st).as_str() {
            "suspended" => {
                for item in outstanding(&mut s, id) {
                    let token = item.rsplit_once('@').expect("token").1.to_owned();
                    released.push(item);
                    let answer = complete(&mut s, id, &token, UNIT);
                    withdrawn.extend(listed(answer.get("withdrawn")));
                }
            }
            "cancelled" => break,
            other => panic!("unexpected {other}"),
        }
    }
    assert_eq!(withdrawn, ["0.0 Log.Ev(a) @1:1"]);
    released.sort();
    assert_eq!(released.len(), 2, "{released:?}");
    assert!(released[0].starts_with("0 Log.Ev(root released)"), "{released:?}");
    assert!(released[1].starts_with("0.0 Log.Ev(a released)"), "{released:?}");
    // The cancelling token and the withdrawn one are spent, each in its words.
    let reuse = refused(&mut s, "cancel", &format!(r#"{{"execution":{id},"token":"1:0"}}"#));
    assert!(reuse.contains("already finished") || reuse.contains("already cancelled"), "{reuse}");
    // A finished execution is freed by the host: nothing leaks.
    ok(&mut s, "drop_execution", &format!(r#"{{"execution":{id}}}"#));
    assert_eq!(s.counts().1, 0);
}

#[test]
fn tokens_of_other_executions_and_unissued_tokens_are_refused() {
    let mut s = Session::new();
    let id = start(&mut s, FORK_ORDER, r#"["Log"]"#);
    step(&mut s, id);
    let other = refused(
        &mut s,
        "complete",
        &format!(r#"{{"execution":{id},"token":"9:0","answer":{UNIT}}}"#),
    );
    assert_eq!(other, "This token belongs to another execution");
    let unissued = refused(
        &mut s,
        "complete",
        &format!(r#"{{"execution":{id},"token":"1:7","answer":{UNIT}}}"#),
    );
    assert_eq!(unissued, "This token was not issued by this execution");
}
