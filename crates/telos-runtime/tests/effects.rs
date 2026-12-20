//! Effects and handlers beyond the reference corpus: host requests through one-shot
//! tokens, depth far beyond any native stack, discarded continuations, and the
//! collector seeing scopes that only continuations and installations keep alive.

use telos_core::{Phase, Source};
use telos_runtime::{Cancel, Limits, Program, Run, Step, Token, Value, codes, value::format_value};

const COUNTER: &str = "
effect Counter =
    | Next -> Int
impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}
";

const HOSTED: &str = "
effect Approval =
    | Wait(text: String) -> Bool
fn review(text: String) -> (Int, Bool) {
    {
        let n = Counter.Next
        let ok = Approval.Wait(text)
        if ok { (n, true) } else { (0 - n, false) }
    } given counting_from(1)
}
";

fn program(text: &str) -> Program {
    let source = Source::new("test", format!("{COUNTER}{text}")).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads")
}

fn call(p: &Program, name: &str, args: Vec<Value>) -> String {
    match p.call(name, args) {
        Ok(v) => format_value(&v),
        Err(d) => format!("{}: {}", d.code, d.message),
    }
}

/// Step until the run is done, failed or suspended; counts pauses.
fn advance(run: &mut Run, budget: u64) -> (Step, u32) {
    let mut pauses = 0;
    loop {
        match run.step(budget) {
            Step::Paused => pauses += 1,
            other => return (other, pauses),
        }
    }
}

fn suspended(run: &mut Run) -> (Token, String) {
    match advance(run, u64::MAX).0 {
        Step::Suspended { token, request } => {
            let args: Vec<String> = request.args.iter().map(format_value).collect();
            (token, format!("{}.{}({})", request.effect, request.op, args.join(", ")))
        }
        other => panic!("expected a suspension, got {other:?}"),
    }
}

fn done(run: &mut Run) -> String {
    match advance(run, u64::MAX).0 {
        Step::Done(v) => format_value(&v),
        other => panic!("expected a value, got {other:?}"),
    }
}

// --- the host boundary ----------------------------------------------------------------

#[test]
fn the_host_answers_one_request_through_a_one_shot_token() {
    let p = program(HOSTED);
    let mut run = p.start("review", vec![Value::str("draft")]).expect("starts");
    let (token, request) = suspended(&mut run);
    assert_eq!(request, "Approval.Wait(\"draft\")");
    assert!(run.pending(token).is_some());
    // Stepping a suspended run reports the same request without running.
    assert!(matches!(run.step(1), Step::Suspended { token: t, .. } if t == token));
    run.complete(token, Value::Bool(false)).expect("accepted");
    assert_eq!(done(&mut run), "(-1, false)");
    let again = run.complete(token, Value::Bool(true)).expect_err("one-shot");
    assert_eq!((again.phase, again.code), (Phase::Host, codes::HOST_CALL));
    assert!(again.message.contains("already completed or cancelled"), "{}", again.message);
    assert!(run.cancel(token).is_err());
    assert!(run.pending(token).is_none());
}

#[test]
fn an_ill_typed_answer_is_rejected_and_leaves_the_request_pending() {
    let p = program(HOSTED);
    let mut run = p.start("review", vec![Value::str("draft")]).expect("starts");
    let (token, _) = suspended(&mut run);
    let bad = run.complete(token, Value::str("yes")).expect_err("ill-typed");
    assert_eq!(bad.message, "Expected Bool for answer to Approval.Wait, got \"yes\"");
    run.complete(token, Value::Bool(true)).expect("still pending");
    assert_eq!(done(&mut run), "(1, true)");
}

#[test]
fn a_record_answer_needs_its_fields_and_no_others() {
    use std::rc::Rc;
    use telos_runtime::value::Record;
    let record = |fields: Vec<(&str, Value)>| {
        Value::Record(Rc::new(Record::new(
            fields.into_iter().map(|(n, v)| (n.into(), v)).collect(),
        )))
    };
    let p = program(
        "effect Ask =
            | Who -> { name: String, age: Int }
            | Any -> { name: String, ..R }
         fn main() { (Ask.Who, Ask.Any) }",
    );
    let mut run = p.start("main", vec![]).expect("starts");
    let (token, _) = suspended(&mut run);
    let bad = run.complete(token, Value::int(1)).expect_err("not a record");
    assert_eq!(bad.message, "Expected a record for answer to Ask.Who, got 1");
    let bad = run.complete(token, record(vec![("name", Value::str("Ada"))])).expect_err("missing");
    assert!(bad.message.starts_with("Expected field age in answer to Ask.Who"), "{}", bad.message);
    let bad = run
        .complete(token, record(vec![("name", Value::str("Ada")), ("age", Value::str("36"))]))
        .expect_err("ill-typed field");
    assert_eq!(bad.message, "Expected Int for answer to Ask.Who, got \"36\"");
    let extra = vec![("name", Value::str("Ada")), ("age", Value::int(36)), ("x", Value::Unit)];
    let bad = run.complete(token, record(extra)).expect_err("closed");
    assert!(bad.message.starts_with("Unexpected field x in answer to Ask.Who"), "{}", bad.message);
    run.complete(token, record(vec![("age", Value::int(36)), ("name", Value::str("Ada"))]))
        .expect("accepted");
    let (token, _) = suspended(&mut run);
    // A row variable admits further fields.
    run.complete(token, record(vec![("name", Value::str("Bo")), ("x", Value::Unit)]))
        .expect("open record");
    assert_eq!(done(&mut run), "({ age: 36, name: \"Ada\" }, { name: \"Bo\", x: () })");
}

