//! Structured concurrency (spec §9; provisional API `Task.scope`, `Task.Fork`,
//! `tasks.Fork`, `handle.Join`) on the reference scheduler (§9.3): deterministic
//! turn order, several outstanding host requests with task identity, fail-fast
//! cancellation with cleanup, inherited handlers, host cancellation of the whole run
//! and collection with parked tasks.

use telos_core::Source;
use telos_runtime::{Cancel, Collection, Limits, Program, Run, Step, Token, value::format_value};

const PRELUDE: &str = "
effect Log =
    | Ev(label: String) -> Unit
effect Ask =
    | Get(label: String) -> Int
effect Counter =
    | Next -> Int
impl resuming() for Ask {
    Get(_), resume => resume(1)
}
impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}
error Boom
";

fn program(text: &str) -> Program {
    let source = Source::new("test", format!("{PRELUDE}{text}")).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads")
}

fn start(text: &str, every_safe_point: bool) -> Run {
    let limits = if every_safe_point {
        Limits { collection: Collection::EverySafePoint, ..Limits::default() }
    } else {
        Limits::default()
    };
    program(text).start_with("main", vec![], limits).expect("starts")
}

fn call(text: &str) -> String {
    match program(text).call("main", vec![]) {
        Ok(v) => format_value(&v),
        Err(d) => format!("{}: {}", d.code, d.message),
    }
}

fn advance(run: &mut Run) -> Step {
    loop {
        match run.step(u64::MAX) {
            Step::Paused => {}
            other => return other,
        }
    }
}

/// Run until no task can run; the outstanding requests as `path Effect.Op(args)`.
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

fn done(run: &mut Run) -> String {
    match advance(run) {
        Step::Done(v) => format_value(&v),
        Step::Failed(d) => format!("{}: {}", d.code, d.message),
        Step::Cancelled => "cancelled".into(),
        other => panic!("expected an outcome, got {other:?}"),
    }
}

#[test]
fn a_scope_joins_its_children_and_wraps_its_value() {
    let src = "
fn main() {
    Task.scope(fn(tasks) {
        let a = tasks.Fork(fn() { 1 })
        let b = Task.Fork(fn() { 2 })
        a.Join + b.Join
    })
}
";
    assert_eq!(call(src), "Ok(3)");
}

