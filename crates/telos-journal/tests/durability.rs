//! Durable host behaviour on the §10.1 `publish_report` program (the pending
//! extension examples `durability/replay` and `durability/collection-independence`),
//! audit rows D1–D5 and D7, and the §12.1 recovery scenarios this host covers.

#![allow(clippy::unwrap_used, missing_docs)]

use std::path::PathBuf;

use telos::HostValue;
use telos_core::Source;
use telos_journal::{
    Binding, Correlation, Delivery, DurableProgram, DurableRun, FileStore, JournalError,
    MemoryStore, OperationClass, Outcome, PendingOperation, RunId, Status, Store, StoreError,
};

const REPLAY: &str =
    include_str!("../../../conformance/extensions/pending/durability/replay.telos");
const COLLECTION: &str = include_str!(
    "../../../conformance/extensions/pending/durability/collection-independence.telos"
);

fn program(text: &str) -> DurableProgram {
    DurableProgram::load(&Source::new("durable.telos", text).unwrap()).unwrap()
}

fn bindings() -> Vec<Binding> {
    vec![
        Binding::new("Model", "model-v1", OperationClass::Observation),
        Binding::new("Approval", "approval-v1", OperationClass::Wait),
        Binding::new("Reports", "reports-v1", OperationClass::Command),
    ]
}

fn run_id(id: &str) -> RunId {
    RunId::new(id).unwrap()
}

fn waiting(status: Status) -> PendingOperation {
    match status {
        Status::Waiting(p) => p,
        Status::Finished(o) => panic!("expected a pending operation, got {o:?}"),
    }
}

fn s(text: &str) -> HostValue {
    HostValue::string(text)
}

fn start<S: Store>(p: &DurableProgram, store: S, run: &str) -> (DurableRun<S>, PendingOperation) {
    let (live, status) =
        DurableRun::start(p, store, run_id(run), "publish_report", &[s("cats")], &bindings())
            .unwrap();
    (live, waiting(status))
}

/// The host's answers, as a provider would give them.
fn provider(op: &PendingOperation) -> HostValue {
    match (op.effect.as_str(), op.operation.as_str()) {
        ("Model", "Draft") => HostValue::ok(s("draft about cats")),
        ("Approval", "Wait") => HostValue::Bool(true),
        ("Reports", "Publish") => HostValue::ok(s("https://reports/1")),
        other => panic!("unexpected {other:?}"),
    }
}

/// Drive to the end, answering every request; returns the requests in order.
fn drive<S: Store>(live: &mut DurableRun<S>, first: PendingOperation) -> (Vec<String>, Outcome) {
    let mut trace = Vec::new();
    let mut op = first;
    loop {
        trace.push(format!(
            "{}|{}.{}{:?}|{}",
            op.correlation.op, op.effect, op.operation, op.args, op.correlation.input
        ));
        match live.answer(&op.correlation, &provider(&op)).unwrap() {
            Status::Waiting(next) => op = next,
            Status::Finished(o) => return (trace, o),
        }
    }
}

#[test]
fn identical_answers_give_identical_ids_requests_and_results() {
    // audit D1, §12.2 "run once in memory and once with journaled replies".
    let p = program(REPLAY);
    let (a_store, b_store) = (MemoryStore::new(), MemoryStore::new());
    let (mut a, first_a) = start(&p, a_store.clone(), "r1");
    let (mut b, first_b) = start(&p, b_store.clone(), "r1");
    let (trace_a, out_a) = drive(&mut a, first_a);
    let (trace_b, out_b) = drive(&mut b, first_b);
    assert_eq!(trace_a, trace_b);
    assert_eq!(out_a, Outcome::Done(HostValue::ok(HostValue::some(s("https://reports/1")))));
    assert_eq!(out_a, out_b);
    let ids: Vec<&str> = trace_a.iter().map(|t| t.split('|').next().unwrap()).collect();
    assert_eq!(ids, ["r1/0/0", "r1/0/1", "r1/0/2"]);
    // Byte-identical journals.
    assert_eq!(a.into_store().records().unwrap(), b.into_store().records().unwrap());

    // The plain in-memory façade asks the same things in the same order.
    let mut plain = p
        .program()
        .start("publish_report", &[s("cats")], &["Model", "Approval", "Reports"])
        .unwrap();
    let mut state = plain.run().unwrap();
    let mut plain_trace = Vec::new();
    while let telos::State::Suspended(sus) = state {
        plain_trace
            .push(format!("{}.{}{:?}", sus.request.effect, sus.request.op, sus.request.args));
        let op = PendingOperation {
            correlation: "x/0/0@0000000000000000000000000000000000000000000000000000000000000000"
                .parse()
                .unwrap(),
            effect: sus.request.effect.clone(),
            operation: sus.request.op.clone(),
            args: sus.request.args.clone(),
            binding: bindings()[0].clone(),
            delivery: Delivery::NotStarted,
            recovered: false,
        };
        state = plain.resume(sus.token, &provider(&op)).unwrap();
    }
    let journaled: Vec<String> =
        trace_a.iter().map(|t| t.split('|').nth(1).unwrap().to_owned()).collect();
    assert_eq!(plain_trace, journaled);
}

