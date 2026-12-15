//! Scheduler tests, each grounded in a rule of spec §9 or an acceptance row of 12.23 /
//! 12.24 / `conformance/extensions/pending/concurrency`. Fibers are labels and values
//! are integers: the tests drive the scheduler the way the evaluator will, by hand.

use super::*;

type S = Scheduler<&'static str, i64>;

/// Run the next turn and return its task, expecting one.
fn turn(s: &mut S) -> TaskId {
    s.next_turn().expect("no turn in progress").expect("a runnable task")
}

fn label(s: &S, id: TaskId) -> &'static str {
    s.fiber(id).copied().expect("live task")
}

fn parked(c: Coordinated<i64>) -> WaitKey {
    match c {
        Coordinated::Parked(k) => k,
        Coordinated::Immediate(r) => panic!("expected to park, settled with {r:?}"),
    }
}

/// A root that opened a scope and forked `children` in order, then yielded.
fn root_with_children(s: &mut S, children: &[&'static str]) -> (TaskId, ScopeId, Vec<TaskId>) {
    let root = s.spawn_root("root").expect("one root");
    assert_eq!(turn(s), root);
    let scope = s.open_scope().expect("current");
    let ids = children.iter().map(|c| s.fork(scope, c).expect("owner forks")).collect();
    (root, scope, ids)
}

#[test]
fn fork_appends_children_in_order_and_parent_continues() {
    // §9.3: a fork appends the child; the parent continues; paths follow fork order.
    let mut s = S::new();
    let (root, scope, kids) = root_with_children(&mut s, &["a", "b"]);
    assert_eq!(s.current(), Some(root), "the parent keeps running after forking");
    assert_eq!(s.ready().collect::<Vec<_>>(), kids);
    assert_eq!(s.path(kids[0]).map(ToString::to_string).as_deref(), Some("0.0"));
    assert_eq!(s.path(kids[1]).map(ToString::to_string).as_deref(), Some("0.1"));
    s.yield_current().expect("current");
    assert_eq!(s.ready().collect::<Vec<_>>(), vec![kids[0], kids[1], root]);
    // A grandchild's path extends its parent's.
    assert_eq!(turn(&mut s), kids[0]);
    let inner = s.open_scope().expect("current");
    let grandchild = s.fork(inner, "a0").expect("owner forks");
    assert_eq!(s.path(grandchild).map(ToString::to_string).as_deref(), Some("0.0.0"));
    // Only the owner forks into a scope.
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[1]);
    assert_eq!(s.fork(scope, "x"), Err(Misuse::NotScopeOwner));
}

/// `scheduling-order.telos`: both children issue a host request before either is
/// answered. Requests appear in fork order; resumption follows host completion order.
#[test]
fn host_requests_in_fork_order_and_resumptions_in_host_order() {
    let run = |answer_b_first: bool| {
        let mut s = S::new();
        let (root, scope, kids) = root_with_children(&mut s, &["a", "b"]);
        let mut log = Vec::new();
        assert!(matches!(s.close_scope(scope), Ok(Close::Waiting(_))));
        let mut requests = Vec::new();
        for _ in 0..2 {
            let id = turn(&mut s);
            let key = parked(s.park_current().expect("current"));
            log.push(format!("request {}", label(&s, id)));
            requests.push(key);
        }
        assert_eq!(s.next_turn(), Ok(None), "everything waits on the host");
        if answer_b_first {
            requests.reverse();
        }
        for key in &requests {
            s.post(HostEvent::Complete { key: *key, branch: 0, value: 0 });
        }
        while let Some(id) = s.next_turn().expect("no turn in progress") {
            if id == root {
                assert_eq!(s.take_resume(id), Some(Resume::ScopeSettled));
                let report = s.close_scope(scope).expect("owner");
                assert_eq!(report, Close::Done(ScopeReport::default()));
                log.push("scope closed".into());
                s.exit_current(Exit::Success(0)).expect("current");
            } else {
                assert!(kids.contains(&id));
                log.push(format!("resume {}", label(&s, id)));
                s.exit_current(Exit::Success(0)).expect("current");
            }
        }
        log
    };
    assert_eq!(run(false), ["request a", "request b", "resume a", "resume b", "scope closed"]);
    assert_eq!(run(true), ["request a", "request b", "resume b", "resume a", "scope closed"]);
    assert_eq!(run(true), run(true), "the same delivered events reproduce the same order");
}

