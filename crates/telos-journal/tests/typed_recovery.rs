//! Typed payloads through a file journal and real worker loss, on the order program
//! of `examples/recover.rs`: record arguments, tagged-union, `Option` and `Result`
//! answers with declared errors, and an error raised `caused_by` a provider's error.
//! Every recovered value must be the exact one committed (field names, nominal
//! union and error identities), and the façade's declared-type check still guards
//! answers on a recovered run.

#![allow(clippy::unwrap_used, missing_docs)]

use std::path::{Path, PathBuf};

use telos::{Family, HostValue};
use telos_core::Source;
use telos_journal::codec::{decode_value, encode_value};
use telos_journal::{
    Binding, Correlation, Delivery, DurableProgram, DurableRun, FileStore, JournalError,
    OperationClass, Outcome, PendingOperation, RunId, Status,
};

const ORDER: &str = include_str!("../examples/order.telos");

fn program() -> DurableProgram {
    DurableProgram::load(&Source::new("order.telos", ORDER).unwrap()).unwrap()
}

fn bindings() -> Vec<Binding> {
    vec![
        Binding::new("Inventory", "inventory-v1", OperationClass::Observation),
        Binding::new("Approval", "approval-v1", OperationClass::Wait),
        Binding::new("Payments", "payments-v1", OperationClass::Command),
    ]
}

fn s(text: &str) -> HostValue {
    HostValue::string(text)
}

fn named(union: &str, tag: &str, fields: Vec<HostValue>) -> HostValue {
    HostValue::Variant { family: Family::Named(union.into()), tag: tag.into(), fields }
}

