//! A durable worker you can kill: runs `order.telos` against a file journal and a
//! pretend payment provider, so recovery can be tried by hand.
//!
//! ```text
//! cargo run -p telos-journal --example recover -- DIR [--approve NAME] [--crash-in-charge] [--decline]
//! ```
//!
//! Each invocation is one worker. It opens `DIR/order.journal` (starting run `order-1`
//! when it is empty, recovering otherwise), replays the history without asking any
//! provider again, and serves pending operations until the run ends or it has to wait:
//!
//! - `Inventory.Quote` (an observation) is answered from a fixed price list.
//! - `Approval.Wait` (a wait) is answered only when `--approve NAME` is given;
//!   otherwise the worker prints the correlation an approver must quote and exits.
//! - `Payments.Charge` (a command) is dispatched through `DIR/provider.ledger`, a
//!   stand-in provider that deduplicates by operation ID. `--crash-in-charge` aborts the
//!   worker after the provider took the charge and before the receipt was journaled;
//!   the next worker sees `MaybeDelivered` and reconciles by asking the ledger for the
//!   operation ID instead of charging again. `--decline` makes the provider decline,
//!   which the program turns into `PaymentFailed caused_by Declined`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use telos::{Family, HostValue};
use telos_core::Source;
use telos_journal::{
    Binding, Delivery, DurableProgram, DurableRun, FileStore, OperationClass, Outcome,
    PendingOperation, RunId, Status, Store,
};

const ORDER: &str = include_str!("order.telos");

struct Options {
    dir: PathBuf,
    approve: Option<String>,
    crash_in_charge: bool,
    decline: bool,
}

fn options() -> Result<Options, String> {
    let mut args = std::env::args().skip(1);
    let mut options =
        Options { dir: PathBuf::new(), approve: None, crash_in_charge: false, decline: false };
    let mut dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--approve" => options.approve = Some(args.next().ok_or("--approve needs a name")?),
            "--crash-in-charge" => options.crash_in_charge = true,
            "--decline" => options.decline = true,
            flag if flag.starts_with("--") => return Err(format!("unknown flag {flag}")),
            path if dir.is_none() => dir = Some(PathBuf::from(path)),
            extra => return Err(format!("unexpected argument {extra}")),
        }
    }
    options.dir =
        dir.ok_or("usage: recover DIR [--approve NAME] [--crash-in-charge] [--decline]")?;
    Ok(options)
}

/// The effect bindings, with the class that tells recovery what is safe to repeat.
fn bindings() -> [Binding; 3] {
    [
        Binding::new("Inventory", "inventory-v1", OperationClass::Observation),
        Binding::new("Approval", "approval-v1", OperationClass::Wait),
        Binding::new("Payments", "payments-v1", OperationClass::Command),
    ]
}

fn named(union: &str, tag: &str, fields: Vec<HostValue>) -> HostValue {
    HostValue::Variant { family: Family::Named(union.into()), tag: tag.into(), fields }
}

/// The pretend provider: one line per accepted charge, `OP-ID RESULT`. Charging is
/// idempotent on the operation ID, which the worker sends as the idempotency key.
struct Ledger(PathBuf);

impl Ledger {
    fn lookup(&self, op: &str) -> Option<String> {
        let text = std::fs::read_to_string(&self.0).ok()?;
        text.lines().find_map(|line| line.strip_prefix(op)?.strip_prefix(' ').map(str::to_owned))
    }

    fn charge(&self, op: &str, total: &HostValue, decline: bool) -> String {
        if let Some(earlier) = self.lookup(op) {
            return earlier;
        }
        let result = if decline { "declined".to_owned() } else { format!("rcpt-{op}-{total}") };
        let mut text = std::fs::read_to_string(&self.0).unwrap_or_default();
        text.push_str(&format!("{op} {result}\n"));
        std::fs::write(&self.0, text).expect("ledger is writable");
        result
    }
}

fn charge_answer(result: &str) -> HostValue {
    if result == "declined" {
        HostValue::err(HostValue::error("Declined", vec![HostValue::string("card declined")]))
    } else {
        HostValue::ok(HostValue::string(result))
    }
}