#[test]
fn one_event_waking_several_tasks_appends_them_in_creation_order() {
    // §9.3: ties within one event break by stable task creation order, not park order.
    let mut s = S::new();
    let (root, _, kids) = root_with_children(&mut s, &["w", "b", "c"]);
    let (w, b, c) = (kids[0], kids[1], kids[2]);
    let observe = |s: &mut S| {
        let mut tx = s.coordinate().expect("current");
        assert!(!tx.join(w, 0).expect("live"));
        parked(tx.commit());
    };
    s.yield_current().expect("current");
    for (expect, parks) in
        [(w, false), (b, false), (c, true), (root, false), (w, false), (b, true), (root, false)]
    {
        assert_eq!(turn(&mut s), expect);
        if parks { observe(&mut s) } else { s.yield_current().expect("current") }
    }
    // c parked on w's exit before b did.
    assert_eq!(turn(&mut s), w);
    s.exit_current(Exit::Success(7)).expect("current");
    assert_eq!(s.ready().collect::<Vec<_>>(), vec![root, b, c]);
    let joined = Resume::Joined { branch: 0, exit: Exit::Success(7) };
    assert_eq!(s.take_resume(c), Some(joined));
}

#[test]
fn cancellation_wakes_parked_descendants_in_creation_order_once() {
    // §9 rule 4: parent cancellation requests cancellation of all children; one event.
    let mut s = S::new();
    let (root, scope, kids) = root_with_children(&mut s, &["a", "b"]);
    s.yield_current().expect("current");
    // a forks a grandchild; everyone except root then parks (b, then a0, then a).
    assert_eq!(turn(&mut s), kids[0]);
    let inner = s.open_scope().expect("current");
    let a0 = s.fork(inner, "a0").expect("owner forks");
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[1]);
    let kb = parked(s.park_current().expect("current"));
    assert_eq!(turn(&mut s), root);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), a0);
    parked(s.park_current().expect("current"));
    assert_eq!(turn(&mut s), kids[0]);
    let ka = parked(s.park_current().expect("current"));
    assert_eq!(turn(&mut s), root);
    s.cancel_scope(scope).expect("open");
    assert_eq!(s.ready().collect::<Vec<_>>(), vec![kids[0], kids[1], a0]);
    // The withdrawn host requests are stale: their answers are refused.
    s.yield_current().expect("current");
    let seq = s.post(HostEvent::Complete { key: kb, branch: 0, value: 1 });
    s.post(HostEvent::Complete { key: ka, branch: 0, value: 1 });
    assert_eq!(turn(&mut s), kids[0]);
    assert_eq!(s.take_refused().first(), Some(&Refused { seq, key: kb }));
    assert_eq!(s.take_resume(kids[0]), Some(Resume::Cancelled));
    // Cancellation is delivered once: a cleanup wait parks normally.
    let cleanup = parked(s.park_current().expect("current"));
    assert!(s.is_pending(cleanup));
}

/// `fail-fast.telos`: child `a` fails while `b` waits on the host. The runtime
/// withdraws b's request and cancels b; b's cleanup runs; the scope reports Boom.
#[test]
fn child_failure_cancels_waiting_sibling_and_scope_reports_it() {
    const BOOM: i64 = -1;
    let mut s = S::new();
    let (root, scope, kids) = root_with_children(&mut s, &["b", "a"]);
    let (b, a) = (kids[0], kids[1]);
    // The parent joins a first: `a.Join!`.
    let mut tx = s.coordinate().expect("current");
    assert!(!tx.join(a, 0).expect("live"));
    parked(tx.commit());
    assert_eq!(turn(&mut s), b);
    let b_request = parked(s.park_current().expect("current")); // Log.Ev("b")
    assert_eq!(turn(&mut s), a);
    s.exit_current(Exit::Failure(BOOM)).expect("current");
    // One event: the joiner (root) and the cancelled sibling (b), in creation order.
    assert_eq!(s.ready().collect::<Vec<_>>(), vec![root, b]);
    s.post(HostEvent::Complete { key: b_request, branch: 0, value: 0 });
    assert_eq!(turn(&mut s), root);
    assert_eq!(s.take_refused().len(), 1, "the host answer to the withdrawn request is refused");
    assert_eq!(s.take_resume(root), Some(Resume::Joined { branch: 0, exit: Exit::Failure(BOOM) }));
    // `!` propagates: the body ends, so the scope closes and waits for b's cleanup.
    let Ok(Close::Waiting(_)) = s.close_scope(scope) else { panic!("b is still live") };
    assert_eq!(turn(&mut s), b);
    assert_eq!(s.take_resume(b), Some(Resume::Cancelled));
    s.exit_current(Exit::Cancelled).expect("current"); // cleanup done
    assert_eq!(turn(&mut s), root);
    assert_eq!(s.take_resume(root), Some(Resume::ScopeSettled));
    let report = ScopeReport {
        failures: vec![(TaskPath::root().child(1), BOOM)],
        cancelled: vec![TaskPath::root().child(0)],
    };
    assert_eq!(s.close_scope(scope), Ok(Close::Done(report)));
    assert_eq!(s.state(a), None, "closed scopes reclaim their children");
}