#[test]
fn recovery_after_the_draft_waits_again_without_asking_the_model() {
    // audit D2, §10.1, §12.1 "stop after committing a model reply and before approval".
    let p = program(REPLAY);
    let store = MemoryStore::new();
    let (mut live, draft) = start(&p, store.clone(), "r2");
    assert_eq!((draft.effect.as_str(), draft.recovered), ("Model", false));
    let approval = waiting(live.answer(&draft.correlation, &provider(&draft)).unwrap());
    assert_eq!(approval.args, vec![s("draft about cats")]);
    drop(live); // worker lost while waiting for approval

    let before = store.len();
    let (mut again, status) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    let recovered = waiting(status);
    // Replay supplied the draft: the first thing the host sees is the same approval.
    assert_eq!(recovered.correlation, approval.correlation);
    assert_eq!(recovered.args, approval.args);
    assert!(recovered.recovered);
    assert_eq!(recovered.delivery, Delivery::NotStarted);
    assert_eq!(store.len(), before, "replay appends nothing");

    let publish = waiting(again.answer(&recovered.correlation, &HostValue::Bool(true)).unwrap());
    assert_eq!(publish.correlation.op.to_string(), "r2/0/2");
    let done = again.answer(&publish.correlation, &provider(&publish)).unwrap();
    assert_eq!(
        done,
        Status::Finished(Outcome::Done(HostValue::ok(HostValue::some(s("https://reports/1")))))
    );
}

#[test]
fn duplicate_or_mismatched_approvals_do_not_advance() {
    // §12.1 "deliver a duplicate approval or one for different text".
    let p = program(REPLAY);
    let (mut live, draft) = start(&p, MemoryStore::new(), "r3");
    let approval = waiting(live.answer(&draft.correlation, &provider(&draft)).unwrap());
    let len = live.committed();

    // An approval of other text: same op ID, another digest.
    let other_text =
        Correlation { op: approval.correlation.op.clone(), input: draft.correlation.input };
    assert!(matches!(
        live.answer(&other_text, &HostValue::Bool(true)),
        Err(JournalError::Stale(_))
    ));
    // An answer of the wrong type stays pending.
    assert!(matches!(
        live.answer(&approval.correlation, &HostValue::int(1)),
        Err(JournalError::Refused(_))
    ));
    assert_eq!(live.committed(), len);
    assert_eq!(live.status(), &Status::Waiting(approval.clone()));

    // The first matching decision wins; the duplicate is stale.
    let denied = live.answer(&approval.correlation, &HostValue::Bool(false)).unwrap();
    assert_eq!(denied, Status::Finished(Outcome::Done(HostValue::ok(HostValue::none()))));
    assert!(matches!(
        live.answer(&approval.correlation, &HostValue::Bool(true)),
        Err(JournalError::Stale(_))
    ));
    // A denial yields Ok(None) and is the committed outcome.
    assert_eq!(live.status(), &Status::Finished(Outcome::Done(HostValue::ok(HostValue::none()))));
}

#[test]
fn calls_from_one_source_line_and_retries_get_distinct_deterministic_ids() {
    // audit D3, §10.3 item 1.
    let text = "effect Tick =\n    | Next(label: String) -> Int\n\nfn one() -> Int requires Tick {\n    Tick.Next(\"x\")\n}\n\nfn main() -> Int requires Tick {\n    mut total = 0\n    mut tries = 0\n    while (total < 3) {\n        total = total + one()\n        tries += 1\n    }\n    tries\n}\n";
    let p = program(text);
    let tick = [Binding::new("Tick", "v1", OperationClass::Observation)];
    let mut ids = Vec::new();
    let mut digests = Vec::new();
    let store = MemoryStore::new();
    let (mut live, status) =
        DurableRun::start(&p, store.clone(), run_id("r4"), "main", &[], &tick).unwrap();
    let mut status = status;
    while let Status::Waiting(op) = status {
        ids.push(op.correlation.op.to_string());
        digests.push(op.correlation.input);
        status = live.answer(&op.correlation, &HostValue::int(1)).unwrap();
    }
    assert_eq!(status, Status::Finished(Outcome::Done(HostValue::int(3))));
    assert_eq!(ids, ["r4/0/0", "r4/0/1", "r4/0/2"]);
    assert!(digests.windows(2).all(|w| w[0] == w[1]), "same input, same digest");
    // Verification re-derives the same IDs from the journal.
    let (_, verified) = DurableRun::verify(&p, store, &tick).unwrap();
    assert_eq!(verified, status);
}