/// What to answer `op` with, or `None` to stop and wait.
fn serve<S: Store>(
    live: &mut DurableRun<S>,
    op: &PendingOperation,
    options: &Options,
    ledger: &Ledger,
) -> Option<HostValue> {
    let key = op.correlation.op.to_string();
    match (op.effect.as_str(), op.operation.as_str()) {
        ("Inventory", "Quote") => {
            let HostValue::Record(item) = &op.args[0] else {
                unreachable!("checked by the façade")
            };
            let sku = item["sku"].to_string();
            Some(match sku.as_str() {
                "\"tea\"" => HostValue::ok(named("Quote", "Priced", vec![HostValue::int(30)])),
                "\"pot\"" => HostValue::ok(named("Quote", "Backordered", vec![HostValue::int(9)])),
                _ => HostValue::err(HostValue::error("OutOfStock", vec![item["sku"].clone()])),
            })
        }
        ("Approval", "Wait") => match &options.approve {
            Some(name) => Some(HostValue::some(HostValue::string(name))),
            None => {
                println!(
                    "waiting for approval of {} for {}; approve with:",
                    op.args[0], op.args[1]
                );
                println!("  --approve NAME   (correlation {})", op.correlation);
                None
            }
        },
        ("Payments", "Charge") => {
            if let Delivery::MaybeDelivered(times) = op.delivery {
                // A command that may have reached the provider is never simply retried:
                // ask the provider about this operation ID first (§10.3).
                println!("reconciling {key} (dispatched {times}x before the worker was lost)");
                if let Some(result) = ledger.lookup(&key) {
                    println!("  provider already has it: {result}");
                    return Some(charge_answer(&result));
                }
                println!("  provider never saw it: dispatching again with the same key");
            }
            live.begin_dispatch(&op.correlation).expect("dispatch marker is durable");
            let result = ledger.charge(&key, &op.args[1], options.decline);
            if options.crash_in_charge {
                println!("charged {key}; crashing before the receipt is journaled");
                std::process::abort();
            }
            Some(charge_answer(&result))
        }
        other => unreachable!("not in order.telos: {other:?}"),
    }
}

fn run(options: &Options) -> Result<Option<Outcome>, String> {
    std::fs::create_dir_all(&options.dir).map_err(|e| e.to_string())?;
    let source = Source::new("order.telos", ORDER).map_err(|e| format!("{e:?}"))?;
    let program = DurableProgram::load(&source).map_err(|e| format!("{e:?}"))?;
    let journal = options.dir.join("order.journal");
    let ledger = Ledger(options.dir.join("provider.ledger"));
    let mut store = FileStore::open(&journal).map_err(|e| e.to_string())?;
    if let Some(cut) = store.repaired() {
        println!("cut {cut} bytes of an interrupted append");
    }
    let fresh = store.records().map_err(|e| e.to_string())?.is_empty();
    let (mut live, mut status) = if fresh {
        let item = HostValue::Record(
            [("sku".into(), HostValue::string("tea")), ("qty".into(), HostValue::int(3))].into(),
        );
        let args = [HostValue::string("o-1"), item];
        let run = RunId::new("order-1").expect("valid id");
        println!("starting {} in {}", run, display(&journal));
        DurableRun::start(&program, store, run, "place", &args, &bindings())
    } else {
        println!("recovering {}", display(&journal));
        DurableRun::recover(&program, store, &bindings())
    }
    .map_err(|e| e.to_string())?;
    loop {
        match status {
            Status::Finished(outcome) => return Ok(Some(outcome)),
            Status::Waiting(op) => {
                let how = if op.recovered { "recovered" } else { "issued" };
                let args: Vec<String> = op.args.iter().map(ToString::to_string).collect();
                println!(
                    "{how} {} {}.{}({})",
                    op.correlation.op,
                    op.effect,
                    op.operation,
                    args.join(", ")
                );
                let Some(answer) = serve(&mut live, &op, options, &ledger) else { return Ok(None) };
                println!("  answer {answer}");
                status = live.answer(&op.correlation, &answer).map_err(|e| e.to_string())?;
            }
        }
    }
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

fn main() -> ExitCode {
    let options = match options() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(64);
        }
    };
    match run(&options) {
        Ok(Some(outcome)) => {
            match outcome {
                Outcome::Done(value) => println!("finished: {value}"),
                other => println!("finished: {other:?}"),
            }
            ExitCode::SUCCESS
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