#[test]
fn scope_waits_for_unjoined_children_and_cannot_exit_early() {
    // §9 rule 3: normal scope exit waits for outstanding children, joined or not.
    let mut s = S::new();
    let (root, scope, kids) = root_with_children(&mut s, &["a"]);
    assert_eq!(s.exit_current(Exit::Success(0)), Err(Misuse::ScopeStillOpen));
    let Ok(Close::Waiting(key)) = s.close_scope(scope) else { panic!("a is live") };
    assert_eq!(turn(&mut s), kids[0]);
    assert!(s.is_pending(key));
    s.exit_current(Exit::Success(5)).expect("current");
    assert_eq!(turn(&mut s), root);
    assert_eq!(s.close_scope(scope), Ok(Close::Done(ScopeReport::default())));
    assert_eq!(s.exit_current(Exit::Success(0)), Ok("root"));
    assert_eq!(s.next_turn(), Ok(None));
}

#[test]
fn a_late_notification_for_an_earlier_invocation_is_refused() {
    // 12.24: invoking the same choice twice allocates independent decisions.
    let mut s = S::new();
    let root = s.spawn_root("root").expect("one root");
    assert_eq!(turn(&mut s), root);
    let first = parked(s.park_current().expect("current"));
    s.post(HostEvent::Complete { key: first, branch: 1, value: 10 });
    assert_eq!(turn(&mut s), root);
    assert_eq!(s.take_resume(root), Some(Resume::Value { branch: 1, value: 10 }));
    let second = parked(s.park_current().expect("current"));
    assert_ne!(first, second);
    let seq = s.post(HostEvent::Complete { key: first, branch: 0, value: 99 });
    assert_eq!(s.next_turn(), Ok(None), "the stale timer does not wake the second wait");
    assert_eq!(s.take_refused(), vec![Refused { seq, key: first }]);
    assert!(s.is_pending(second));
}

#[test]
fn first_ready_leaf_in_list_order_wins_and_consumes_only_its_item() {
    // 12.24: two ready receives under nested choices; the first leaf wins.
    let mut s = S::new();
    let root = s.spawn_root("root").expect("one root");
    assert_eq!(turn(&mut s), root);
    let (m1, m2) = (s.open_mailbox(), s.open_mailbox());
    let mut tx = s.coordinate().expect("current");
    tx.submit(m1, 1, false).expect("open");
    tx.submit(m2, 2, false).expect("open");
    assert_eq!(tx.publish_nonblocking(), None);
    // Choose([Choose([recv m2, recv m1]), Sleep]): depth-first, m2 comes first.
    let mut tx = s.coordinate().expect("current");
    assert!(tx.receive(m2, 0).expect("open"));
    assert!(!tx.receive(m1, 1).expect("open"));
    let won = tx.commit();
    assert_eq!(
        won,
        Coordinated::Immediate(Resume::Received { branch: 0, value: 2, reply_to: None })
    );
    assert_eq!((s.queued(m1), s.queued(m2)), (Ok(1), Ok(0)));
    // 12.24: settled during registration, so the caller is not also enqueued.
    assert_eq!(s.current(), Some(root));
    assert_eq!(s.ready().count(), 0);
}

