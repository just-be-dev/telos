//! Journaled runs with tasks (§9, §10.1–10.4): several pending operations with
//! `run/task/seq` IDs, answers in any order, batched answers and recorded winners,
//! withdrawals, cancellation, worker loss and strict replay.

#![allow(clippy::unwrap_used, missing_docs)]

use std::collections::BTreeSet;

use telos::HostValue;
use telos_core::Source;
use telos_journal::{
    Binding, Correlation, Delivery, DurableProgram, DurableRun, JournalError, MemoryStore, OpId,
    OperationClass, Outcome, PendingOperation, RunId, Status, Store, TaskPath,
};

const SCHEDULING: &str =
    include_str!("../../../conformance/extensions/pending/concurrency/scheduling-order.telos");
const FAIL_FAST: &str =
    include_str!("../../../conformance/extensions/pending/concurrency/fail-fast.telos");
const SELECTIVE: &str =
    include_str!("../../../conformance/extensions/pending/concurrency/selective-waiting.telos");

/// Two children, one with a child of its own; three tasks ask twice or once.
const TREE: &str = r#"
effect Ask =
    | Get(label: String) -> Int

fn main() -> Int requires Ask {
    Task.scope(fn() {
        let a = Task.Fork(fn() {
            let x = Ask.Get("a1")
            x + Ask.Get("a2")
        })
        let b = Task.Fork(fn() {
            Task.scope(fn() {
                let c = Task.Fork(fn() { Ask.Get("c") })
                Ask.Get("b") * c.Join
            })!
        })
        a.Join + b.Join
    })!
}
"#;

/// A failing sibling cancels a task inside a `bracket`: its release is journaled.
const FAIL_RELEASE: &str = r#"
effect Log =
    | Ev(label: String) -> Unit

error Boom

fn main() requires Log {
    Task.scope(fn() {
        let b = Task.Fork(fn() {
            bracket(fn() { Log.Ev("acq") }, fn(_) { Log.Ev("rel") }, fn(_) { Log.Ev("use") })
        })
        let a = Task.Fork(fn() {
            Log.Ev("a")
            Boom
        })
        (a.Join!, b.Join)
    })!
}
"#;

/// Tasks call an actor whose owner waits on the host.
const ACTOR: &str = r#"
effect Log =
    | Ev(label: String) -> Unit

effect Store =
    | Put(x: Int) -> Unit
    | All -> Int

impl store() for Store {
    mut items = 0
    Put(x) => {
        Log.Ev("put")
        items = items * 10 + x
    }
    All => items
}

fn main() -> Int requires Log {
    actor(store(), fn() {
        Task.scope(fn() {
            let a = Task.Fork(fn() { Store.Put(1) })
            let b = Task.Fork(fn() { Store.Put(2) })
            a.Join
            b.Join
            Store.All
        })!
    })
}
"#;

/// A task asks for an effect the host may not bind.
const UNGRANTED: &str = r#"
effect Log =
    | Ev(label: String) -> Unit

effect Secret =
    | Read -> Int

fn main() requires { Log, Secret } {
    Task.scope(fn() {
        let a = Task.Fork(fn() { Log.Ev("a") })
        let b = Task.Fork(fn() { Secret.Read })
        (a.Join, b.Join)
    })!
}
"#;

fn program(name: &str, text: &str) -> DurableProgram {
    let source = Source::new(name, text).unwrap();
    match DurableProgram::load(&source) {
        Ok(p) => p,
        Err(e) => panic!("{name} does not load: {e:?}"),
    }
}

fn run_id(id: &str) -> RunId {
    RunId::new(id).unwrap()
}

fn log() -> Vec<Binding> {
    vec![Binding::new("Log", "log-v1", OperationClass::Command)]
}

fn ask() -> Vec<Binding> {
    vec![Binding::new("Ask", "ask-v1", OperationClass::Observation)]
}

fn wait() -> Vec<Binding> {
    vec![Binding::new("Wait", "wait-v1", OperationClass::Wait)]
}

