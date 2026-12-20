//! Selective waiting (spec §9.5; provisional host provider): a `Wait.Choose` of
//! `Wait.Sleep` and `Wait.Receive` leaves issues one host request per alternative in
//! depth-first list order; the first answer wins, its siblings are withdrawn and
//! refused afterwards, only the winner's `Wait.Map` transforms run, and cancelling
//! the waiting task withdraws every leaf. Alternatives the host delivers together
//! (`Run::complete_together`) resolve in depth-first list order (§9.5.2 rule 2).

use telos_core::Source;
use telos_runtime::{
    Cancel, Collection, Limits, Program, Run, Step, Token, Value, value::format_value,
};

const PRELUDE: &str = "
effect Log =
    | Ev(label: String) -> Unit
error Boom
type Next =
    | Received(String)
    | TimedOut
fn next(incoming: Effect<Wait, String>) -> Effect<Wait, Next> {
    let message = Effect<Wait>.Map(incoming, Received)
    let delay = Effect<Wait>.Sleep(seconds(5))
    let timeout = Effect<Wait>.Map(delay, fn(unit) {
        Log.Ev(\"timeout transform\")
        TimedOut
    })
    Effect<Wait>.Choose([message, timeout])
}
";

fn start(text: &str) -> Run {
    let source = Source::new("test", format!("{PRELUDE}{text}")).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    let limits = Limits { collection: Collection::EverySafePoint, ..Limits::default() };
    telos_check::prepare(&ast)
        .and_then(|c| Program::load_checked(&c))
        .expect("loads")
        .start_with("main", vec![], limits)
        .expect("starts")
}

fn advance(run: &mut Run) -> Step {
    loop {
        match run.step(u64::MAX) {
            Step::Paused => {}
            other => return other,
        }
    }
}

fn outstanding(run: &mut Run) -> Vec<(Token, String)> {
    match advance(run) {
        Step::Suspended { .. } => {}
        other => panic!("expected a suspension, got {other:?}"),
    }
    run.requests()
        .into_iter()
        .map(|r| {
            let args: Vec<String> = r.request.args.iter().map(format_value).collect();
            (
                r.token,
                format!("{} {}.{}({})", r.task, r.request.effect, r.request.op, args.join(", ")),
            )
        })
        .collect()
}

fn shown(requests: &[(Token, String)]) -> Vec<&str> {
    requests.iter().map(|(_, s)| s.as_str()).collect()
}

fn withdrawn(run: &mut Run) -> Vec<String> {
    run.take_withdrawn()
        .iter()
        .map(|w| format!("{} {}.{}", w.task, w.request.effect, w.request.op))
        .collect()
}

fn done(run: &mut Run) -> String {
    match advance(run) {
        Step::Done(v) => format_value(&v),
        Step::Failed(d) => format!("{}: {}", d.code, d.message),
        Step::Cancelled => "cancelled".into(),
        other => panic!("expected an outcome, got {other:?}"),
    }
}

const MAIN: &str = "fn main() { Effect.perform(next(Effect<Wait>.Receive(\"inbox\"))) }";

#[test]
fn a_choice_issues_one_request_per_alternative_in_list_order() {
    let mut run = start(MAIN);
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0 Wait.Receive(\"inbox\")", "0 Wait.Sleep(5)"]);
}

#[test]
fn a_received_message_wins_and_the_timer_is_withdrawn_and_refused() {
    let mut run = start(MAIN);
    let reqs = outstanding(&mut run);
    run.complete(reqs[0].0, Value::Str("hi".into())).expect("answers");
    assert_eq!(withdrawn(&mut run), ["0 Wait.Sleep"]);
    // The timer firing late cannot wake the choice again.
    assert!(run.complete(reqs[1].0, Value::Unit).is_err());
    assert_eq!(done(&mut run), "Received(\"hi\")");
}