fn record(fields: &[(&str, HostValue)]) -> HostValue {
    HostValue::Record(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

fn item(sku: &str) -> HostValue {
    record(&[("sku", s(sku)), ("qty", HostValue::int(3))])
}

fn priced() -> HostValue {
    HostValue::ok(named("Quote", "Priced", vec![HostValue::int(30)]))
}

fn declined() -> HostValue {
    HostValue::err(HostValue::error("Declined", vec![s("card")]))
}

fn waiting(status: Status) -> PendingOperation {
    match status {
        Status::Waiting(p) => p,
        Status::Finished(o) => panic!("expected a pending operation, got {o:?}"),
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("telos-typed-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("order.journal")
}

fn recover(path: &Path) -> (DurableRun<FileStore>, Status) {
    DurableRun::recover(&program(), FileStore::open(path).unwrap(), &bindings()).unwrap()
}

#[test]
fn typed_payloads_have_exact_durable_forms() {
    for value in [
        item("tea"),
        priced(),
        HostValue::ok(named("Quote", "Backordered", vec![HostValue::int(9)])),
        HostValue::err(HostValue::error("OutOfStock", vec![s("pot")])),
        HostValue::some(s("ada")),
        HostValue::none(),
        declined(),
        HostValue::err(HostValue::error("PaymentFailed", vec![s("o-1")])),
        HostValue::ok(record(&[
            ("order", s("o-1")),
            ("status", named("Quote", "Priced", vec![HostValue::int(30)])),
            ("approver", HostValue::some(s("ada"))),
            ("receipt", HostValue::none()),
        ])),
    ] {
        assert_eq!(decode_value(&encode_value(&value).unwrap()).unwrap(), value, "{value}");
    }
}

const CHILD: &str = "TELOS_TYPED_CHILD";

/// Not a test on its own: a worker process the next test starts and kills.
#[test]
fn order_worker_process() {
    let Ok(spec) = std::env::var(CHILD) else { return };
    let (phase, path) = spec.split_once(':').unwrap();
    let p = program();
    let store = FileStore::open(path).unwrap();
    match phase {
        // Quote, then die while waiting for the approver.
        "quote" => {
            let args = [s("o-1"), item("tea")];
            let run = RunId::new("typed").unwrap();
            let (mut live, status) =
                DurableRun::start(&p, store, run, "place", &args, &bindings()).unwrap();
            let quote = waiting(status);
            assert_eq!(quote.args, vec![item("tea")]);
            let approval = waiting(live.answer(&quote.correlation, &priced()).unwrap());
            println!("PENDING {}", approval.correlation);
        }
        // Approve, dispatch the charge, then die before its outcome is committed.
        "charge" => {
            let (mut live, status) = DurableRun::recover(&p, store, &bindings()).unwrap();
            let approval = waiting(status);
            assert!(approval.recovered);
            let charge =
                waiting(live.answer(&approval.correlation, &HostValue::some(s("ada"))).unwrap());
            live.begin_dispatch(&charge.correlation).unwrap();
            println!("PENDING {}", charge.correlation);
        }
        other => panic!("unknown phase {other}"),
    }
    // No unwinding, no destructors, no cleanup: the worker is lost (§10.4).
    std::process::abort();
}

fn kill_worker(phase: &str, path: &Path) -> Correlation {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["order_worker_process", "--exact", "--nocapture", "--test-threads=1"])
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
fn a_declined_charge_recovers_as_the_declared_error_it_caused() {
    let path = temp("declined");
    let approval = kill_worker("quote", &path);
    {
        let (_, status) = recover(&path);
        let pending = waiting(status);
        assert_eq!(pending.correlation, approval);
        assert_eq!(pending.args, vec![s("o-1"), HostValue::int(30)], "from the Priced answer");
    }
    let charge = kill_worker("charge", &path);
    assert_eq!(charge.op.to_string(), "typed/0/2");
    let (mut live, status) = recover(&path);
    let pending = waiting(status);
    assert_eq!(pending.correlation, charge);
    assert_eq!(pending.delivery, Delivery::MaybeDelivered(1));
    // The recovered run still checks answers against the declared answer type, and a
    // refusal commits nothing.
    for wrong in [
        HostValue::err(HostValue::error("OutOfStock", vec![s("tea")])),
        HostValue::err(HostValue::error("Declined", vec![HostValue::int(1)])),
        HostValue::ok(HostValue::int(1)),
    ] {
        let e = live.answer(&pending.correlation, &wrong).unwrap_err();
        assert!(matches!(e, JournalError::Refused(_)), "{wrong}: {e}");
    }
    // `Declined(_) as err => PaymentFailed(order) caused_by err`: the run ends with
    // the replacement only; the cause is diagnostic and not part of the value (§8.5).
    let failed = HostValue::err(HostValue::error("PaymentFailed", vec![s("o-1")]));
    let done = live.answer(&pending.correlation, &declined()).unwrap();
    assert_eq!(done, Status::Finished(Outcome::Done(failed)));
    drop(live);
    let (_, again) = recover(&path);
    assert_eq!(again, done, "a terminal run recovers to its committed outcome");
    let (_, verified) =
        DurableRun::verify(&program(), FileStore::open(&path).unwrap(), &bindings()).unwrap();
    assert_eq!(verified, done, "strict replay of the whole file agrees");
}

#[test]
fn a_recovered_receipt_rebuilds_the_typed_result() {
    let path = temp("receipt");
    kill_worker("quote", &path);
    let charge = kill_worker("charge", &path);
    let (mut live, status) = recover(&path);
    assert_eq!(waiting(status).correlation, charge);
    let done = live.answer(&charge, &HostValue::ok(s("rcpt-1"))).unwrap();
    let expected = HostValue::ok(record(&[
        ("order", s("o-1")),
        ("status", named("Quote", "Priced", vec![HostValue::int(30)])),
        ("approver", HostValue::some(s("ada"))),
        ("receipt", HostValue::some(s("rcpt-1"))),
    ]));
    assert_eq!(done, Status::Finished(Outcome::Done(expected)));
    drop(live);
    let (_, verified) =
        DurableRun::verify(&program(), FileStore::open(&path).unwrap(), &bindings()).unwrap();
    assert_eq!(verified, done);
}

#[test]
fn backordered_and_out_of_stock_answers_end_without_charging() {
    let p = program();
    for (sku, answer, expected) in [
        (
            "pot",
            HostValue::ok(named("Quote", "Backordered", vec![HostValue::int(9)])),
            HostValue::ok(record(&[
                ("order", s("o-2")),
                ("status", named("Quote", "Backordered", vec![HostValue::int(9)])),
                ("approver", HostValue::none()),
                ("receipt", HostValue::none()),
            ])),
        ),
        (
            "cup",
            HostValue::err(HostValue::error("OutOfStock", vec![s("cup")])),
            HostValue::err(HostValue::error("OutOfStock", vec![s("cup")])),
        ),
    ] {
        let path = temp(sku);
        let run = RunId::new(sku).unwrap();
        let args = [s("o-2"), item(sku)];
        let (mut live, status) = DurableRun::start(
            &p,
            FileStore::open(&path).unwrap(),
            run,
            "place",
            &args,
            &bindings(),
        )
        .unwrap();
        let quote = waiting(status);
        let done = live.answer(&quote.correlation, &answer).unwrap();
        assert_eq!(done, Status::Finished(Outcome::Done(expected)), "{sku}");
        drop(live);
        assert_eq!(recover(&path).1, done, "{sku}");
    }
}

#[test]
fn ill_typed_arguments_are_refused_before_anything_is_journaled() {
    let p = program();
    let path = temp("refused");
    let run = RunId::new("bad").unwrap();
    let args = [s("o-3"), record(&[("sku", s("tea"))])];
    let e =
        DurableRun::start(&p, FileStore::open(&path).unwrap(), run, "place", &args, &bindings())
            .err()
            .unwrap();
    assert!(matches!(e, JournalError::Start(_)), "{e}");
    assert!(e.to_string().contains("Expected field qty"), "{e}");
}