#[test]
fn children_run_in_fork_order_and_requests_carry_task_paths() {
    let src = "
fn main() {
    Task.scope(fn() {
        let a = Task.Fork(fn() { Ask.Get(\"a\") })
        let b = Task.Fork(fn() { Ask.Get(\"b\") })
        a.Join * 10 + b.Join
    })
}
";
    let mut run = start(src, true);
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0.0 Ask.Get(\"a\")", "0.1 Ask.Get(\"b\")"]);
    // Answer out of order: the second child first.
    run.complete(reqs[1].0, telos_runtime::Value::int(2)).expect("answers");
    let reqs2 = outstanding(&mut run);
    assert_eq!(shown(&reqs2), ["0.0 Ask.Get(\"a\")"]);
    assert_eq!(reqs2[0].0, reqs[0].0, "a request keeps its token");
    run.complete(reqs[0].0, telos_runtime::Value::int(1)).expect("answers");
    assert_eq!(done(&mut run), "Ok(12)");
}

#[test]
fn a_failing_child_cancels_its_siblings_and_their_cleanup_runs() {
    let src = "
fn main() {
    Task.scope(fn() {
        let b = Task.Fork(fn() {
            bracket(fn() { 0 }, fn(_) { Log.Ev(\"released\") }, fn(_) { Log.Ev(\"b\") })
        })
        let a = Task.Fork(fn() { Log.Ev(\"a\")
            Boom })
        (a.Join!, b.Join)
    })
}
";
    let mut run = start(src, true);
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0.0 Log.Ev(\"b\")", "0.1 Log.Ev(\"a\")"]);
    run.complete(reqs[1].0, telos_runtime::Value::Unit).expect("answers");
    // `a` fails: `b` is cancelled at its request, which the runtime withdraws, and
    // its release runs.
    let reqs2 = outstanding(&mut run);
    let withdrawn: Vec<Token> = run.take_withdrawn().into_iter().map(|w| w.token).collect();
    assert_eq!(withdrawn, vec![reqs[0].0]);
    assert_eq!(shown(&reqs2), ["0.0 Log.Ev(\"released\")"]);
    run.complete(reqs2[0].0, telos_runtime::Value::Unit).expect("answers");
    assert_eq!(done(&mut run), "Err(Boom)");
}

#[test]
fn a_child_uses_the_handlers_installed_around_its_scope() {
    let src = "
fn main() {
    {
        Task.scope(fn() {
            let a = Task.Fork(fn() { Counter.Next })
            let b = Task.Fork(fn() { Counter.Next })
            (a.Join, b.Join)
        })
    } given counting_from(10)
}
";
    assert_eq!(call(src), "Ok((10, 11))");
}

#[test]
fn a_child_that_resumes_an_inherited_handler_explicitly_is_a_defect() {
    let src = "
fn kid() {
    Task.scope(fn() { Task.Fork(fn() { Ask.Get(\"y\") }).Join })
}
fn run_kid() {
    kid() given resuming()
}
";
    let p = program(src);
    let out = match p.call("run_kid", vec![]) {
        Ok(v) => format_value(&v),
        Err(d) => format!("{}: {}", d.code, d.message),
    };
    assert!(out.contains("resume"), "{out}");
}

#[test]
fn host_cancellation_unwinds_every_task() {
    let src = "
fn main() {
    Task.scope(fn() {
        let a = Task.Fork(fn() {
            bracket(fn() { 0 }, fn(_) { Log.Ev(\"a released\") }, fn(_) { Log.Ev(\"a\") })
        })
        bracket(fn() { 0 }, fn(_) { Log.Ev(\"root released\") }, fn(_) { Log.Ev(\"root\") })
        a.Join
    })
}
";
    let mut run = start(src, true);
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0 Log.Ev(\"root\")", "0.0 Log.Ev(\"a\")"]);
    assert_eq!(run.cancel(reqs[0].0).expect("cancels"), Cancel::Unwinding);
    let mut released = Vec::new();
    loop {
        match advance(&mut run) {
            Step::Suspended { .. } => {
                for (token, label) in outstanding_now(&run) {
                    released.push(label);
                    run.complete(token, telos_runtime::Value::Unit).expect("answers");
                }
            }
            Step::Cancelled => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    released.sort();
    assert_eq!(released, ["0 Log.Ev(\"root released\")", "0.0 Log.Ev(\"a released\")"]);
}

fn outstanding_now(run: &Run) -> Vec<(Token, String)> {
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

#[test]
fn fork_outside_a_scope_is_a_defect() {
    assert!(call("fn main() { Task.Fork(fn() { 1 }) }").contains("outside a Task.scope"));
}

#[test]
fn a_scope_waits_for_children_it_did_not_join() {
    let src = "
fn main() {
    Task.scope(fn() {
        Task.Fork(fn() { Ask.Get(\"a\") })
        7
    })
}
";
    let mut run = start(src, false);
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0.0 Ask.Get(\"a\")"]);
    run.complete(reqs[0].0, telos_runtime::Value::int(1)).expect("answers");
    assert_eq!(done(&mut run), "Ok(7)");
}

#[test]
fn a_request_issued_and_withdrawn_in_one_step_is_still_reported() {
    let src = "
fn main() {
    Task.scope(fn() {
        let b = Task.Fork(fn() { Log.Ev(\"b\") })
        let a = Task.Fork(fn() { Boom })
        (a.Join!, b.Join)
    })!
}
";
    let mut run = start(src, false);
    let out = done(&mut run);
    let w: Vec<String> = run.take_withdrawn().iter().map(|w| w.task.to_string()).collect();
    assert_eq!((out.as_str(), w), ("Err(Boom)", vec!["0.0".to_owned()]));
}

// --- actors (§9.4; provisional API `actor(implementation, f)`) -----------------------

const STORE: &str = "
effect Store =
    | Put(x: Int) -> Unit
    | All -> Int
impl store() for Store {
    mut items = 0
    Put(x) => {
        Log.Ev(\"put\")
        items = items * 10 + x
    }
    All => items
}
";

#[test]
fn an_actor_serves_the_tasks_of_its_callback() {
    let src = "
fn main() {
    actor(counting_from(5), fn() {
        Task.scope(fn() {
            let a = Task.Fork(fn() { Counter.Next })
            let b = Task.Fork(fn() { Counter.Next })
            a.Join + b.Join + Counter.Next
        })!
    })
}
";
    assert_eq!(call(src), "Ok(18)");
}

#[test]
fn an_actor_runs_one_operation_at_a_time_on_its_owner() {
    let src = format!(
        "{STORE}
fn main() {{
    actor(store(), fn() {{
        Task.scope(fn() {{
            let a = Task.Fork(fn() {{ Store.Put(1) }})
            let b = Task.Fork(fn() {{ Store.Put(2) }})
            a.Join
            b.Join
            Store.All
        }})!
    }})
}}
"
    );
    let mut run = start(&src, true);
    // The owner is the installing task's first child; the second call waits in the
    // mailbox while the first one's clause waits on the host.
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0.0 Log.Ev(\"put\")"]);
    run.complete(reqs[0].0, telos_runtime::Value::Unit).expect("answers");
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0.0 Log.Ev(\"put\")"]);
    run.complete(reqs[0].0, telos_runtime::Value::Unit).expect("answers");
    assert_eq!(done(&mut run), "Ok(12)");
}

#[test]
fn an_accepted_call_finishes_when_its_caller_is_cancelled() {
    let src = format!(
        "{STORE}
fn main() {{
    actor(store(), fn() {{
        let r = Task.scope(fn() {{
            let a = Task.Fork(fn() {{ Store.Put(1) }})
            let b = Task.Fork(fn() {{ Boom }})
            b.Join!
        }})
        (r, Store.All)
    }})
}}
"
    );
    let mut run = start(&src, true);
    let reqs = outstanding(&mut run);
    // `b` failed and cancelled `a`, whose call the owner had already accepted: the
    // owner's request stays outstanding and the operation completes.
    assert_eq!(shown(&reqs), ["0.0 Log.Ev(\"put\")"]);
    assert!(run.take_withdrawn().is_empty());
    run.complete(reqs[0].0, telos_runtime::Value::Unit).expect("answers");
    assert_eq!(done(&mut run), "(Err(Boom), 1)");
}

#[test]
fn a_failing_actor_setup_skips_the_callback() {
    let src = "
effect Ignored =
    | Nothing -> Unit
fn checked(n: Int) -> Result<Int, Boom> {
    if n < 0 { Boom }
    n
}
impl strict(n: Int) for Ignored {
    let limit = checked(n)!
    Nothing => ()
}
fn main() {
    actor(strict(-1), fn() { Log.Ev(\"body\") })
}
";
    assert_eq!(call(src), "Err(Boom)");
}

#[test]
fn leaving_an_actor_early_cancels_its_owner_and_runs_its_cleanup() {
    let src = "
effect Ignored =
    | Nothing -> Unit
impl guarded() for Ignored {
    Nothing => ()
}
fn main() {
    boundary(fn(out) {
        bracket(fn() { 0 }, fn(_) { Log.Ev(\"released\") }, fn(_) {
            actor(guarded(), fn() { out(7) })
        })
    })
}
";
    let mut run = start(src, true);
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0 Log.Ev(\"released\")"]);
    run.complete(reqs[0].0, telos_runtime::Value::Unit).expect("answers");
    assert_eq!(done(&mut run), "7");
}

#[test]
fn the_actor_case_counts_both_increments() {
    // `conformance/extensions/cases/concurrency/actor.telos`: under the provisional
    // result shape (§9.4) the wrapper gives f's value once the owner settles.
    let text = include_str!("../../../conformance/extensions/cases/concurrency/actor.telos");
    let source = Source::new("actor.telos", text).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    let p = telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads");
    let v = p.call("example", vec![]).expect("runs");
    // Unchecked, the callback (it holds a `!`) completes with `Ok` (§8.3.1); through
    // the checker the scope's empty error set elaborates it to `2` (`telos run`).
    assert_eq!(format_value(&v), "Ok(2)");
}

#[test]
fn a_task_forked_past_its_actor_is_a_defect_before_any_host_request() {
    // The child is forked into the outer scope, so it outlives the actor's callback
    // and inherits its forwarding capability. Using it is a defect raised at the
    // call, not a request to the host.
    let src = "
fn main() {
    Task.scope(fn(tasks) {
        let late = actor(counting_from(0), fn() {
            tasks.Fork(fn() { Counter.Next })
        })
        late.Join
    })
}
";
    let mut run = start(src, true);
    let out = done(&mut run);
    assert!(
        out.starts_with("inactive-installation: The actor serving Counter has stopped"),
        "{out}"
    );
    assert!(run.requests().is_empty());
}

#[test]
fn a_closure_returned_from_an_actor_resolves_where_it_is_called() {
    // A nested function resolves its requirements at invocation (§5.6.1): the
    // closure does not carry the actor's capability, so it reaches neither the
    // stopped actor nor a defect, but the caller's installation.
    let src = "
fn main() {
    let next = actor(counting_from(100), fn() {
        Counter.Next
        fn() { Counter.Next }
    })
    next() given counting_from(5)
}
";
    assert_eq!(call(src), "5");
}

/// Run with every outstanding request answered `()` until the run ends; the
/// requests answered, sorted, and the outcome.
fn drain(run: &mut Run) -> (Vec<String>, String) {
    let mut answered = Vec::new();
    loop {
        match advance(run) {
            Step::Suspended { .. } => {
                for (token, label) in outstanding_now(run) {
                    answered.push(label);
                    run.complete(token, telos_runtime::Value::Unit).expect("answers");
                }
            }
            Step::Failed(d) => {
                answered.sort();
                return (answered, format!("{}: {}", d.code, d.message));
            }
            other => {
                answered.sort();
                return (answered, format!("{other:?}"));
            }
        }
    }
}

#[test]
fn a_defect_in_a_child_cancels_the_run_and_runs_every_cleanup_first() {
    let src = "
fn deep(n: Int) -> Int { deep(n + 1) + 1 }
fn main() {
    bracket(fn() { 0 }, fn(_) { Log.Ev(\"root released\") }, fn(_) {
        Task.scope(fn() {
            let b = Task.Fork(fn() {
                bracket(fn() { 0 }, fn(_) { Log.Ev(\"b released\") }, fn(_) { Log.Ev(\"b\") })
            })
            let a = Task.Fork(fn() { deep(0) })
            (a.Join, b.Join)
        })
    })
}
";
    let limits = Limits { max_frames: 2_000, ..Limits::default() };
    let mut run = program(src).start_with("main", vec![], limits).expect("starts");
    // `a` overflows in the step b parks in: b's request is issued and withdrawn,
    // then every release runs, the root's last.
    let (answered, outcome) = drain(&mut run);
    let withdrawn: Vec<String> = run
        .take_withdrawn()
        .into_iter()
        .map(|w| format!("{} {}.{}", w.task, w.request.effect, w.request.op))
        .collect();
    assert_eq!(withdrawn, ["0.0 Log.Ev"]);
    assert_eq!(answered, ["0 Log.Ev(\"root released\")", "0.0 Log.Ev(\"b released\")"]);
    assert!(outcome.contains("Recursion too deep"), "{outcome}");
}

#[test]
fn the_host_failing_a_task_request_runs_every_cleanup_then_fails() {
    let src = "
fn main() {
    Task.scope(fn() {
        let a = Task.Fork(fn() {
            bracket(fn() { 0 }, fn(_) { Log.Ev(\"a released\") }, fn(_) { Log.Ev(\"a\") })
        })
        let b = Task.Fork(fn() { Ask.Get(\"b\") })
        (a.Join, b.Join)
    })
}
";
    let mut run = start(src, true);
    let reqs = outstanding(&mut run);
    assert_eq!(shown(&reqs), ["0.0 Log.Ev(\"a\")", "0.1 Ask.Get(\"b\")"]);
    let d = telos_core::Diagnostic::error(
        telos_core::Phase::Host,
        telos_runtime::codes::HOST_CALL,
        "ungranted Ask",
    );
    run.fail(reqs[1].0, d).expect("fails");
    assert!(run.complete(reqs[1].0, telos_runtime::Value::int(1)).is_err(), "a failed token");
    let (answered, outcome) = drain(&mut run);
    let withdrawn: Vec<Token> = run.take_withdrawn().into_iter().map(|w| w.token).collect();
    assert_eq!(withdrawn, vec![reqs[0].0]);
    assert_eq!(answered, ["0.0 Log.Ev(\"a released\")"]);
    assert!(outcome.contains("ungranted Ask"), "{outcome}");
}