#[test]
fn each_suspension_gets_a_new_token_and_old_ones_stay_dead() {
    let p = program(
        "effect Ask =
            | Get(n: Int) -> Int
         fn main() { Ask.Get(1) + Ask.Get(2) * 10 }",
    );
    let mut run = p.start("main", vec![]).expect("starts");
    let (first, request) = suspended(&mut run);
    assert_eq!(request, "Ask.Get(1)");
    run.complete(first, Value::int(3)).expect("accepted");
    let (second, request) = suspended(&mut run);
    assert_eq!(request, "Ask.Get(2)");
    assert_ne!(first, second);
    assert!(run.complete(first, Value::int(0)).is_err(), "a stale token reaches nothing");
    let unknown = Token::from_bits(second.to_bits() + (1 << 32));
    let e = run.complete(unknown, Value::int(0)).expect_err("never issued");
    assert!(e.message.contains("not issued"), "{}", e.message);
    run.complete(second, Value::int(4)).expect("accepted");
    assert_eq!(done(&mut run), "43");
}

#[test]
fn cancelling_unwinds_the_run_and_consumes_the_token() {
    let p = program(HOSTED);
    let mut run = p.start("review", vec![Value::str("draft")]).expect("starts");
    let (token, _) = suspended(&mut run);
    assert!(run.machine().depth() > 0);
    assert_eq!(run.cancel(token).expect("cancelled"), Cancel::Unwinding);
    assert!(matches!(run.step(u64::MAX), Step::Cancelled), "nothing to clean up");
    assert_eq!(run.machine().depth(), 0, "the suspended frames are dropped");
    let late = run.complete(token, Value::Bool(true)).expect_err("late completion");
    assert!(late.message.contains("already completed or cancelled"));
    assert!(matches!(run.step(1), Step::Failed(_)), "a cancelled run stays finished");
}

#[test]
fn an_eager_call_rejects_a_request_that_reaches_the_host() {
    let p = program(HOSTED);
    assert_eq!(
        call(&p, "review", vec![Value::str("x")]),
        "host-call: Unhandled operation Approval.Wait: the host does not provide Approval"
    );
}

#[test]
fn a_host_request_from_deep_inside_handlers_and_recursion() {
    // The request passes 10k installations of another effect and 10k calls.
    let p = program(
        "effect Ask =
            | Get -> Int
         effect Other =
            | Ping -> Int
         impl pong() for Other {
            Ping => 0
         }
         fn nest(n) { if n == 0 { Ask.Get + Counter.Next } else { nest(n - 1) given pong() } }
         fn main() { nest(10000) given counting_from(5) }",
    );
    let mut run = p.start("main", vec![]).expect("starts");
    let (token, request) = suspended(&mut run);
    assert_eq!(request, "Ask.Get()");
    run.complete(token, Value::int(100)).expect("accepted");
    assert_eq!(done(&mut run), "105");
}

// --- stack safety -------------------------------------------------------------------------

#[test]
fn a_hundred_thousand_requests_to_an_implicit_clause() {
    let p = program(
        "fn sum(n) { if n == 0 { 0 } else { Counter.Next + sum(n - 1) } }
         fn main() { sum(100000) given counting_from(1) }",
    );
    assert_eq!(call(&p, "main", vec![]), "5000050000");
}

#[test]
fn a_hundred_thousand_nested_explicit_resumes() {
    // Each clause waits for its `resume` to return, so clauses nest 100k deep.
    let p = program(
        "impl fixed(value: Int) for Counter {
            Next, resume => resume(value) + 0
         }
         fn sum(n) { if n == 0 { 0 } else { Counter.Next + sum(n - 1) } }
         fn main() { sum(100000) given fixed(2) }",
    );
    assert_eq!(call(&p, "main", vec![]), "200000");
}

#[test]
fn a_hundred_thousand_nested_installations() {
    let p = program(
        "fn nest(n) { if n == 0 { Counter.Next } else { nest(n - 1) given counting_from(n) } }
         fn main() { nest(100000) }",
    );
    assert_eq!(call(&p, "main", vec![]), "1");
}

