//! A one-shot release worker. Run once per incoming event or timer tick.
//! The Telos program owns the release policy. See the crate README for a walkthrough.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use telos::HostValue;
use telos_core::Source;
use telos_journal::{
    Binding, Correlation, Delivery, DurableProgram, DurableRun, FileStore, JournalError,
    OperationClass, Outcome, PendingOperation, RunId, Status, Store,
};

#[cfg(test)]
#[path = "release/tests.rs"]
mod tests;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Run = DurableRun<FileStore>;

fn bindings() -> [Binding; 3] {
    [
        Binding::new("Scanner", "scanner-v1", OperationClass::Wait),
        Binding::new("Wait", "approval-v1", OperationClass::Wait),
        Binding::new("Registry", "registry-v1", OperationClass::Command),
    ]
}

fn program() -> Result<DurableProgram> {
    let source = Source::new("release.telos", include_str!("release.telos"))
        .map_err(|e| format!("{e:?}"))?;
    let checked = DurableProgram::load(&source).map_err(|e| format!("{e:?}"))?;
    Ok(checked.with_implementation(option_env!("TELOS_BUILD_ID").unwrap_or("release-demo-v1")))
}

// A local timer service and a pretend remote registry each use one independent
// file per release. FileStore provides locking, conditional append and sync.
fn open(path: &Path) -> Result<FileStore> {
    Ok(FileStore::open(path).map_err(JournalError::from)?)
}

fn deadline(dir: &Path, timer: &PendingOperation, now: u64) -> Result<u64> {
    let mut timers = open(&dir.join("timer"))?;
    let key = format!("{} ", timer.correlation);
    match timers.records().map_err(JournalError::from)?.as_slice() {
        [] if timer.delivery == Delivery::NotStarted => {
            let delay = timer.args[0].to_string().parse::<u64>()?;
            let due = now.checked_add(delay).ok_or("deadline overflow")?;
            timers.append(0, format!("{key}{due}").as_bytes()).map_err(JournalError::from)?;
            Ok(due)
        }
        [record] => Ok(std::str::from_utf8(record)?
            .strip_prefix(&key)
            .ok_or("timer identity mismatch")?
            .parse()?),
        _ => Err("missing or invalid timer record".into()),
    }
}

fn publish(run: &mut Run, dir: &Path, op: &PendingOperation, crash: bool) -> Result<()> {
    let path = dir.join("registry");
    let in_doubt = matches!(op.delivery, Delivery::MaybeDelivered(_));
    if in_doubt && !path.try_exists()? {
        return Err("registry unavailable, reconcile before retrying".into());
    }
    let mut registry = open(&path)?;
    let key = &op.correlation.op;
    let publication = format!("{} {}", op.correlation, op.args[0]);
    // Look up the same idempotency key after worker loss. An empty ledger
    // authoritatively means absent only in this local provider.
    match registry.records().map_err(JournalError::from)?.as_slice() {
        [prior] if in_doubt && prior == publication.as_bytes() => println!("reconciled {key}"),
        [] => {
            run.begin_dispatch(&op.correlation)?;
            registry.append(0, publication.as_bytes()).map_err(JournalError::from)?;
            println!("published {} as {key}", op.args[0]);
            if crash {
                // Simulate process loss after the provider commit, with no destructors.
                std::process::exit(75);
            }
        }
        _ => return Err("registry identity mismatch".into()),
    }
    run.answer(&op.correlation, &HostValue::string(format!("receipt-{key}")))?;
    Ok(())
}

fn deliver(run: &mut Run, action: &str, correlation: &Correlation) -> Result<()> {
    let pending = run.pending();
    let op = pending.iter().find(|p| &p.correlation == correlation).ok_or("stale event")?;
    match (op.effect.as_str(), op.operation.as_str(), action) {
        ("Scanner", "Check", "pass" | "fail") => {
            run.answer(correlation, &HostValue::Bool(action == "pass"))?;
        }
        ("Wait", "Receive", "approve" | "deny") => {
            run.answer(correlation, &HostValue::string(action))?;
        }
        ("Scanner" | "Wait", _, "cancel") => {
            run.cancel(correlation)?;
        }
        _ => return Err("event does not match pending operation".into()),
    }
    Ok(())
}