fn start(
    p: &DurableProgram,
    store: &MemoryStore,
    run: &str,
    bindings: &[Binding],
) -> (DurableRun<MemoryStore>, Status) {
    DurableRun::start(p, store.clone(), run_id(run), "main", &[], bindings).unwrap()
}

fn label(op: &PendingOperation) -> String {
    match op.args.as_slice() {
        [HostValue::String(s)] => s.clone(),
        _ => op.operation.clone(),
    }
}

/// `task/seq label` of each pending operation, in issue order.
fn shown(ops: &[PendingOperation]) -> Vec<String> {
    ops.iter()
        .map(|o| format!("{}/{} {}", o.correlation.op.task, o.correlation.op.seq, label(o)))
        .collect()
}

fn records(store: &MemoryStore) -> Vec<Vec<u8>> {
    store.clone().records().unwrap()
}

fn find(live: &DurableRun<MemoryStore>, l: &str) -> PendingOperation {
    live.pending()
        .into_iter()
        .find(|o| label(o) == l)
        .unwrap_or_else(|| panic!("{l} is not pending; pending: {:?}", shown(&live.pending())))
}

fn tree_answer(l: &str) -> HostValue {
    HostValue::int(match l {
        "a1" => 1,
        "a2" => 2,
        "b" => 3,
        "c" => 4,
        other => panic!("unexpected {other}"),
    })
}

/// Answer TREE's requests, choosing among the pending ones with `pick`, to the end;
/// the labels in answer order and the outcome.
fn drive_tree(
    live: &mut DurableRun<MemoryStore>,
    pick: impl Fn(&[PendingOperation]) -> usize,
) -> (Vec<String>, Outcome) {
    let mut order = Vec::new();
    loop {
        let pending = live.pending();
        if pending.is_empty() {
            let Status::Finished(o) = live.status().clone() else { panic!("no pending op") };
            return (order, o);
        }
        let op = &pending[pick(&pending)];
        order.push(label(op));
        live.answer(&op.correlation, &tree_answer(&label(op))).unwrap();
    }
}

fn verify(p: &DurableProgram, store: &MemoryStore, bindings: &[Binding]) -> Status {
    DurableRun::verify(p, store.clone(), bindings).unwrap().1
}

#[test]
fn operation_ids_carry_task_paths_and_per_task_sequences() {
    let p = program("tree.telos", TREE);
    let store = MemoryStore::new();
    let (mut live, status) = start(&p, &store, "t", &ask());
    let pending = live.pending();
    assert_eq!(shown(&pending), ["0.0/0 a1", "0.1/0 b", "0.1.0/0 c"]);
    assert_eq!(status, Status::Waiting(pending[0].clone()));
    // IDs render `run/task/seq` and parse back.
    let id = &pending[2].correlation.op;
    assert_eq!(id.to_string(), "t/0.1.0/0");
    assert_eq!(id.to_string().parse::<OpId>().unwrap(), *id);
    assert_eq!(id.task, TaskPath::root().child(1).child(0));
    // The second request of task 0.0 is its operation 1.
    live.answer(&pending[0].correlation, &HostValue::int(1)).unwrap();
    assert_eq!(shown(&live.pending()), ["0.1/0 b", "0.1.0/0 c", "0.0/1 a2"]);
}

/// Which pending operation to answer next.
type Pick = fn(&[PendingOperation]) -> usize;

#[test]
fn any_completion_order_gives_the_same_result_and_each_journal_verifies() {
    let p = program("tree.telos", TREE);
    let mut journals = BTreeSet::new();
    let picks: [(&str, Pick); 3] =
        [("oldest", |_| 0), ("newest", |o| o.len() - 1), ("middle", |o| o.len() / 2)];
    for (name, pick) in picks {
        let store = MemoryStore::new();
        let (mut live, _) = start(&p, &store, "t", &ask());
        let (order, out) = drive_tree(&mut live, pick);
        assert_eq!(out, Outcome::Done(HostValue::int(15)), "{name}: {order:?}");
        assert_eq!(verify(&p, &store, &ask()), Status::Finished(out), "{name}");
        journals.insert(records(&store));
    }
    // Different completion orders are different histories.
    assert_eq!(journals.len(), 3);
}

