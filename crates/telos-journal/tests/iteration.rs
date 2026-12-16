//! Replay of a traversal whose `Next` asks the host (iteration design §H,
//! "Determinism"): a worker lost mid-loop recovers from the journal, reproduces the
//! loop's earlier `Next` requests without asking again, and waits at the same one.

#![allow(clippy::unwrap_used, missing_docs)]

use telos::HostValue;
use telos_core::Source;
use telos_journal::{
    Binding, DurableProgram, DurableRun, MemoryStore, OperationClass, Outcome, PendingOperation,
    RunId, Status,
};

const SOURCE: &str = r#"
effect Mail =
    | Receive(box: String) -> String?

type Inbox = | Inbox(String)

impl Iterate<Inbox, String, Unit> requires Mail {
    Start(_) => ()
    Next(Inbox(box), _) => match Mail.Receive(box) {
        Some(message) => (message, ())
        None => None
    }
}

fn joined(box: String) -> String requires Mail {
    mut out = ""
    for message in Inbox(box) {
        out = "{out}{message};"
    }
    out
}
"#;

fn program() -> DurableProgram {
    DurableProgram::load(&Source::new("iteration.telos", SOURCE).unwrap()).unwrap()
}

fn bindings() -> Vec<Binding> {
    vec![Binding::new("Mail", "mail-v1", OperationClass::Observation)]
}

fn waiting(status: Status) -> PendingOperation {
    match status {
        Status::Waiting(p) => p,
        Status::Finished(o) => panic!("expected a pending operation, got {o:?}"),
    }
}

/// The inbox: its `n`th message, then `None`.
fn answer(n: usize) -> HostValue {
    ["a", "b", "c"].get(n).map_or_else(HostValue::none, |m| HostValue::some(HostValue::string(*m)))
}

#[test]
fn a_recovered_traversal_waits_at_the_same_next_without_asking_again() {
    let p = program();
    let store = MemoryStore::new();
    let (mut live, status) = DurableRun::start(
        &p,
        store.clone(),
        RunId::new("it").unwrap(),
        "joined",
        &[HostValue::string("in")],
        &bindings(),
    )
    .unwrap();
    let mut op = waiting(status);
    let mut seen = Vec::new();
    for n in 0..2 {
        seen.push(op.correlation.op.to_string());
        op = waiting(live.answer(&op.correlation, &answer(n)).unwrap());
    }
    let third = op;
    drop(live); // worker lost while the third Next waits

    let before = store.len();
    let (mut again, status) = DurableRun::recover(&p, store.clone(), &bindings()).unwrap();
    let recovered = waiting(status);
    assert_eq!(recovered.correlation, third.correlation);
    assert_eq!((recovered.operation.as_str(), recovered.recovered), ("Receive", true));
    assert_eq!(store.len(), before, "replay appends nothing");
    assert_eq!(seen, ["it/0/0", "it/0/1"]);

    let mut op = recovered;
    let mut n = 2;
    let done = loop {
        match again.answer(&op.correlation, &answer(n)).unwrap() {
            Status::Waiting(next) => op = next,
            Status::Finished(o) => break o,
        }
        n += 1;
    };
    assert_eq!(n, 3, "one Next per item and one for the end");
    assert_eq!(done, Outcome::Done(HostValue::string("a;b;c;")));
}