#[test]
fn discarding_deeply_nested_continuations() {
    // Every relay forwards from its clause, which runs outside it and captures the
    // relay's continuation; `stop` finally discards a chain of 100k continuations.
    let p = program(
        "impl relay() for Counter {
            Next => Counter.Next + 1
         }
         impl stop() for Counter {
            Next, resume => 0
         }
         fn nest(n) { if n == 0 { Counter.Next } else { nest(n - 1) given relay() } }
         fn main() { (nest(100000) given stop, nest(1000) given counting_from(0)) }",
    );
    assert_eq!(call(&p, "main", vec![]), "(0, 1000)");
}

#[test]
fn a_step_budget_pauses_inside_handlers_with_the_same_result() {
    let p = program(
        "fn main() {
            {
                let a = Counter.Next
                let middle = (Counter.Next, first.Next, second.Next) given counting_from(50) as second
                (a, middle, Counter.Next)
            } given counting_from(10) as first
         }",
    );
    let mut run = p.start("main", vec![]).expect("starts");
    let (step, pauses) = advance(&mut run, 1);
    let Step::Done(v) = step else { panic!("{step:?}") };
    assert_eq!(format_value(&v), "(10, (50, 11, 51), 12)");
    assert!(pauses > 50, "{pauses} pauses");
}

#[test]
fn the_frame_limit_holds_for_captured_continuations() {
    let p = program(
        "impl fixed(value: Int) for Counter {
            Next, resume => resume(value) + 0
         }
         fn sum(n) { if n == 0 { 0 } else { Counter.Next + sum(n - 1) } }
         fn main() { sum(1000000) given fixed(2) }",
    );
    let limits = Limits { max_frames: 20_000, ..Limits::default() };
    let mut run = p.start_with("main", vec![], limits).expect("starts");
    let Step::Failed(d) = advance(&mut run, u64::MAX).0 else { panic!("expected a failure") };
    assert_eq!(d.code, codes::FRAME_LIMIT);
}

// --- the collector ------------------------------------------------------------------------

const CHURN: &str = "
fn churn(n) { if n == 0 { 0 } else { let f = fn() { n }
 churn(n - 1) } }
";

#[test]
fn setup_scopes_survive_collections_while_installed() {
    let p = program(&format!(
        "{CHURN}
         fn main() {{ (Counter.Next, churn(50000), Counter.Next) given counting_from(3) }}"
    ));
    let mut run = p.start("main", vec![]).expect("starts");
    assert_eq!(done(&mut run), "(3, 0, 4)");
    assert!(run.machine().heap().collections() > 5);
}

#[test]
fn captured_continuations_keep_their_scopes_across_collections() {
    // While the clause churns, the body's scope (a, g) is reachable only through the
    // continuation `resume` holds.
    let p = program(&format!(
        "{CHURN}
         impl churny() for Counter {{
            Next, resume => {{
                churn(50000)
                resume(1)
            }}
         }}
         fn main() {{
            {{
                let a = 5
                let g = fn() {{ a }}
                Counter.Next + g()
            }} given churny
         }}"
    ));
    let mut run = p.start("main", vec![]).expect("starts");
    assert_eq!(done(&mut run), "6");
    assert!(run.machine().heap().collections() > 5);
}

#[test]
fn a_suspended_run_keeps_its_scopes_across_collections() {
    // Collections before and after the suspension; the installation's mutable cell and
    // the body's bindings survive both.
    let p = program(&format!(
        "{CHURN}
         effect Ask =
            | Get -> Int
         fn main() {{
            {{
                let a = Counter.Next
                churn(30000)
                let b = Ask.Get
                churn(30000)
                (a, b, Counter.Next)
            }} given counting_from(7)
         }}"
    ));
    let mut run = p.start("main", vec![]).expect("starts");
    let (token, _) = suspended(&mut run);
    run.complete(token, Value::int(-1)).expect("accepted");
    assert_eq!(done(&mut run), "(7, -1, 8)");
}

#[test]
fn many_short_installations_leave_no_garbage() {
    let p = program(
        "fn repeat(n, acc) { if n == 0 { acc } else { repeat(n - 1, acc + (Counter.Next given counting_from(n))) } }
         fn main() { repeat(100000, 0) }",
    );
    let mut run = p.start("main", vec![]).expect("starts");
    let mut peak = 0;
    let value = loop {
        match run.step(10_000) {
            Step::Paused => peak = peak.max(run.machine().heap().live()),
            Step::Done(v) => break format_value(&v),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(value, "5000050000");
    assert!(peak < 50_000, "peak {peak} live scopes");
}

#[test]
fn tail_calls_inside_one_handler_keep_its_state() {
    let p = program(
        "fn count(n) { if n == 0 { Counter.Next } else {
            let _ = Counter.Next
            count(n - 1)
        } }
        fn main() { count(10000) given counting_from(1) }",
    );
    let limits = Limits { max_frames: 16, ..Limits::default() };
    let mut run = p.start_with("main", vec![], limits).expect("starts");
    assert_eq!(done(&mut run), "10001");
}