#[test]
fn changed_program_input_or_binding_stops_before_dispatch() {
    // audit D4, §10.3 item 5, §12.1 "change generated code or the next tool input".
    let p = program(REPLAY);
    let store = MemoryStore::new();
    let (mut live, draft) = start(&p, store.clone(), "r5");
    let approval = waiting(live.answer(&draft.correlation, &provider(&draft)).unwrap());
    drop(live);
    let len = store.len();

    // Another program text.
    let changed = program(&REPLAY.replace("Some(url)", "Some(url)\n"));
    let e = DurableRun::recover(&changed, store.clone(), &bindings()).unwrap_err();
    assert!(matches!(e, JournalError::Version { field: "program source", .. }), "{e}");
    // Another build.
    let rebuilt = program(REPLAY).with_implementation("build-2");
    assert!(matches!(
        DurableRun::recover(&rebuilt, store.clone(), &bindings()),
        Err(JournalError::Version { field: "implementation", .. })
    ));
    // Another binding version.
    let mut newer = bindings();
    newer[1].version = "approval-v2".into();
    assert!(matches!(
        DurableRun::recover(&p, store.clone(), &newer),
        Err(JournalError::Version { field: "bindings", .. })
    ));

    // The recorded draft changes, so the next request's input differs from history.
    let mut tampered = store.clone().records().unwrap();
    let answered = String::from_utf8(tampered[2].clone())
        .unwrap()
        .replace("draft about cats", "draft about dogs");
    tampered[2] = answered.into_bytes();
    store.overwrite(2, tampered[2].clone());
    let e = DurableRun::recover(&p, store.clone(), &bindings()).unwrap_err();
    let JournalError::Divergence { record, recorded, replayed } = &e else { panic!("{e}") };
    assert_eq!(*record, 3);
    assert!(recorded.contains(&approval.correlation.input.to_string()), "{recorded}");
    assert!(replayed.contains("Approval.Wait"), "{replayed}");
    assert_eq!(store.len(), len, "nothing appended on divergence");

    // History asks for an operation the program never makes.
    let store = MemoryStore::new();
    let (mut live, draft) = start(&p, store.clone(), "r5b");
    live.answer(
        &draft.correlation,
        &HostValue::err(HostValue::error("ModelError", vec![s("down")])),
    )
    .unwrap();
    // A finished run whose terminal record is removed, then given a stray request.
    let records = store.clone().records().unwrap();
    store.truncate(records.len() - 1);
    let mut stray = store.clone();
    stray.append(store.len() as u64, &records[1]).unwrap();
    let e = DurableRun::recover(&p, store.clone(), &bindings()).unwrap_err();
    assert!(matches!(e, JournalError::Divergence { .. }), "{e}");
}

#[test]
fn nested_results_and_error_identities_survive_recovery() {
    // audit D5, §12.1 "replay a nominal error inside a nested result".
    let p = program(REPLAY);
    let store = MemoryStore::new();
    let (live, draft) = start(&p, store.clone(), "r6");
    drop(live);
    let (mut again, status) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    let draft2 = waiting(status);
    assert_eq!(draft2.correlation, draft.correlation);
    let model_error = HostValue::err(HostValue::error("ModelError", vec![s("x")]));
    let out = again.answer(&draft2.correlation, &model_error).unwrap();
    // The postfix `!` skips approval and publication; the error keeps its identity.
    assert_eq!(out, Status::Finished(Outcome::Done(model_error.clone())));
    let (_, recovered) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    assert_eq!(recovered, out);
    let (_, verified) = DurableRun::verify(&p, store, &bindings()).unwrap();
    assert_eq!(verified, out);
}