#[test]
fn recovery_replays_every_task_without_redispatch() {
    let p = program("tree.telos", TREE);
    let store = MemoryStore::new();
    let (mut live, _) = start(&p, &store, "t", &ask());
    // Answer out of issue order, mark one dispatched, then lose the worker.
    let b = find(&live, "b");
    live.answer(&b.correlation, &HostValue::int(3)).unwrap();
    let a1 = find(&live, "a1");
    live.answer(&a1.correlation, &HostValue::int(1)).unwrap();
    let a2 = find(&live, "a2");
    assert_eq!(live.begin_dispatch(&a2.correlation).unwrap(), 1);
    let before = live.pending();
    let committed = store.len();
    drop(live);

    let (mut again, status) = DurableRun::recover(&p, store.clone(), &ask()).unwrap();
    // Replay appended nothing and re-asked nothing: the same operations are pending,
    // recovered, with their delivery state.
    assert_eq!(store.len(), committed);
    let after = again.pending();
    assert_eq!(shown(&after), shown(&before));
    assert!(after.iter().all(|o| o.recovered));
    let corr = |v: &[PendingOperation]| v.iter().map(|o| o.correlation.clone()).collect::<Vec<_>>();
    assert_eq!(corr(&after), corr(&before));
    let a2 = find(&again, "a2");
    assert_eq!(a2.delivery, Delivery::MaybeDelivered(1));
    assert_eq!(find(&again, "c").delivery, Delivery::NotStarted);
    assert_eq!(status, Status::Waiting(after[0].clone()));
    // The answered operations stay answered.
    assert!(matches!(
        again.answer(&b.correlation, &HostValue::int(3)),
        Err(JournalError::Stale(_))
    ));
    let (_, out) = drive_tree(&mut again, |_| 0);
    assert_eq!(out, Outcome::Done(HostValue::int(15)));
    assert_eq!(verify(&p, &store, &ask()), Status::Finished(out));
}

#[test]
fn late_duplicate_foreign_and_mismatched_answers_are_stale() {
    let p = program("tree.telos", TREE);
    let store = MemoryStore::new();
    let (mut live, _) = start(&p, &store, "t", &ask());
    let c = find(&live, "c");
    live.answer(&c.correlation, &HostValue::int(4)).unwrap();
    let committed = store.len();
    // Duplicate.
    let dup = live.answer(&c.correlation, &HostValue::int(4));
    assert!(matches!(dup, Err(JournalError::Stale(_))), "{dup:?}");
    // Another run's ID.
    let b = find(&live, "b");
    let foreign = Correlation {
        op: OpId { run: run_id("other"), ..b.correlation.op.clone() },
        input: b.correlation.input,
    };
    assert!(matches!(live.answer(&foreign, &HostValue::int(3)), Err(JournalError::Stale(_))));
    // Another request's input.
    let swapped = Correlation { op: b.correlation.op.clone(), input: c.correlation.input };
    assert!(matches!(live.answer(&swapped, &HostValue::int(3)), Err(JournalError::Stale(_))));
    // An operation never issued.
    let unissued =
        Correlation { op: OpId { seq: 9, ..b.correlation.op.clone() }, input: b.correlation.input };
    assert!(matches!(live.answer(&unissued, &HostValue::int(3)), Err(JournalError::Stale(_))));
    // A refused answer type leaves the operation pending.
    let refused = live.answer(&b.correlation, &HostValue::string("three"));
    assert!(matches!(refused, Err(JournalError::Refused(_))), "{refused:?}");
    assert_eq!(store.len(), committed, "a refused answer committed something");
    assert!(live.pending().iter().any(|o| o.correlation == b.correlation));
    let (_, out) = drive_tree(&mut live, |_| 0);
    assert_eq!(out, Outcome::Done(HostValue::int(15)));
    // After the end every answer is stale.
    assert!(matches!(live.answer(&b.correlation, &HostValue::int(3)), Err(JournalError::Stale(_))));
}