#[test]
fn a_fired_timer_wins_without_consuming_a_message() {
    let mut run = start(MAIN);
    let reqs = outstanding(&mut run);
    run.complete(reqs[1].0, Value::Unit).expect("answers");
    assert_eq!(withdrawn(&mut run), ["0 Wait.Receive"]);
    // The message source keeps its message: the losing receive is refused.
    assert!(run.complete(reqs[0].0, Value::Str("hi".into())).is_err());
    // The winner's transform runs in the task, after the decision.
    let after = outstanding(&mut run);
    assert_eq!(shown(&after), ["0 Log.Ev(\"timeout transform\")"]);
    run.complete(after[0].0, Value::Unit).expect("answers");
    assert_eq!(done(&mut run), "TimedOut");
}

#[test]
fn an_answer_of_the_wrong_type_leaves_the_choice_pending() {
    let mut run = start(MAIN);
    let reqs = outstanding(&mut run);
    assert!(run.complete(reqs[0].0, Value::Unit).is_err());
    run.complete(reqs[0].0, Value::Str("ok".into())).expect("answers after a refusal");
    assert_eq!(done(&mut run), "Received(\"ok\")");
}

#[test]
fn nested_choices_flatten_depth_first_and_maps_compose_innermost_first() {
    let src = "
fn main() {
    let a = Effect<Wait>.Map(Effect<Wait>.Receive(\"a\"), fn(s) { 1 })
    let b = Effect<Wait>.Map(Effect<Wait>.Receive(\"b\"), fn(s) { 2 })
    let inner = Effect<Wait>.Map(Effect<Wait>.Choose([a, b]), fn(n) { n * 10 })
    let late = Effect<Wait>.Map(Effect<Wait>.Sleep(seconds(1)), fn(u) { 0 })
    Effect.perform(Effect<Wait>.Choose([inner, late]))
}
";
    let mut run = start(src);
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0 Wait.Receive(\"a\")", "0 Wait.Receive(\"b\")", "0 Wait.Sleep(1)"]);
    run.complete(reqs[0].0, Value::Str("x".into())).expect("answers");
    assert_eq!(withdrawn(&mut run), ["0 Wait.Receive", "0 Wait.Sleep"]);
    assert_eq!(done(&mut run), "10");
}

#[test]
fn a_primitive_leaf_invoked_alone_is_an_ordinary_request() {
    let mut run = start("fn main() { Effect.perform(Effect<Wait>.Sleep(seconds(2))) }");
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0 Wait.Sleep(2)"]);
    run.complete(reqs[0].0, Value::Unit).expect("answers");
    assert_eq!(done(&mut run), "()");
}

#[test]
fn choices_in_sibling_tasks_are_independent() {
    let src = "
fn main() {
    Task.scope(fn() {
        let a = Task.Fork(fn() { Effect.perform(next(Effect<Wait>.Receive(\"a\"))) })
        let b = Task.Fork(fn() { Effect.perform(next(Effect<Wait>.Receive(\"b\"))) })
        (a.Join, b.Join)
    })
}
";
    let mut run = start(src);
    let reqs = outstanding(&mut run);
    assert_eq!(
        shown(&reqs),
        [
            "0.0 Wait.Receive(\"a\")",
            "0.0 Wait.Sleep(5)",
            "0.1 Wait.Receive(\"b\")",
            "0.1 Wait.Sleep(5)",
        ]
    );
    run.complete(reqs[2].0, Value::Str("bee".into())).expect("answers");
    assert_eq!(withdrawn(&mut run), ["0.1 Wait.Sleep"]);
    run.complete(reqs[0].0, Value::Str("ay".into())).expect("answers");
    assert_eq!(withdrawn(&mut run), ["0.0 Wait.Sleep"]);
    assert_eq!(done(&mut run), "Ok((Received(\"ay\"), Received(\"bee\")))");
}

#[test]
fn a_failing_sibling_cancels_a_waiting_choice_and_withdraws_every_leaf() {
    let src = "
fn main() {
    Task.scope(fn() {
        let w = Task.Fork(fn() { Effect.perform(next(Effect<Wait>.Receive(\"a\"))) })
        let f = Task.Fork(fn() {
            Log.Ev(\"fail\")
            Boom
        })
        (f.Join!, w.Join)
    })!
}
";
    let mut run = start(src);
    let reqs = outstanding(&mut run);
    assert_eq!(
        shown(&reqs),
        ["0.0 Wait.Receive(\"a\")", "0.0 Wait.Sleep(5)", "0.1 Log.Ev(\"fail\")"]
    );
    run.complete(reqs[2].0, Value::Unit).expect("answers");
    let out = done(&mut run);
    assert_eq!(out, "Err(Boom)");
    assert_eq!(withdrawn(&mut run), ["0.0 Wait.Receive", "0.0 Wait.Sleep"]);
    assert!(run.complete(reqs[0].0, Value::Str("late".into())).is_err());
}

#[test]
fn host_cancellation_of_a_waiting_choice_cancels_the_run() {
    let mut run = start(MAIN);
    let reqs = outstanding(&mut run);
    match run.cancel(reqs[0].0).expect("cancels") {
        Cancel::Unwinding => {}
        Cancel::Deferred => panic!("nothing masks this cancellation"),
    }
    assert_eq!(done(&mut run), "cancelled");
}

#[test]
fn an_installed_wait_implementation_cannot_serve_a_choice() {
    let src = "
impl local() for Wait {
    Sleep(_) => ()
    Receive(_) => \"local\"
}
fn main() {
    Effect.perform(next(Effect<Wait>.Receive(\"a\"))) given local()
}
";
    let source = Source::new("test", format!("{PRELUDE}{src}")).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    let out = match telos_check::prepare(&ast)
        .and_then(|c| Program::load_checked(&c))
        .and_then(|p| p.call("main", vec![]))
    {
        Ok(v) => format_value(&v),
        Err(d) => d.message.to_string(),
    };
    assert!(out.contains("served by the host"), "{out}");
}

#[test]
fn an_empty_choice_waits_until_cancelled() {
    let src = "
fn main() {
    Task.scope(fn() {
        let w = Task.Fork(fn() { Effect.perform(Effect<Wait>.Choose([])) })
        let f = Task.Fork(fn() { Boom })
        (f.Join!, w.Join)
    })!
}
";
    let mut run = start(src);
    assert_eq!(done(&mut run), "Err(Boom)");
}

#[test]
fn alternatives_ready_together_resolve_in_depth_first_order() {
    // The host saw the timer fire and a message arrive in the same instant and
    // delivers both in one check, timer first: the receive (branch 0) still wins.
    let mut run = start(MAIN);
    let reqs = outstanding(&mut run);
    let delivered = run
        .complete_together(vec![(reqs[1].0, Value::Unit), (reqs[0].0, Value::Str("hi".into()))])
        .expect("delivers");
    assert_eq!(delivered, [reqs[0].0]);
    assert_eq!(withdrawn(&mut run), ["0 Wait.Sleep"]);
    assert!(run.complete(reqs[1].0, Value::Unit).is_err());
    assert_eq!(done(&mut run), "Received(\"hi\")");
}

#[test]
fn a_batch_settles_each_decision_once_and_refuses_as_a_whole() {
    let src = "
fn main() {
    Task.scope(fn() {
        let a = Task.Fork(fn() { Effect.perform(next(Effect<Wait>.Receive(\"a\"))) })
        let b = Task.Fork(fn() { Effect.perform(next(Effect<Wait>.Receive(\"b\"))) })
        (a.Join, b.Join)
    })
}
";
    let mut run = start(src);
    let reqs = outstanding(&mut run);
    // An ill-typed entry refuses the whole batch: nothing is delivered.
    assert!(
        run.complete_together(vec![(reqs[1].0, Value::Unit), (reqs[2].0, Value::Unit)]).is_err()
    );
    assert!(withdrawn(&mut run).is_empty());
    // Both timers fire together: one winner per decision.
    let delivered = run
        .complete_together(vec![(reqs[3].0, Value::Unit), (reqs[1].0, Value::Unit)])
        .expect("delivers");
    assert_eq!(delivered, [reqs[3].0, reqs[1].0]);
    assert_eq!(withdrawn(&mut run), ["0.1 Wait.Receive", "0.0 Wait.Receive"]);
    // Duplicate tokens are refused.
    assert!(
        run.complete_together(vec![(reqs[0].0, Value::Unit), (reqs[0].0, Value::Unit)]).is_err()
    );
}