#[test]
fn two_workers_racing_commit_one_winner() {
    // §10.3 item 4, §12.1 "race cancellation against two workers completing one operation".
    let p = program(REPLAY);
    let store = MemoryStore::new();
    let (live, _) = start(&p, store.clone(), "r7");
    drop(live);
    let (mut w1, s1) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    let (mut w2, s2) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    let (op1, op2) = (waiting(s1), waiting(s2));
    assert_eq!(op1.correlation, op2.correlation);
    w1.answer(&op1.correlation, &provider(&op1)).unwrap();
    let lost = w2.cancel(&op2.correlation).unwrap_err();
    assert!(matches!(lost, JournalError::Store(StoreError::Conflict { .. })), "{lost}");
    assert!(matches!(w2.answer(&op2.correlation, &provider(&op2)), Err(JournalError::Poisoned)));
    // History holds the winner's answer only.
    let (_, status) = DurableRun::recover(&p, store, &bindings()).unwrap();
    assert_eq!(waiting(status).effect, "Approval");
}

#[test]
fn cancellation_is_committed_and_terminal_runs_do_not_restart() {
    let p = program(REPLAY);
    let store = MemoryStore::new();
    let (mut live, draft) = start(&p, store.clone(), "r8");
    let approval = waiting(live.answer(&draft.correlation, &provider(&draft)).unwrap());
    assert_eq!(live.cancel(&approval.correlation).unwrap(), Status::Finished(Outcome::Cancelled));
    assert!(matches!(
        live.answer(&approval.correlation, &HostValue::Bool(true)),
        Err(JournalError::Stale(_))
    ));
    let len = store.len();
    let (_, status) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    assert_eq!(status, Status::Finished(Outcome::Cancelled));
    let (_, verified) = DurableRun::verify(&p, store.clone(), &bindings()).unwrap();
    assert_eq!(verified, Status::Finished(Outcome::Cancelled));
    assert_eq!(store.len(), len);
    // A crash after the cancellation and before the terminal record: recovery
    // re-derives the outcome and commits it.
    store.truncate(len - 1);
    let (_, status) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    assert_eq!(status, Status::Finished(Outcome::Cancelled));
    assert_eq!(store.len(), len);
}

#[test]
fn crash_windows_between_commits_recover() {
    let p = program(REPLAY);
    let store = MemoryStore::new();
    let (mut live, first) = start(&p, store.clone(), "r9");
    let (_, out) = drive(&mut live, first);
    let full = store.clone().records().unwrap();
    // Header, then (request, answer) × 3, then the terminal outcome.
    assert_eq!(full.len(), 8);
    for cut in 1..full.len() {
        store.truncate(0);
        for (i, r) in full[..cut].iter().enumerate() {
            store.clone().append(i as u64, r).unwrap();
        }
        let (mut again, status) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
        let end = match status {
            Status::Finished(o) => o,
            Status::Waiting(op) => drive(&mut again, op).1,
        };
        assert_eq!(end, out, "cut at {cut}");
        assert_eq!(store.clone().records().unwrap(), full, "cut at {cut}: same journal");
    }
}

#[test]
fn an_uncertain_command_is_reported_for_reconciliation() {
    // §10.3 table, §12.1 "crash after publication and before local completion".
    let p = program(REPLAY);
    let store = MemoryStore::new();
    let (mut live, first) = start(&p, store.clone(), "r10");
    let approval = waiting(live.answer(&first.correlation, &provider(&first)).unwrap());
    let publish = waiting(live.answer(&approval.correlation, &HostValue::Bool(true)).unwrap());
    assert_eq!(live.begin_dispatch(&publish.correlation).unwrap(), 1);
    drop(live); // crashed after sending, before the provider's reply was committed

    let (mut again, status) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    let pending = waiting(status);
    assert_eq!(pending.correlation, publish.correlation, "redelivery keeps the ID");
    assert_eq!(pending.delivery, Delivery::MaybeDelivered(1));
    assert_eq!(pending.binding.class, OperationClass::Command);
    assert!(!pending.binding.class.redeliverable());
    // The host reconciles with the provider by ID and redelivers under the same key.
    assert_eq!(again.begin_dispatch(&pending.correlation).unwrap(), 2);
    let done = again.answer(&pending.correlation, &provider(&pending)).unwrap();
    assert!(matches!(done, Status::Finished(Outcome::Done(_))));
}