#[test]
fn receive_or_timeout_settles_once_either_way() {
    // §9.5.1 `next(incoming)`: the receive wins and the timer cannot wake the choice,
    // or the timer wins and nothing is consumed.
    let mut s = S::new();
    let (_, _, kids) = root_with_children(&mut s, &["waiter", "sender"]);
    let incoming = s.open_mailbox();
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    let mut tx = s.coordinate().expect("current");
    tx.receive(incoming, 0).expect("open");
    let choice = parked(tx.commit()); // the host now arms a timer for branch 1
    assert_eq!(turn(&mut s), kids[1]);
    let mut tx = s.coordinate().expect("current");
    tx.submit(incoming, 42, false).expect("open");
    tx.publish_nonblocking();
    let seq = s.post(HostEvent::Complete { key: choice, branch: 1, value: 0 });
    s.yield_current().expect("current");
    let _ = turn(&mut s); // the root
    assert_eq!(s.take_refused(), vec![Refused { seq, key: choice }]);
    assert_eq!(
        s.take_resume(kids[0]),
        Some(Resume::Received { branch: 0, value: 42, reply_to: None })
    );

    // Timer first: the receive registration is withdrawn and the later item stays.
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    let mut tx = s.coordinate().expect("current");
    tx.receive(incoming, 0).expect("open");
    let choice = parked(tx.commit());
    s.post(HostEvent::Complete { key: choice, branch: 1, value: 0 });
    assert_eq!(turn(&mut s), kids[1]);
    let mut tx = s.coordinate().expect("current");
    tx.submit(incoming, 43, false).expect("open");
    tx.publish_nonblocking();
    assert_eq!(s.queued(incoming), Ok(1), "the timed-out receiver consumed nothing");
    assert_eq!(s.take_resume(kids[0]), Some(Resume::Value { branch: 1, value: 0 }));
}

#[test]
fn a_decision_never_pairs_with_itself() {
    // 12.24: a send and receive in the same choice stay pending for a partner.
    let mut s = S::new();
    let (_, _, kids) = root_with_children(&mut s, &["both", "partner"]);
    let m = s.open_mailbox();
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    let mut tx = s.coordinate().expect("current");
    tx.submit(m, 1, true).expect("open");
    assert!(!tx.receive(m, 1).expect("open"));
    let key = parked(tx.commit());
    assert_eq!(turn(&mut s), kids[1]);
    let mut tx = s.coordinate().expect("current");
    assert!(tx.receive(m, 0).expect("open"), "an independent partner takes the item");
    assert_eq!(
        tx.commit(),
        Coordinated::Immediate(Resume::Received { branch: 0, value: 1, reply_to: Some(key) })
    );
}

#[test]
fn aborted_transition_publishes_nothing() {
    // 12.24: abort after staging a pairing; no settlement or wakeup, the waiter
    // stays eligible.
    let mut s = S::new();
    let (_, _, kids) = root_with_children(&mut s, &["receiver", "sender"]);
    let m = s.open_mailbox();
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    let mut tx = s.coordinate().expect("current");
    tx.receive(m, 0).expect("open");
    let receiver = parked(tx.commit());
    assert_eq!(turn(&mut s), kids[1]);
    {
        let mut tx = s.coordinate().expect("current");
        tx.submit(m, 5, false).expect("open");
        assert!(!tx.is_pending(receiver), "reads see the staged settlement");
        // A resource limit fails here: drop without committing.
    }
    assert!(s.is_pending(receiver));
    assert_eq!(s.ready().count(), 1, "only the root is ready");
    let mut tx = s.coordinate().expect("current");
    tx.submit(m, 6, false).expect("open");
    tx.publish_nonblocking();
    assert_eq!(
        s.take_resume(kids[0]),
        Some(Resume::Received { branch: 0, value: 6, reply_to: None })
    );
}