fn worker(dir: &Path, args: &[&str], clock: impl FnOnce() -> u64, crash: bool) -> Result<Status> {
    let program = program()?;
    let path = dir.join("release.journal");
    if !matches!(args, ["start", ..]) && !path.try_exists()? {
        return Err("missing release journal".into());
    }
    let mut event = None;
    let (mut run, _) = match args {
        ["start", id, artifact] => {
            let id = RunId::new(id).ok_or("invalid run ID")?;
            std::fs::create_dir_all(dir)?;
            DurableRun::start(
                &program,
                open(&path)?,
                id,
                "release",
                &[HostValue::string(*artifact)],
                &bindings(),
            )?
        }
        ["verify"] => return Ok(DurableRun::verify(&program, open(&path)?, &bindings())?.1),
        [] | ["poll"] => DurableRun::recover(&program, open(&path)?, &bindings())?,
        [action @ ("pass" | "fail" | "approve" | "deny" | "cancel"), key] => {
            event = Some((*action, key.parse::<Correlation>()?));
            DurableRun::recover(&program, open(&path)?, &bindings())?
        }
        _ => return Err("expected start RUN ARTIFACT, poll, verify or ACTION CORRELATION".into()),
    };

    // Arm before exposing the approval. A due timer takes priority over an
    // incoming event on the same tick. After any answer, use fresh pending IDs.
    if let Some(timer) = run.pending().iter().find(|p| p.effect == "Wait" && p.operation == "Sleep")
    {
        let now = clock();
        let due = deadline(dir, timer, now)?;
        if timer.delivery == Delivery::NotStarted {
            run.begin_dispatch(&timer.correlation)?;
        }
        if now >= due {
            run.answer(&timer.correlation, &HostValue::Unit)?;
            event = None;
        } else {
            println!("review deadline {due} (Unix seconds)");
        }
    }
    if let Some((action, correlation)) = event {
        deliver(&mut run, action, &correlation)?;
    }
    for op in run.take_withdrawn() {
        println!("withdrawn {}.{} {}", op.effect, op.operation, op.correlation.op);
    }
    for op in run.pending() {
        match (op.effect.as_str(), op.operation.as_str()) {
            ("Registry", "Publish") => publish(&mut run, dir, &op, crash)?,
            ("Wait", "Sleep") => {}
            ("Scanner", "Check") | ("Wait", "Receive") => {
                if op.delivery == Delivery::NotStarted {
                    run.begin_dispatch(&op.correlation)?;
                }
                let actions = if op.effect == "Scanner" { "pass/fail" } else { "approve/deny" };
                println!("{} {actions} {}", op.args[0], op.correlation);
            }
            _ => return Err("unknown operation".into()),
        }
    }
    Ok(run.status().clone())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("expected a run directory")?;
    let actions: Vec<_> = args.collect();
    let mut args: Vec<_> = actions.iter().map(String::as_str).collect();
    let crash = args.last() == Some(&"--crash-after-publish");
    if crash {
        args.pop();
    }
    let clock = || SystemTime::now().duration_since(UNIX_EPOCH).expect("Unix clock").as_secs();
    match worker(Path::new(&dir), &args, clock, crash)? {
        Status::Waiting(_) => println!("waiting"),
        Status::Finished(Outcome::Done(value)) => println!("finished {value}"),
        Status::Finished(Outcome::Cancelled) => println!("cancelled"),
        Status::Finished(Outcome::Failed { message, .. }) => return Err(message.into()),
    }
    Ok(())
}