#[test]
fn collection_example_traces_are_stable() {
    // The pending `collection-independence` example (audit D8) under the default
    // collection policy: two runs and a verification agree.
    let p = program(COLLECTION);
    let log = [Binding::new("Log", "v1", OperationClass::Command)];
    let mut traces = Vec::new();
    for _ in 0..2 {
        let store = MemoryStore::new();
        let (mut live, mut status) =
            DurableRun::start(&p, store.clone(), run_id("c"), "main", &[], &log).unwrap();
        let mut trace = Vec::new();
        while let Status::Waiting(op) = status {
            trace.push(format!("{} {:?}", op.correlation, op.args));
            status = live.answer(&op.correlation, &HostValue::Unit).unwrap();
        }
        assert_eq!(status, Status::Finished(Outcome::Done(HostValue::int(3))));
        let (_, verified) = DurableRun::verify(&p, store, &log).unwrap();
        assert_eq!(verified, status);
        traces.push(trace);
    }
    assert_eq!(traces[0], traces[1]);
    assert_eq!(traces[0].len(), 3);
}

#[test]
fn the_collection_policy_is_not_pinned_and_does_not_change_the_journal() {
    // Audit D8 with the collector forced: a journal written by a worker that never
    // collects is recovered and finished by one that collects at every safe point.
    let log = [Binding::new("Log", "v1", OperationClass::Command)];
    let under = |collection| {
        program(COLLECTION).with_limits(telos::Limits { collection, ..telos::Limits::default() })
    };
    let (never, forced) =
        (under(telos::Collection::Never), under(telos::Collection::EverySafePoint));
    let journal = |p: &DurableProgram| {
        let store = MemoryStore::new();
        let (mut live, mut status) =
            DurableRun::start(p, store.clone(), run_id("c"), "main", &[], &log).unwrap();
        while let Status::Waiting(op) = status {
            status = live.answer(&op.correlation, &HostValue::Unit).unwrap();
        }
        assert_eq!(status, Status::Finished(Outcome::Done(HostValue::int(3))));
        let mut store = store;
        (store.records().unwrap(), live.collections())
    };
    let (plain, none) = journal(&never);
    let (collected, some) = journal(&forced);
    assert_eq!((none, plain), (0, collected));
    assert!(some > 3, "{some} collections");

    let store = MemoryStore::new();
    let (mut live, status) =
        DurableRun::start(&never, store.clone(), run_id("c"), "main", &[], &log).unwrap();
    let first = waiting(status);
    let _second = waiting(live.answer(&first.correlation, &HostValue::Unit).unwrap());
    drop(live);
    let (mut back, mut status) = DurableRun::recover(&forced, store.clone(), &log).unwrap();
    while let Status::Waiting(op) = status {
        status = back.answer(&op.correlation, &HostValue::Unit).unwrap();
    }
    assert_eq!(status, Status::Finished(Outcome::Done(HostValue::int(3))));
    assert!(back.collections() > 0);
    let (_, verified) = DurableRun::verify(&never, store, &log).unwrap();
    assert_eq!(verified, status);
}

#[test]
fn code_values_are_never_journaled() {
    let text = "effect Hook =\n    | Get(n: Int) -> Int\n\nfn main(n: Int) -> Int requires Hook {\n    Hook.Get(n)\n}\n";
    let p = program(text);
    let hook = [Binding::new("Hook", "v1", OperationClass::Observation)];
    let store = MemoryStore::new();
    let e = DurableRun::start(
        &p,
        store.clone(),
        run_id("h"),
        "main",
        &[HostValue::Opaque("<closure>".into())],
        &hook,
    )
    .unwrap_err();
    assert!(matches!(e, JournalError::NotDurable(_) | JournalError::Start(_)), "{e}");
    assert!(store.is_empty());
    let (mut live, status) =
        DurableRun::start(&p, store.clone(), run_id("h"), "main", &[HostValue::int(1)], &hook)
            .unwrap();
    let op = waiting(status);
    let e = live.answer(&op.correlation, &HostValue::Opaque("<fn f>".into())).unwrap_err();
    assert!(matches!(e, JournalError::NotDurable(_)), "{e}");
    assert_eq!(live.status(), &Status::Waiting(op));
}

// ---------------------------------------------------------------- files

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("telos-journal-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("run.journal")
}