#[test]
fn empty_choice_waits_until_cancelled_and_unwinds_once() {
    let mut s = S::new();
    let (root, _, kids) = root_with_children(&mut s, &["idle"]);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    let tx = s.coordinate().expect("current");
    assert!(!tx.settled());
    parked(tx.commit());
    assert_eq!(turn(&mut s), root);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), root, "the empty choice is not polled");
    s.post(HostEvent::Cancel(kids[0]));
    s.yield_current().expect("current");
    // Delivered at the boundary, after the root was already queued.
    assert_eq!(turn(&mut s), root);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    assert_eq!(s.take_resume(kids[0]), Some(Resume::Cancelled));
    assert!(!s.take_cancellation(kids[0]), "delivered once");
}

#[test]
fn cancellation_pending_at_a_wait_withdraws_the_whole_transition() {
    // §9.5.2 rule 5: before commitment, cancellation withdraws without consuming.
    let mut s = S::new();
    let (_, _, kids) = root_with_children(&mut s, &["w"]);
    let m = s.open_mailbox();
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    s.cancel(kids[0]); // requested while running
    let mut tx = s.coordinate().expect("current");
    tx.submit(m, 9, true).expect("open");
    tx.receive(m, 0).expect("open");
    assert_eq!(tx.commit(), Coordinated::Immediate(Resume::Cancelled));
    assert_eq!(s.queued(m), Ok(0), "the submission was withdrawn with the decision");
}

#[test]
fn committed_transfer_survives_later_cancellation() {
    // §9.5.2 rule 5: after commitment, cancellation never rolls back the transfer.
    let mut s = S::new();
    let (_, _, kids) = root_with_children(&mut s, &["r"]);
    let m = s.open_mailbox();
    let mut tx = s.coordinate().expect("current");
    tx.submit(m, 3, false).expect("open");
    tx.publish_nonblocking();
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    s.cancel(kids[0]);
    let mut tx = s.coordinate().expect("current");
    assert!(tx.receive(m, 0).expect("open"));
    assert_eq!(
        tx.commit(),
        Coordinated::Immediate(Resume::Received { branch: 0, value: 3, reply_to: None })
    );
    assert!(s.take_cancellation(kids[0]), "cancellation is still delivered afterwards");
}

/// An actor owner serving `Counter` from a mailbox, as §9.4 describes: one operation
/// at a time, in submission order. Requests: 1 = Increment, 2 = Get, 3 = a slow
/// Increment whose clause waits on the host first.
struct Counter {
    owner: TaskId,
    mailbox: MailboxId,
    value: i64,
    /// The reply address of the accepted slow call.
    pending: Option<WaitKey>,
    /// The slow clause's host request.
    host: Option<WaitKey>,
    log: Vec<String>,
}

impl Counter {
    fn new(owner: TaskId, mailbox: MailboxId) -> Self {
        Self { owner, mailbox, value: 0, pending: None, host: None, log: Vec::new() }
    }

    /// One owner turn: finish the suspended clause or serve what it resumed with,
    /// then accept and serve requests until one suspends or none is queued.
    fn turn(&mut self, s: &mut S) {
        let mut next = s.take_resume(self.owner);
        loop {
            match next.take() {
                Some(Resume::Received { value: 3, reply_to, .. }) => {
                    self.log.push("accept slow".into());
                    self.pending = reply_to;
                    self.host = Some(parked(s.park_current().expect("current")));
                    return;
                }
                Some(Resume::Received { value, reply_to, .. }) => self.serve(s, value, reply_to),
                Some(Resume::Value { .. }) => {
                    self.value += 1;
                    self.log.push("finish slow".into());
                    let to = self.pending.take().expect("an accepted call");
                    self.answer(s, to, 0);
                }
                Some(Resume::Cancelled) => {
                    self.log.push("stopped".into());
                    s.exit_current(Exit::Cancelled).expect("current");
                    return;
                }
                Some(other) => panic!("owner resumed with {other:?}"),
                None => {}
            }
            let mut tx = s.coordinate().expect("current");
            tx.receive(self.mailbox, 0).expect("open");
            match tx.commit() {
                Coordinated::Parked(_) => return,
                Coordinated::Immediate(r) => next = Some(r),
            }
        }
    }

    fn serve(&mut self, s: &mut S, request: i64, reply_to: Option<WaitKey>) {
        let answer = if request == 1 {
            self.value += 1;
            0
        } else {
            self.value
        };
        self.log.push(format!("serve {request}"));
        if let Some(to) = reply_to {
            self.answer(s, to, answer);
        }
    }