#[test]
fn a_failing_sibling_withdraws_and_the_withdrawal_is_journaled() {
    let p = program("fail-fast.telos", FAIL_FAST);
    let store = MemoryStore::new();
    let (mut live, status) = start(&p, &store, "ff", &log());
    let Status::Finished(Outcome::Done(v)) = &status else { panic!("{status:?}") };
    assert!(format!("{v:?}").contains("Boom"), "{v:?}");
    let withdrawn = live.take_withdrawn();
    assert_eq!(shown(&withdrawn), ["0.0/0 b"]);
    // Header, b's request, its withdrawal, the outcome.
    assert_eq!(store.len(), 4);
    assert!(matches!(
        live.answer(&withdrawn[0].correlation, &HostValue::Unit),
        Err(JournalError::Stale(_))
    ));
    assert_eq!(verify(&p, &store, &log()), status);
    let (mut again, recovered) = DurableRun::recover(&p, store.clone(), &log()).unwrap();
    assert_eq!(recovered, status);
    assert!(again.take_withdrawn().is_empty());
}

#[test]
fn fail_fast_cleanup_is_journaled_and_recovers() {
    let p = program("fail-release.telos", FAIL_RELEASE);
    let store = MemoryStore::new();
    let (mut live, _) = start(&p, &store, "fr", &log());
    assert_eq!(shown(&live.pending()), ["0.0/0 acq", "0.1/0 a"]);
    let acq = find(&live, "acq");
    live.answer(&acq.correlation, &HostValue::Unit).unwrap();
    assert_eq!(shown(&live.pending()), ["0.1/0 a", "0.0/1 use"]);
    // a fails: b's `use` is withdrawn and its release runs as ordinary work.
    let a = find(&live, "a");
    live.answer(&a.correlation, &HostValue::Unit).unwrap();
    assert_eq!(shown(&live.take_withdrawn()), ["0.0/1 use"]);
    assert_eq!(shown(&live.pending()), ["0.0/2 rel"]);
    let rel = find(&live, "rel");
    live.begin_dispatch(&rel.correlation).unwrap();
    drop(live);
    let (mut again, _) = DurableRun::recover(&p, store.clone(), &log()).unwrap();
    assert_eq!(shown(&again.pending()), ["0.0/2 rel"]);
    assert!(matches!(find(&again, "rel").delivery, Delivery::MaybeDelivered(1)));
    let out = again.answer(&rel.correlation, &HostValue::Unit).unwrap();
    let Status::Finished(Outcome::Done(v)) = &out else { panic!("{out:?}") };
    assert!(format!("{v:?}").contains("Boom"), "{v:?}");
    assert_eq!(verify(&p, &store, &log()), out);
}

#[test]
fn cancelling_a_task_run_withdraws_the_other_tasks() {
    let p = program("scheduling-order.telos", SCHEDULING);
    let store = MemoryStore::new();
    let (mut live, _) = start(&p, &store, "c", &log());
    assert_eq!(shown(&live.pending()), ["0.0/0 a", "0.1/0 b"]);
    let a = find(&live, "a");
    let out = live.cancel(&a.correlation).unwrap();
    assert_eq!(out, Status::Finished(Outcome::Cancelled));
    assert_eq!(shown(&live.take_withdrawn()), ["0.1/0 b"]);
    assert!(live.pending().is_empty());
    assert_eq!(verify(&p, &store, &log()), out);
}

#[test]
fn a_recovering_worker_can_cancel_a_task_run() {
    let p = program("scheduling-order.telos", SCHEDULING);
    let store = MemoryStore::new();
    let (mut live, _) = start(&p, &store, "c", &log());
    let b = find(&live, "b");
    live.answer(&b.correlation, &HostValue::Unit).unwrap();
    drop(live);
    let (mut again, _) = DurableRun::recover(&p, store.clone(), &log()).unwrap();
    assert_eq!(shown(&again.pending()), ["0.0/0 a"]);
    let a = find(&again, "a");
    let out = again.cancel(&a.correlation).unwrap();
    assert_eq!(out, Status::Finished(Outcome::Cancelled));
    assert_eq!(verify(&p, &store, &log()), out);
}