#[test]
fn file_journal_survives_an_interrupted_append() {
    let p = program(REPLAY);
    let path = temp("torn");
    let approval = {
        let (mut live, draft) = start(&p, FileStore::open(&path).unwrap(), "f1");
        waiting(live.answer(&draft.correlation, &provider(&draft)).unwrap())
    };
    let good = std::fs::read(&path).unwrap();
    // An append cut off at every possible byte of a frame.
    let frame =
        b"TJ1 c 0123456789012345678901234567890123456789012345678901234567890123\nAbcdefghijkl\n";
    for cut in 1..=frame.len() {
        let mut bytes = good.clone();
        bytes.extend_from_slice(&frame[..cut]);
        std::fs::write(&path, &bytes).unwrap();
        let store = FileStore::open(&path).unwrap();
        assert_eq!(store.repaired(), Some(cut as u64), "cut {cut}");
        let (_, status) = DurableRun::recover(&p, store, &bindings()).unwrap();
        assert_eq!(waiting(status).correlation, approval.correlation);
        assert_eq!(std::fs::read(&path).unwrap(), good, "tail cut off on disk");
    }
    // Damage before the final record is not mistaken for a torn tail.
    let mut bytes = good.clone();
    let payload = bytes.iter().position(|&b| b == b'\n').unwrap() + 2;
    bytes[payload] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(FileStore::open(&path), Err(StoreError::Corrupt(_))));
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "nothing cut");
}

#[test]
fn file_journal_is_held_by_one_worker() {
    let path = temp("busy");
    let first = FileStore::open(&path).unwrap();
    assert!(matches!(FileStore::open(&path), Err(StoreError::Busy(_))));
    drop(first);
    FileStore::open(&path).unwrap();
}

const CHILD: &str = "TELOS_JOURNAL_CHILD";

/// Not a test on its own: a worker process the next test starts and kills.
#[test]
fn worker_process() {
    let Ok(spec) = std::env::var(CHILD) else { return };
    let (phase, path) = spec.split_once(':').unwrap();
    let p = program(REPLAY);
    let store = FileStore::open(path).unwrap();
    match phase {
        // Answer the draft, then die while waiting for approval.
        "draft" => {
            let (mut live, draft) = start(&p, store, "proc");
            let approval = waiting(live.answer(&draft.correlation, &provider(&draft)).unwrap());
            println!("PENDING {}", approval.correlation);
        }
        // Recover, approve, start publishing, then die before the reply is committed.
        "publish" => {
            let (mut live, status) = DurableRun::recover(&p, store, &bindings()).unwrap();
            let approval = waiting(status);
            assert!(approval.recovered);
            let publish =
                waiting(live.answer(&approval.correlation, &HostValue::Bool(true)).unwrap());
            live.begin_dispatch(&publish.correlation).unwrap();
            println!("PENDING {}", publish.correlation);
        }
        other => panic!("unknown phase {other}"),
    }
    // No unwinding, no destructors, no cleanup: the worker is lost (§10.4).
    std::process::abort();
}

fn kill_worker(phase: &str, path: &std::path::Path) -> Correlation {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["worker_process", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("{phase}:{}", path.display()))
        .output()
        .unwrap();
    assert!(!out.status.success(), "the worker aborts");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line =
        stdout.lines().find_map(|l| l.split_once("PENDING ").map(|(_, c)| c)).unwrap_or_else(
            || panic!("worker said: {stdout}\n{}", String::from_utf8_lossy(&out.stderr)),
        );
    line.parse().unwrap()
}

#[test]
fn a_fresh_process_recovers_after_worker_loss() {
    // audit D7 (without `bracket`, which the runtime lacks): worker processes are
    // aborted while suspended; this process recovers from the file.
    let p = program(REPLAY);
    let path = temp("process");
    let approval = kill_worker("draft", &path);
    {
        let (_, status) =
            DurableRun::recover(&p, FileStore::open(&path).unwrap(), &bindings()).unwrap();
        let pending = waiting(status);
        assert_eq!(pending.correlation, approval);
        assert_eq!(pending.args, vec![s("draft about cats")]);
    }
    let publish = kill_worker("publish", &path);
    assert_eq!(publish.op.to_string(), "proc/0/2");
    let (mut live, status) =
        DurableRun::recover(&p, FileStore::open(&path).unwrap(), &bindings()).unwrap();
    let pending = waiting(status);
    assert_eq!(pending.correlation, publish);
    assert_eq!(pending.delivery, Delivery::MaybeDelivered(1));
    let done = live.answer(&pending.correlation, &provider(&pending)).unwrap();
    assert_eq!(
        done,
        Status::Finished(Outcome::Done(HostValue::ok(HostValue::some(s("https://reports/1")))))
    );
    drop(live);
    let (_, verified) =
        DurableRun::verify(&p, FileStore::open(&path).unwrap(), &bindings()).unwrap();
    assert_eq!(verified, done);
}