    fn answer(&mut self, s: &mut S, to: WaitKey, answer: i64) {
        if s.reply(to, answer).is_err() {
            self.log.push("reply abandoned".into());
        }
    }
}

/// Submit `request` from the current task and park for the reply.
fn call(s: &mut S, mailbox: MailboxId, request: i64) -> WaitKey {
    let mut tx = s.coordinate().expect("current");
    tx.submit(mailbox, request, true).expect("open");
    parked(tx.commit())
}

#[test]
fn actor_counter_serves_two_increments_then_get() {
    // `actor.telos` / 12.23: the actor is installed outside the task scope; two forked
    // increments are joined, then Get returns 2; shutdown stops the owner.
    let mut s = S::new();
    let root = s.spawn_root("root").expect("one root");
    assert_eq!(turn(&mut s), root);
    let service = s.open_scope().expect("current");
    let owner = s.fork(service, "owner").expect("owner forks");
    let mb = s.open_mailbox();
    let mut counter = Counter::new(owner, mb);
    let body = s.open_scope().expect("current");
    let a = s.fork(body, "a").expect("forks");
    let b = s.fork(body, "b").expect("forks");
    let mut joins = vec![b, a];
    let mut got = None;
    let observe = |s: &mut S, joins: &mut Vec<TaskId>| loop {
        let Some(next) = joins.pop() else {
            call(s, mb, 2);
            return;
        };
        let mut tx = s.coordinate().expect("current");
        if !tx.join(next, 0).expect("live") {
            parked(tx.commit());
            return;
        }
        let _ = tx.commit();
    };
    observe(&mut s, &mut joins);
    while let Some(id) = s.next_turn().expect("no turn in progress") {
        let resume = if id == owner { None } else { s.take_resume(id) };
        match (id, resume) {
            (id, _) if id == owner => counter.turn(&mut s),
            (id, None) if id == a || id == b => {
                call(&mut s, mb, 1);
            }
            (id, Some(Resume::Value { .. })) if id == a || id == b => {
                s.exit_current(Exit::Success(0)).expect("current");
            }
            (_, Some(Resume::Joined { .. })) => observe(&mut s, &mut joins),
            (_, Some(Resume::Value { value, .. })) => {
                got = Some(value);
                assert_eq!(s.close_scope(body), Ok(Close::Done(ScopeReport::default())));
                assert_eq!(s.close_mailbox(mb), Ok(vec![]), "stop admission");
                s.cancel_scope(service).expect("open");
                assert!(matches!(s.close_scope(service), Ok(Close::Waiting(_))));
            }
            (_, Some(Resume::ScopeSettled)) => {
                assert!(matches!(s.close_scope(service), Ok(Close::Done(_))));
                s.exit_current(Exit::Success(got.unwrap_or(-1))).expect("current");
            }
            (_, other) => panic!("root resumed with {other:?}"),
        }
    }
    assert_eq!(got, Some(2));
    assert_eq!(counter.log, ["serve 1", "serve 1", "serve 2", "stopped"]);
}

#[test]
fn actor_admits_no_call_while_a_clause_suspends_then_serves_in_submission_order() {
    // 12.23: suspend the first clause while two more callers submit.
    let mut s = S::new();
    let (_, scope, kids) = root_with_children(&mut s, &["owner", "slow", "c1", "c2"]);
    let (owner, slow_caller, c1, c2) = (kids[0], kids[1], kids[2], kids[3]);
    let mb = s.open_mailbox();
    let mut counter = Counter::new(owner, mb);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), owner);
    counter.turn(&mut s); // parks on receive
    assert_eq!(turn(&mut s), slow_caller);
    let slow_call = call(&mut s, mb, 3);
    assert_eq!(turn(&mut s), c1);
    let k1 = call(&mut s, mb, 1);
    assert_eq!(turn(&mut s), c2);
    let k2 = call(&mut s, mb, 2);
    let _root = turn(&mut s);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), owner);
    counter.turn(&mut s); // accepts the slow call and waits on the host
    assert_eq!(s.queued(mb), Ok(2), "neither later call is admitted");
    let host = counter.host.expect("the slow clause waits");
    s.post(HostEvent::Complete { key: host, branch: 0, value: 0 });
    let mut order = Vec::new();
    while let Some(id) = s.next_turn().expect("no turn in progress") {
        if id == owner {
            counter.turn(&mut s);
        } else if let Some(Resume::Value { value, .. }) = s.take_resume(id) {
            order.push((label(&s, id), value));
            s.exit_current(Exit::Success(value)).expect("current");
        } else {
            // The root closes its scope; it stays parked while the owner lives.
            assert!(matches!(s.close_scope(scope), Ok(Close::Waiting(_))));
        }
    }
    assert_eq!(counter.log, ["accept slow", "finish slow", "serve 1", "serve 2"]);
    assert_eq!(order, [("slow", 0), ("c1", 0), ("c2", 2)]);
    for k in [slow_call, k1, k2] {
        assert!(!s.is_pending(k), "each caller got exactly one reply");
    }
}