fn choice(
    store: &MemoryStore,
    p: &DurableProgram,
) -> (DurableRun<MemoryStore>, PendingOperation, PendingOperation) {
    let (live, _) = start(p, store, "w", &wait());
    let pending = live.pending();
    assert_eq!(shown(&pending), ["0/0 inbox", "0/1 Sleep"]);
    (live, pending[0].clone(), pending[1].clone())
}

#[test]
fn a_choice_winner_withdraws_the_loser_durably() {
    let p = program("selective-waiting.telos", SELECTIVE);
    for receive_wins in [true, false] {
        let store = MemoryStore::new();
        let (mut live, receive, timer) = choice(&store, &p);
        let (win, lose, answer) = if receive_wins {
            (&receive, &timer, HostValue::string("hi"))
        } else {
            (&timer, &receive, HostValue::Unit)
        };
        let out = live.answer(&win.correlation, &answer).unwrap();
        let Status::Finished(Outcome::Done(v)) = &out else { panic!("{out:?}") };
        let want = if receive_wins { "Received" } else { "TimedOut" };
        assert!(format!("{v:?}").contains(want), "{v:?}");
        let withdrawn = live.take_withdrawn();
        assert_eq!(withdrawn.len(), 1);
        assert_eq!(withdrawn[0].correlation, lose.correlation);
        // The loser's late answer is refused.
        let late = live.answer(&lose.correlation, &HostValue::Unit);
        assert!(matches!(late, Err(JournalError::Stale(_))), "{late:?}");
        assert_eq!(verify(&p, &store, &wait()), out);
    }
}

#[test]
fn answers_delivered_together_record_the_batch_and_its_winner() {
    let p = program("selective-waiting.telos", SELECTIVE);
    let store = MemoryStore::new();
    let (mut live, receive, timer) = choice(&store, &p);
    let committed = store.len();
    // The timer is listed first; the receive wins in the choice's list order.
    let out = live
        .answer_together(&[
            (timer.correlation.clone(), HostValue::Unit),
            (receive.correlation.clone(), HostValue::string("hi")),
        ])
        .unwrap();
    let Status::Finished(Outcome::Done(v)) = &out else { panic!("{out:?}") };
    assert!(format!("{v:?}").contains("Received"), "{v:?}");
    assert_eq!(shown(&live.take_withdrawn()), ["0/1 Sleep"]);
    // The batch, the loser's withdrawal, the outcome.
    assert_eq!(store.len(), committed + 3);
    assert_eq!(verify(&p, &store, &wait()), out);
    // A refused batch leaves both pending and commits nothing.
    let store = MemoryStore::new();
    let (mut live, receive, timer) = choice(&store, &p);
    let committed = store.len();
    let refused = live.answer_together(&[
        (timer.correlation.clone(), HostValue::Unit),
        (receive.correlation.clone(), HostValue::int(1)),
    ]);
    assert!(matches!(refused, Err(JournalError::Refused(_))), "{refused:?}");
    assert_eq!(store.len(), committed);
    assert_eq!(live.pending().len(), 2);
    let twice = live.answer_together(&[
        (timer.correlation.clone(), HostValue::Unit),
        (timer.correlation.clone(), HostValue::Unit),
    ]);
    assert!(matches!(twice, Err(JournalError::Stale(_))), "{twice:?}");
}

#[test]
fn a_worker_lost_inside_a_choice_recovers_both_alternatives() {
    let p = program("selective-waiting.telos", SELECTIVE);
    let store = MemoryStore::new();
    let (mut live, receive, timer) = choice(&store, &p);
    live.begin_dispatch(&timer.correlation).unwrap();
    drop(live);
    let committed = store.len();
    let (mut again, _) = DurableRun::recover(&p, store.clone(), &wait()).unwrap();
    assert_eq!(store.len(), committed);
    let pending = again.pending();
    assert_eq!(shown(&pending), ["0/0 inbox", "0/1 Sleep"]);
    assert!(pending.iter().all(|o| o.recovered));
    assert_eq!(pending[1].delivery, Delivery::MaybeDelivered(1));
    let out = again.answer(&receive.correlation, &HostValue::string("late")).unwrap();
    assert!(matches!(out, Status::Finished(Outcome::Done(_))), "{out:?}");
    assert_eq!(verify(&p, &store, &wait()), out);
}

#[test]
fn an_actor_owner_s_requests_are_journaled_on_its_task() {
    let p = program("actor.telos", ACTOR);
    let store = MemoryStore::new();
    let (mut live, _) = start(&p, &store, "act", &log());
    let mut seen = Vec::new();
    loop {
        let pending = live.pending();
        if pending.is_empty() {
            break;
        }
        seen.extend(shown(&pending[..1]));
        live.answer(&pending[0].correlation, &HostValue::Unit).unwrap();
        if seen.len() == 1 {
            // Lose the worker between the owner's two operations.
            let committed = store.len();
            drop(live);
            live = DurableRun::recover(&p, store.clone(), &log()).unwrap().0;
            assert_eq!(store.len(), committed);
        }
    }
    assert_eq!(seen, ["0.0/0 put", "0.0/1 put"]);
    let Status::Finished(out) = live.status().clone() else { panic!() };
    assert_eq!(out, Outcome::Done(HostValue::int(12)));
    assert_eq!(verify(&p, &store, &log()), Status::Finished(out));
}

#[test]
fn a_task_program_needing_an_unbound_effect_is_refused_before_anything_is_journaled() {
    let p = program("ungranted.telos", UNGRANTED);
    let store = MemoryStore::new();
    let refused = DurableRun::start(&p, store.clone(), run_id("u"), "main", &[], &log());
    let Err(JournalError::Start(e)) = &refused else { panic!("{refused:?}") };
    assert!(format!("{e:?}").contains("Secret"), "{e:?}");
    assert_eq!(store.len(), 0);
    // Bound, the same program runs both tasks.
    let mut bindings = log();
    bindings.push(Binding::new("Secret", "secret-v1", OperationClass::Observation));
    let (mut live, _) = start(&p, &store, "u", &bindings);
    assert_eq!(shown(&live.pending()), ["0.0/0 a", "0.1/0 Read"]);
    let read = find(&live, "Read");
    live.answer(&read.correlation, &HostValue::int(7)).unwrap();
    let a = find(&live, "a");
    let out = live.answer(&a.correlation, &HostValue::Unit).unwrap();
    assert!(matches!(out, Status::Finished(Outcome::Done(_))), "{out:?}");
    assert_eq!(verify(&p, &store, &bindings), out);
}

#[test]
fn a_changed_fork_order_is_refused_as_another_program() {
    let p = program("scheduling-order.telos", SCHEDULING);
    let store = MemoryStore::new();
    let (mut live, _) = start(&p, &store, "d", &log());
    let a = find(&live, "a");
    live.answer(&a.correlation, &HostValue::Unit).unwrap();
    drop(live);
    let swapped = SCHEDULING.replace(
        "let a = Task.Fork(fn() { Log.Ev(\"a\") })\n        let b = Task.Fork(fn() { Log.Ev(\"b\") })",
        "let b = Task.Fork(fn() { Log.Ev(\"b\") })\n        let a = Task.Fork(fn() { Log.Ev(\"a\") })",
    );
    assert_ne!(swapped, SCHEDULING);
    // Pin the same source digest is impossible: a changed program is a version error.
    let changed = program("scheduling-order.telos", &swapped);
    let refused = DurableRun::recover(&changed, store.clone(), &log());
    assert!(matches!(refused, Err(JournalError::Version { .. })), "{refused:?}");
}

#[test]
fn journals_pin_the_task_journal_format() {
    assert_eq!(telos_journal::FORMAT, "telos-journal/2");
}