#[test]
fn actor_skips_a_cancelled_queued_call_and_abandons_a_cancelled_accepted_reply() {
    // 12.23 / §9.4.2: withdraw before acceptance; after acceptance finish the
    // operation once and abandon the reply.
    let mut s = S::new();
    let (_, scope, kids) = root_with_children(&mut s, &["owner", "queued", "accepted"]);
    let (owner, queued, accepted) = (kids[0], kids[1], kids[2]);
    let mb = s.open_mailbox();
    let mut counter = Counter::new(owner, mb);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), owner);
    counter.turn(&mut s); // parks on receive
    assert_eq!(turn(&mut s), queued);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), accepted);
    call(&mut s, mb, 3); // handed straight to the waiting owner: accepted
    let _root = turn(&mut s);
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), queued);
    call(&mut s, mb, 1); // queued behind the slow call
    assert_eq!(turn(&mut s), owner);
    counter.turn(&mut s); // runs the slow clause, waits on the host
    s.cancel(queued);
    s.cancel(accepted);
    assert_eq!(s.queued(mb), Ok(0), "the queued call is withdrawn");
    s.post(HostEvent::Complete { key: counter.host.expect("waiting"), branch: 0, value: 0 });
    while let Some(id) = s.next_turn().expect("no turn in progress") {
        if id == owner {
            counter.turn(&mut s);
        } else if id == queued || id == accepted {
            assert_eq!(s.take_resume(id), Some(Resume::Cancelled));
            s.exit_current(Exit::Cancelled).expect("current");
        } else {
            // The root closes its scope; it stays parked while the owner lives.
            assert!(matches!(s.close_scope(scope), Ok(Close::Waiting(_))));
        }
    }
    assert_eq!(counter.log, ["accept slow", "finish slow", "reply abandoned"]);
    assert_eq!(counter.value, 1, "the accepted operation ran once; the queued one never ran");
}

#[test]
fn closing_a_mailbox_stops_admission_and_returns_queued_waiters() {
    let mut s = S::new();
    let (_, _, kids) = root_with_children(&mut s, &["caller"]);
    let mb = s.open_mailbox();
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    let key = call(&mut s, mb, 1);
    let _root = turn(&mut s);
    assert_eq!(s.close_mailbox(mb), Ok(vec![key]));
    let mut tx = s.coordinate().expect("current");
    assert_eq!(tx.submit(mb, 2, false), Err(Misuse::MailboxClosed));
}

#[test]
fn roots_cover_parked_fibers_and_retained_values() {
    // §9.3: a collection must not lose a parked task or an in-flight value.
    let mut s = S::new();
    let (_, _, kids) = root_with_children(&mut s, &["parked"]);
    let mb = s.open_mailbox();
    let mut tx = s.coordinate().expect("current");
    tx.submit(mb, 11, false).expect("open");
    tx.publish_nonblocking();
    s.yield_current().expect("current");
    assert_eq!(turn(&mut s), kids[0]);
    let key = parked(s.park_current().expect("current"));
    s.post(HostEvent::Complete { key, branch: 0, value: 22 });
    let (mut fibers, mut values) = (Vec::new(), Vec::new());
    s.for_each_root(|r| match r {
        Root::Fiber(f) => fibers.push(*f),
        Root::Value(v) => values.push(*v),
    });
    fibers.sort_unstable();
    values.sort_unstable();
    assert_eq!(fibers, ["parked", "root"]);
    assert_eq!(values, [11, 22]);
}
