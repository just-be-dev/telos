//! [`JournalHost`]: the Rust host adapter for the [`host`](crate::host) checks, on
//! `telos-journal` and the checked `telos` façade.
//!
//! Worker loss is dropping a [`DurableRun`] (a lost worker runs no code) and recovering
//! from its store; the in-memory baseline is a plain [`telos::Execution`]. The adapter
//! provides [`Hook::Journal`] and [`Hook::ForcedCollection`] (the runtime's
//! [`Collection`] policy, through [`DurableProgram::with_limits`] and
//! [`telos::embed::Program::start_with`]). Cancellation runs cleanup as ordinary work, so it
//! also provides [`Hook::CleanupRequests`] (requests issued by releases after a cancel,
//! journaled like any other), [`Hook::MaskedCancel`] ([`telos::Execution::cancel`]
//! leaves a request of a running release pending) and [`Hook::ExitReport`]
//! ([`telos::Execution::secondary_causes`]). A frame or heap limit ends a run as a
//! defect with code `frame-limit` or `heap-limit` after its cleanup ran
//! ([`Hook::LimitOutcome`]; the limits are [`Limits`]). `File` requests of
//! `File.open` go to [`NativeFiles`] over a temporary directory ([`Hook::FileSystem`]).
//! `Heap` is the runtime's: an entry requiring it starts with no capabilities
//! ([`Hook::HeapDischarge`]).

use telos::{Collection, HostValue, Limits};
use telos_core::Source;
use telos_journal::{
    Binding, Delivery, DurableProgram, DurableRun, JournalError, MemoryStore, OperationClass,
    Outcome, PendingOperation, RunId, Status, Store, codec,
};

use crate::files::{NativeFiles, TempDir};
use crate::host::{Hook, HostAdapter, Observed, ScenarioInput};

/// The `telos-journal` host adapter.
#[derive(Clone, Copy, Debug, Default)]
pub struct JournalHost;

impl HostAdapter for JournalHost {
    fn supports(&self, hook: Hook) -> bool {
        matches!(
            hook,
            Hook::Journal
                | Hook::ForcedCollection
                | Hook::CleanupRequests
                | Hook::MaskedCancel
                | Hook::ExitReport
                | Hook::LimitOutcome
                | Hook::FileSystem
                | Hook::TaskIdentity
                | Hook::HeapDischarge
        )
    }

    fn run(&mut self, input: &ScenarioInput<'_>) -> Observed {
        let result = match (input.program, input.scenario.id) {
            ("durability/replay", "D1") => replay_d1(input.source),
            ("durability/replay", "D2") => replay_d2(input.source),
            ("durability/replay", "D3") => replay_d3(input),
            ("durability/replay", "D4") => replay_d4(input.source),
            ("durability/replay", "D5") => replay_d5(input.source),
            ("durability/replay", "command-in-doubt") => command_in_doubt(input.source),
            ("durability/worker-loss", "no-cleanup-on-loss") => worker_loss(input.source, false),
            ("durability/worker-loss", "recover-completes") => worker_loss(input.source, true),
            ("durability/worker-loss", "recover-cancels") => recover_cancels(input.source),
            ("cleanup/cancel-while-suspended", "release-after-cancel") => {
                release_after_cancel(input.source)
            }
            ("cleanup/cancel-while-suspended", "journaled") => cancel_journaled(input.source),
            ("cleanup/masked-release", "masked") => masked_release(input.source),
            ("cleanup/release-failure", "secondary-cause") => secondary_cause(input.source),
            ("cleanup/file-open", "writes-and-closes") => file_writes(input.source),
            ("cleanup/file-open", "open-fails") => file_open_fails(input.source),
            ("cleanup/file-open", "outside-grant") => file_outside_grant(input.source),
            ("cleanup/file-open", "cancel-closes") => file_cancel_closes(input.source),
            ("cleanup/file-open", "journaled") => file_journaled(input.source),
            ("control/recursion-limit", "limit-outcome") => limit_outcome(input.source),
            ("control/recursion-limit", "limit-releases") => limit_releases(input.source),
            ("concurrency/scheduling-order", "fork-order") => fork_order(input.source),
            ("concurrency/scheduling-order", "any-answer-order") => any_answer_order(input.source),
            ("concurrency/fail-fast", "runtime-cancel") => runtime_cancel(input.source),
            ("concurrency/selective-waiting", scenario @ ("receive-wins" | "timer-wins")) => {
                selective_waiting(input.source, scenario == "receive-wins")
            }
            ("concurrency/selective-waiting", "ready-together") => ready_together(input.source),
            ("concurrency/scheduling-order", "journaled") => scheduling_journaled(input.source),
            ("concurrency/fail-fast", "journaled") => fail_fast_journaled(input.source),
            ("concurrency/selective-waiting", "journaled") => selective_journaled(input.source),
            ("durability/collection-independence", "baseline") => collection_baseline(input.source),
            ("durability/collection-independence", "forced-collection") => {
                forced_collection(input.source)
            }
            ("ownership/heap-counter-aliases", "discharged") => heap_discharged(input.source),
            ("ownership/heap-counter-aliases", "collected-and-journaled") => {
                heap_collected_journaled(input.source)
            }
            (program, scenario) => {
                return Observed::pending(format!(
                    "JournalHost has no implementation of {program}#{scenario}"
                ));
            }
        };
        result.into()
    }
}

type Check = Result<String, String>;

macro_rules! ensure {
    ($cond:expr, $($fmt:tt)+) => {
        if !$cond {
            return Err(format!($($fmt)+));
        }
    };
}

fn load(name: &str, text: &str) -> Result<DurableProgram, String> {
    let source = Source::new(name, text).map_err(|e| format!("load: {e:?}"))?;
    DurableProgram::load(&source).map_err(|e| format!("load: {e}"))
}

fn run_id(id: &str) -> Result<RunId, String> {
    RunId::new(id).ok_or_else(|| format!("bad run id {id}"))
}

fn j<T>(what: &str, r: Result<T, JournalError>) -> Result<T, String> {
    r.map_err(|e| format!("{what}: {e}"))
}

fn waiting(what: &str, status: Status) -> Result<PendingOperation, String> {
    match status {
        Status::Waiting(op) => Ok(op),
        Status::Finished(o) => {
            Err(format!("{what}: expected a pending operation, run ended {o:?}"))
        }
    }
}

fn len(store: &MemoryStore) -> usize {
    store.len()
}

fn records(store: &MemoryStore) -> Result<Vec<Vec<u8>>, String> {
    store.clone().records().map_err(|e| format!("store: {e}"))
}

/// `Effect.Op` of a pending operation.
fn op_name(op: &PendingOperation) -> String {
    format!("{}.{}", op.effect, op.operation)
}

// ------------------------------------------------------------ durability/replay

const REPLAY_ENTRY: &str = "publish_report";

fn replay_args() -> Vec<HostValue> {
    vec![HostValue::string("cats")]
}

fn replay_bindings() -> Vec<Binding> {
    vec![
        Binding::new("Model", "model-v1", OperationClass::Observation),
        Binding::new("Approval", "approval-v1", OperationClass::Wait),
        Binding::new("Reports", "reports-v1", OperationClass::Command),
    ]
}

/// The providers' answers to the replay program's requests.
fn replay_answer(effect: &str, op: &str) -> Result<HostValue, String> {
    match (effect, op) {
        ("Model", "Draft") => Ok(HostValue::ok(HostValue::string("draft about cats"))),
        ("Approval", "Wait") => Ok(HostValue::Bool(true)),
        ("Reports", "Publish") => Ok(HostValue::ok(HostValue::string("https://reports/1"))),
        other => Err(format!("unexpected request {other:?}")),
    }
}

fn published() -> Outcome {
    Outcome::Done(HostValue::ok(HostValue::some(HostValue::string("https://reports/1"))))
}

fn start_replay(
    p: &DurableProgram,
    store: MemoryStore,
    run: &str,
) -> Result<(DurableRun<MemoryStore>, PendingOperation), String> {
    let (live, status) = j(
        "start",
        DurableRun::start(p, store, run_id(run)?, REPLAY_ENTRY, &replay_args(), &replay_bindings()),
    )?;
    Ok((live, waiting("start", status)?))
}

/// A request as the host sees it: `op_id|Effect.Op(args)|digest`.
fn line(op: &PendingOperation) -> String {
    format!("{}|{}{:?}|{}", op.correlation.op, op_name(op), op.args, op.correlation.input)
}

/// Answer every request with `answer` until the run ends; the requests in order.
fn drive(
    live: &mut DurableRun<MemoryStore>,
    first: PendingOperation,
    answer: impl Fn(&PendingOperation) -> Result<HostValue, String>,
) -> Result<(Vec<PendingOperation>, Outcome), String> {
    let mut seen = Vec::new();
    let mut op = first;
    loop {
        let value = answer(&op)?;
        let status = j(&format!("answer {}", op_name(&op)), live.answer(&op.correlation, &value))?;
        seen.push(op);
        match status {
            Status::Waiting(next) => op = next,
            Status::Finished(o) => return Ok((seen, o)),
        }
    }
}

/// The plain in-memory façade: requests as `Effect.Op(args)` and the result.
fn in_memory(
    p: &DurableProgram,
    entry: &str,
    args: &[HostValue],
    caps: &[&str],
    answer: impl Fn(&str, &str) -> Result<HostValue, String>,
) -> Result<(Vec<String>, HostValue), String> {
    let (trace, value, _) = in_memory_with(p, Limits::default(), entry, args, caps, answer)?;
    Ok((trace, value))
}

/// [`in_memory`] under `limits`, with the number of heap collections it ran.
fn in_memory_with(
    p: &DurableProgram,
    limits: Limits,
    entry: &str,
    args: &[HostValue],
    caps: &[&str],
    answer: impl Fn(&str, &str) -> Result<HostValue, String>,
) -> Result<(Vec<String>, HostValue, u64), String> {
    let mut exec =
        p.program().start_with(entry, args, caps, limits).map_err(|e| format!("start: {e}"))?;
    let mut state = exec.run().map_err(|e| format!("run: {e}"))?;
    let mut trace = Vec::new();
    loop {
        match state {
            telos::State::Done(v) => return Ok((trace, v, exec.collections())),
            telos::State::Cancelled => return Err("cancelled".into()),
            telos::State::Suspended(s) => {
                trace.push(format!("{}.{}{:?}", s.request.effect, s.request.op, s.request.args));
                let value = answer(&s.request.effect, &s.request.op)?;
                state = exec.resume(s.token, &value).map_err(|e| format!("resume: {e}"))?;
            }
        }
    }
}

fn replay_d1(text: &str) -> Check {
    let p = load("durability/replay.telos", text)?;
    let mut runs = Vec::new();
    for _ in 0..2 {
        let store = MemoryStore::new();
        let (mut live, first) = start_replay(&p, store.clone(), "d1")?;
        let (ops, out) = drive(&mut live, first, |op| replay_answer(&op.effect, &op.operation))?;
        runs.push((ops.iter().map(line).collect::<Vec<_>>(), out, records(&store)?));
    }
    let (a, b) = (&runs[0], &runs[1]);
    ensure!(a.0 == b.0, "journaled runs asked differently: {:?} vs {:?}", a.0, b.0);
    ensure!(a.1 == published(), "journaled result {:?}, expected {:?}", a.1, published());
    ensure!(a.1 == b.1, "journaled results differ: {:?} vs {:?}", a.1, b.1);
    ensure!(a.2 == b.2, "the two journals differ");
    let (plain, value) = in_memory(
        &p,
        REPLAY_ENTRY,
        &replay_args(),
        &["Model", "Approval", "Reports"],
        replay_answer,
    )?;
    let journaled: Vec<String> =
        a.0.iter().map(|l| l.split('|').nth(1).unwrap_or_default().to_owned()).collect();
    ensure!(plain == journaled, "in-memory requests {plain:?}, journaled {journaled:?}");
    ensure!(Outcome::Done(value.clone()) == a.1, "in-memory result {value:?}, journaled {:?}", a.1);
    Ok(format!("{} requests, identical in memory and in two journals", plain.len()))
}

fn replay_d2(text: &str) -> Check {
    let p = load("durability/replay.telos", text)?;
    let store = MemoryStore::new();
    let (mut live, draft) = start_replay(&p, store.clone(), "d2")?;
    ensure!(op_name(&draft) == "Model.Draft", "first request {}", op_name(&draft));
    j("dispatch draft", live.begin_dispatch(&draft.correlation))?;
    let approval = waiting(
        "answer draft",
        j("answer draft", live.answer(&draft.correlation, &replay_answer("Model", "Draft")?))?,
    )?;
    ensure!(op_name(&approval) == "Approval.Wait", "second request {}", op_name(&approval));
    drop(live); // the worker is lost while waiting for approval

    let before = len(&store);
    let (mut again, status) =
        j("recover", DurableRun::recover(&p, store.clone(), &replay_bindings()))?;
    let recovered = waiting("recover", status)?;
    ensure!(
        op_name(&recovered) == "Approval.Wait",
        "replay stopped at {} (a second Model.Draft dispatch?)",
        op_name(&recovered)
    );
    ensure!(recovered.recovered, "the pending wait is not marked recovered");
    ensure!(
        recovered.correlation == approval.correlation,
        "op_id/input {} after replay, {} before",
        recovered.correlation,
        approval.correlation
    );
    ensure!(recovered.args == approval.args, "wait arguments changed: {:?}", recovered.args);
    ensure!(recovered.delivery == Delivery::NotStarted, "wait delivery {:?}", recovered.delivery);
    ensure!(len(&store) == before, "replay appended {} records", len(&store) - before);
    let id = recovered.correlation.op.to_string();
    let rest = drive(&mut again, recovered, |op| replay_answer(&op.effect, &op.operation))?;
    ensure!(rest.1 == published(), "result after recovery {:?}", rest.1);
    let drafts = rest.0.iter().filter(|o| o.effect == "Model").count();
    ensure!(drafts == 0, "the recovered run asked Model.Draft {drafts} more times");
    Ok(format!("replay suspended at Approval.Wait {id} without re-dispatching Model.Draft"))
}

fn replay_d3(input: &ScenarioInput<'_>) -> Check {
    let p = load("durability/replay.telos", input.source)?;
    let mut traces = Vec::new();
    for _ in 0..2 {
        let (mut live, first) = start_replay(&p, MemoryStore::new(), "d3")?;
        let (ops, _) = drive(&mut live, first, |op| replay_answer(&op.effect, &op.operation))?;
        traces.push(ops.iter().map(|o| o.correlation.op.to_string()).collect::<Vec<_>>());
    }
    ensure!(traces[0] == ["d3/0/0", "d3/0/1", "d3/0/2"], "op_ids {:?}", traces[0]);
    ensure!(traces[0] == traces[1], "re-execution gave {:?}, then {:?}", traces[0], traces[1]);

    // One source line, several requests: the loop body `Log.Ev(label)`.
    let sibling = "durability/collection-independence";
    let c = load(sibling, &input.pending_source(sibling)?)?;
    let log = [Binding::new("Log", "log-v1", OperationClass::Command)];
    let store = MemoryStore::new();
    let (mut live, status) =
        j("start", DurableRun::start(&c, store.clone(), run_id("d3c")?, "main", &[], &log))?;
    let (ops, out) = drive(&mut live, waiting("start", status)?, |_| Ok(HostValue::Unit))?;
    let ids: Vec<String> = ops.iter().map(|o| o.correlation.op.to_string()).collect();
    ensure!(ids == ["d3c/0/0", "d3c/0/1", "d3c/0/2"], "loop-line op_ids {ids:?}");
    let (_, verified) = j("verify", DurableRun::verify(&c, store, &log))?;
    ensure!(
        verified == Status::Finished(out.clone()),
        "verification gave {verified:?}, run {out:?}"
    );
    Ok(format!("{} and loop line {}", traces[0].join(", "), ids.join(", ")))
}

fn replay_d4(text: &str) -> Check {
    let p = load("durability/replay.telos", text)?;
    let store = MemoryStore::new();
    let (mut live, draft) = start_replay(&p, store.clone(), "d4")?;
    let approval = waiting(
        "answer draft",
        j("answer draft", live.answer(&draft.correlation, &replay_answer("Model", "Draft")?))?,
    )?;
    drop(live);
    let before = records(&store)?;

    // A changed program.
    let changed = load("durability/replay.telos", &text.replace("Some(url)", "Some(url)\n"))?;
    match DurableRun::recover(&changed, store.clone(), &replay_bindings()) {
        Err(JournalError::Version { field, .. }) => {
            ensure!(field == "program source", "changed program refused on {field}");
        }
        Err(e) => return Err(format!("changed program: unexpected refusal {e}")),
        Ok((_, s)) => return Err(format!("changed program replayed to {s:?}")),
    }
    ensure!(records(&store)? == before, "the changed program appended to the journal");

    // A changed request argument: the recorded draft differs, so the replayed
    // Approval.Wait(text) input no longer matches history.
    let answered = 2;
    let original = before.get(answered).ok_or("journal has no draft answer")?.clone();
    let text_record = String::from_utf8(original).map_err(|e| format!("answer record: {e}"))?;
    ensure!(text_record.contains("draft about cats"), "record {answered} is not the draft answer");
    store.overwrite(
        answered,
        text_record.replace("draft about cats", "draft about dogs").into_bytes(),
    );
    let tampered = records(&store)?;
    match DurableRun::recover(&p, store.clone(), &replay_bindings()) {
        Err(JournalError::Divergence { recorded, replayed, .. }) => {
            ensure!(
                recorded.contains(&approval.correlation.input.to_string()),
                "divergence names {recorded}, not the recorded wait"
            );
            ensure!(replayed.contains("Approval.Wait"), "divergence replayed {replayed}");
        }
        Err(e) => return Err(format!("changed argument: unexpected refusal {e}")),
        Ok((_, s)) => return Err(format!("changed argument replayed to {s:?}")),
    }
    ensure!(records(&store)? == tampered, "the diverging replay appended to the journal");
    Ok("changed source: version mismatch; changed Approval.Wait argument: divergence; \
        nothing dispatched or appended"
        .to_owned())
}

fn replay_d5(text: &str) -> Check {
    let model_error = HostValue::error("ModelError", vec![HostValue::string("x")]);
    let nested = HostValue::ok(HostValue::err(model_error.clone()));
    let bytes = codec::encode_value(&nested).map_err(|e| format!("encode: {e}"))?;
    let back = codec::decode_value(&bytes).map_err(|e| format!("decode: {e}"))?;
    ensure!(back == nested, "round-trip gave {back:?}, expected {nested:?}");

    let p = load("durability/replay.telos", text)?;
    let store = MemoryStore::new();
    let (mut live, draft) = start_replay(&p, store.clone(), "d5")?;
    let failed = HostValue::err(model_error);
    let out = j("answer draft", live.answer(&draft.correlation, &failed))?;
    ensure!(out == Status::Finished(Outcome::Done(failed.clone())), "run ended {out:?}");
    drop(live);
    let (_, recovered) = j("recover", DurableRun::recover(&p, store.clone(), &replay_bindings()))?;
    ensure!(recovered == out, "recovered {recovered:?}");
    let (_, verified) = j("verify", DurableRun::verify(&p, store, &replay_bindings()))?;
    ensure!(verified == out, "verified {verified:?}");
    Ok("Ok(Err(ModelError(\"x\"))) round-trips; Err(ModelError(\"x\")) recovers and verifies"
        .to_owned())
}

fn command_in_doubt(text: &str) -> Check {
    let p = load("durability/replay.telos", text)?;
    let mut evidence = Vec::new();
    for dispatched in [false, true] {
        let store = MemoryStore::new();
        let run = if dispatched { "cmd-sent" } else { "cmd-held" };
        let (mut live, draft) = start_replay(&p, store.clone(), run)?;
        let approval = waiting(
            "answer draft",
            j("answer draft", live.answer(&draft.correlation, &replay_answer("Model", "Draft")?))?,
        )?;
        let publish = waiting(
            "approve",
            j("approve", live.answer(&approval.correlation, &HostValue::Bool(true)))?,
        )?;
        ensure!(op_name(&publish) == "Reports.Publish", "third request {}", op_name(&publish));
        if dispatched {
            ensure!(
                j("dispatch", live.begin_dispatch(&publish.correlation))? == 1,
                "first attempt"
            );
        }
        drop(live); // lost before the provider's outcome was committed

        let before = len(&store);
        let (mut again, status) =
            j("recover", DurableRun::recover(&p, store.clone(), &replay_bindings()))?;
        let pending = waiting("recover", status)?;
        ensure!(len(&store) == before, "recovery appended {} records", len(&store) - before);
        ensure!(
            pending.correlation == publish.correlation,
            "recovered {} under {}, issued under {}",
            op_name(&pending),
            pending.correlation,
            publish.correlation
        );
        ensure!(pending.recovered, "the pending command is not marked recovered");
        ensure!(
            pending.binding.class == OperationClass::Command,
            "class {:?}",
            pending.binding.class
        );
        ensure!(!pending.binding.class.redeliverable(), "a command is marked redeliverable");
        let expected = if dispatched { Delivery::MaybeDelivered(1) } else { Delivery::NotStarted };
        ensure!(
            pending.delivery == expected,
            "delivery {:?}, expected {expected:?}",
            pending.delivery
        );
        // The host reconciles by op_id and redelivers under the same key.
        let attempt = j("redispatch", again.begin_dispatch(&pending.correlation))?;
        ensure!(attempt == if dispatched { 2 } else { 1 }, "attempt {attempt}");
        let value = replay_answer("Reports", "Publish")?;
        let done = j("answer publish", again.answer(&pending.correlation, &value))?;
        ensure!(done == Status::Finished(published()), "run ended {done:?}");
        // A late duplicate outcome (e.g. the lost worker's provider reply) is refused.
        match again.answer(&pending.correlation, &value) {
            Err(JournalError::Stale(_)) => {}
            other => return Err(format!("a duplicate outcome was not refused: {other:?}")),
        }
        evidence.push(format!("{} {:?}", pending.correlation.op, expected));
    }
    Ok(format!("recovered Reports.Publish: {}", evidence.join("; ")))
}

// ------------------------------------------------------- durability/worker-loss

fn log_bindings() -> [Binding; 1] {
    [Binding::new("Log", "log-v1", OperationClass::Command)]
}

fn label(op: &PendingOperation) -> String {
    match op.args.as_slice() {
        [HostValue::String(s)] => s.clone(),
        other => format!("{other:?}"),
    }
}

fn worker_loss(text: &str, complete: bool) -> Check {
    let p = load("durability/worker-loss.telos", text)?;
    let store = MemoryStore::new();
    let (mut live, status) = j(
        "start",
        DurableRun::start(&p, store.clone(), run_id("wl")?, "main", &[], &log_bindings()),
    )?;
    let mut op = waiting("start", status)?;
    let mut seen = Vec::new();
    while label(&op) != "use" {
        seen.push(label(&op));
        ensure!(seen.len() < 8, "no Log.Ev(\"use\") request after {seen:?}");
        j("dispatch", live.begin_dispatch(&op.correlation))?;
        op = waiting("answer", j("answer", live.answer(&op.correlation, &HostValue::Unit))?)?;
    }
    seen.push(label(&op));
    ensure!(seen == ["acq", "use"], "requests before the loss {seen:?}");
    let use_op = op;
    let committed = len(&store);
    drop(live); // the worker is lost while the body is suspended in the resource scope

    // Requests are committed before they are exposed, so a release by the lost worker
    // would be a record after the loss.
    ensure!(
        len(&store) == committed,
        "the lost worker committed {} records after the loss",
        len(&store) - committed
    );
    let (mut again, status) =
        j("recover", DurableRun::recover(&p, store.clone(), &log_bindings()))?;
    let pending = waiting("recover", status)?;
    ensure!(
        pending.recovered && pending.correlation == use_op.correlation,
        "recovered {} {}, lost at {}",
        label(&pending),
        pending.correlation,
        use_op.correlation
    );
    if !complete {
        return Ok(format!(
            "no release by the lost worker; Log.Ev(\"use\") {} recovered",
            use_op.correlation.op
        ));
    }
    let (ops, out) = drive(&mut again, pending, |_| Ok(HostValue::Unit))?;
    let after: Vec<String> = ops.iter().map(label).collect();
    ensure!(after == ["use", "rel"], "after recovery the run asked {after:?}");
    ensure!(matches!(out, Outcome::Done(_)), "run ended {out:?}");
    let releases = after.iter().filter(|l| *l == "rel").count();
    ensure!(releases == 1, "{releases} releases");
    Ok("the recovering worker completed the run and released once".to_owned())
}

// --------------------------------------------- durability/collection-independence

fn collection_baseline(text: &str) -> Check {
    let p = load("durability/collection-independence.telos", text)?;
    let (plain, value) = in_memory(&p, "main", &[], &["Log"], |_, _| Ok(HostValue::Unit))?;
    let expected = ["Log.Ev[String(\"a\")]", "Log.Ev[String(\"b\")]", "Log.Ev[String(\"c\")]"];
    ensure!(plain == expected, "in-memory requests {plain:?}");
    ensure!(value == HostValue::int(3), "in-memory result {value:?}");
    let mut traces = Vec::new();
    for _ in 0..2 {
        let store = MemoryStore::new();
        let (mut live, status) = j(
            "start",
            DurableRun::start(&p, store.clone(), run_id("c")?, "main", &[], &log_bindings()),
        )?;
        let (ops, out) = drive(&mut live, waiting("start", status)?, |_| Ok(HostValue::Unit))?;
        ensure!(out == Outcome::Done(HostValue::int(3)), "journaled result {out:?}");
        let (_, verified) = j("verify", DurableRun::verify(&p, store, &log_bindings()))?;
        ensure!(verified == Status::Finished(out), "verification gave {verified:?}");
        traces.push(ops.iter().map(line).collect::<Vec<_>>());
    }
    ensure!(traces[0] == traces[1], "journaled traces differ");
    let journaled: Vec<String> =
        traces[0].iter().map(|l| l.split('|').nth(1).unwrap_or_default().to_owned()).collect();
    ensure!(journaled == plain, "journaled requests {journaled:?}, in memory {plain:?}");
    Ok("a, b, c then 3 in memory, in two journals and on verification".to_owned())
}

/// The runtime's limits with collection `policy`.
fn collecting(policy: Collection) -> Limits {
    Limits { collection: policy, ..Limits::default() }
}

/// The requests, the journal's records and the number of collections of a run.
type Journaled = (Vec<String>, Vec<Vec<u8>>, u64);

/// Run `p` journaled under `policy`.
fn journaled_under(p: &DurableProgram, policy: Collection) -> Result<Journaled, String> {
    let p = p.clone().with_limits(collecting(policy));
    let store = MemoryStore::new();
    let (mut live, status) = j(
        "start",
        DurableRun::start(&p, store.clone(), run_id("c")?, "main", &[], &log_bindings()),
    )?;
    let (ops, out) = drive(&mut live, waiting("start", status)?, |_| Ok(HostValue::Unit))?;
    ensure!(out == Outcome::Done(HostValue::int(3)), "{policy:?}: journaled result {out:?}");
    let collections = live.collections();
    let (_, verified) = j("verify", DurableRun::verify(&p, store.clone(), &log_bindings()))?;
    ensure!(verified == Status::Finished(out), "{policy:?}: verification gave {verified:?}");
    Ok((ops.iter().map(line).collect(), records(&store)?, collections))
}

fn forced_collection(text: &str) -> Check {
    let p = load("durability/collection-independence.telos", text)?;
    let unit = |_: &str, _: &str| Ok(HostValue::Unit);
    // In memory: no collection at all, then a collection at every safe point.
    let (none, none_value, none_gcs) =
        in_memory_with(&p, collecting(Collection::Never), "main", &[], &["Log"], unit)?;
    let (forced, forced_value, forced_gcs) =
        in_memory_with(&p, collecting(Collection::EverySafePoint), "main", &[], &["Log"], unit)?;
    ensure!(none_gcs == 0, "Collection::Never collected {none_gcs} times");
    // At least one per suspension (three) plus one per step between them.
    ensure!(forced_gcs > 3, "Collection::EverySafePoint collected only {forced_gcs} times");
    ensure!(forced == none, "in memory, forced collection asked {forced:?}, none {none:?}");
    ensure!(forced_value == none_value, "results {forced_value:?} and {none_value:?}");
    ensure!(none_value == HostValue::int(3), "result {none_value:?}");
    // Journaled: the same requests, op_ids, digests and journal bytes.
    let (none_ops, none_records, none_jgcs) = journaled_under(&p, Collection::Never)?;
    let (forced_ops, forced_records, forced_jgcs) =
        journaled_under(&p, Collection::EverySafePoint)?;
    ensure!(none_jgcs == 0, "journaled Collection::Never collected {none_jgcs} times");
    ensure!(forced_jgcs > 3, "journaled forced run collected only {forced_jgcs} times");
    ensure!(forced_ops == none_ops, "journaled requests {forced_ops:?} vs {none_ops:?}");
    ensure!(forced_records == none_records, "the journals differ");
    // A worker that never collected is lost at the second request; a recovering worker
    // that collects at every safe point replays its journal and finishes it.
    let never = p.clone().with_limits(collecting(Collection::Never));
    let store = MemoryStore::new();
    let (mut live, status) = j(
        "start",
        DurableRun::start(&never, store.clone(), run_id("c")?, "main", &[], &log_bindings()),
    )?;
    let first = waiting("start", status)?;
    let second =
        waiting("answer", j("answer", live.answer(&first.correlation, &HostValue::Unit))?)?;
    drop(live);
    let forced_p = p.clone().with_limits(collecting(Collection::EverySafePoint));
    let (mut back, status) =
        j("recover", DurableRun::recover(&forced_p, store.clone(), &log_bindings()))?;
    let again = waiting("recover", status)?;
    ensure!(again.correlation == second.correlation, "recovery asked {}", line(&again));
    let (rest, out) = drive(&mut back, again, |_| Ok(HostValue::Unit))?;
    ensure!(out == Outcome::Done(HostValue::int(3)), "recovered result {out:?}");
    ensure!(back.collections() > 0, "the recovering worker never collected");
    let mut mixed = vec![line(&first)];
    mixed.extend(rest.iter().map(line));
    ensure!(mixed == none_ops, "recovered requests {mixed:?} vs {none_ops:?}");
    ensure!(records(&store)? == none_records, "the recovered journal differs");
    Ok(format!(
        "a, b, c then 3 with 0 and {forced_gcs} collections in memory, 0 and {forced_jgcs} \
         journaled (identical journals), and across a lost never-collecting worker recovered \
         by a forced-collecting one"
    ))
}

// ------------------------------------------------------------------------ cleanup

/// A `Log.Ev` label of an in-memory request.
fn ev(s: &telos::Suspension) -> String {
    match s.request.args.as_slice() {
        [HostValue::String(l)] if s.request.effect == "Log" && s.request.op == "Ev" => l.clone(),
        other => format!("{}.{}{other:?}", s.request.effect, s.request.op),
    }
}

/// Start `main` of a cleanup program in memory with `Log` granted.
fn start_log(p: &DurableProgram) -> Result<(telos::Execution, telos::State), String> {
    let mut exec = p.program().start("main", &[], &["Log"]).map_err(|e| format!("start: {e}"))?;
    let state = exec.run().map_err(|e| format!("run: {e}"))?;
    Ok((exec, state))
}

/// Answer `Log.Ev` with unit until the request labelled `until`; the labels before it.
fn log_until(
    exec: &mut telos::Execution,
    mut state: telos::State,
    until: &str,
) -> Result<(Vec<String>, telos::Suspension), String> {
    let mut seen = Vec::new();
    loop {
        let telos::State::Suspended(s) = state else {
            return Err(format!("no Log.Ev({until:?}) after {seen:?}; ended {state:?}"));
        };
        if ev(&s) == until {
            return Ok((seen, s));
        }
        seen.push(ev(&s));
        state = exec.resume(s.token, &HostValue::Unit).map_err(|e| format!("resume: {e}"))?;
    }
}

fn release_after_cancel(text: &str) -> Check {
    let p = load("cleanup/cancel-while-suspended.telos", text)?;
    let (mut exec, state) = start_log(&p)?;
    let (before, use_req) = log_until(&mut exec, state, "use")?;
    ensure!(before == ["acq"], "requests before use {before:?}");
    let state = exec.cancel(use_req.token).map_err(|e| format!("cancel: {e}"))?;
    let telos::State::Suspended(rel) = state else {
        return Err(format!("no request after the cancel; ended {state:?}"));
    };
    ensure!(ev(&rel) == "rel", "cleanup asked {}", ev(&rel));
    ensure!(rel.token != use_req.token, "the release reused the cancelled token");
    let reuse = exec.resume(use_req.token, &HostValue::Unit);
    ensure!(reuse.is_err(), "resuming the cancelled token succeeded");
    let state = exec.resume(rel.token, &HostValue::Unit).map_err(|e| format!("release: {e}"))?;
    ensure!(matches!(state, telos::State::Cancelled), "after the release the run is {state:?}");
    let reuse = exec.cancel(use_req.token);
    ensure!(reuse.is_err(), "cancelling the cancelled token again succeeded");
    Ok("acq, use, cancel, then Log.Ev(\"rel\") once under a new token; ended cancelled; \
        resuming or re-cancelling the old token fails"
        .to_owned())
}

/// Drive a journaled `main` of a cleanup program to the request labelled `until`.
fn journaled_until(
    p: &DurableProgram,
    store: &MemoryStore,
    run: &str,
    until: &str,
) -> Result<(DurableRun<MemoryStore>, PendingOperation, Vec<String>), String> {
    let (mut live, status) = j(
        "start",
        DurableRun::start(p, store.clone(), run_id(run)?, "main", &[], &log_bindings()),
    )?;
    let mut op = waiting("start", status)?;
    let mut seen = Vec::new();
    while label(&op) != until {
        seen.push(label(&op));
        ensure!(seen.len() < 8, "no Log.Ev({until:?}) after {seen:?}");
        op = waiting("answer", j("answer", live.answer(&op.correlation, &HostValue::Unit))?)?;
    }
    Ok((live, op, seen))
}

fn cancel_journaled(text: &str) -> Check {
    let p = load("cleanup/cancel-while-suspended.telos", text)?;
    let store = MemoryStore::new();
    let (mut live, use_op, before) = journaled_until(&p, &store, "cs", "use")?;
    ensure!(before == ["acq"], "requests before use {before:?}");
    let committed = len(&store);
    let rel = waiting("cancel", j("cancel", live.cancel(&use_op.correlation))?)?;
    ensure!(label(&rel) == "rel", "cleanup asked {}", label(&rel));
    // The cancellation record, then the release's request.
    ensure!(
        len(&store) == committed + 2,
        "{} records for cancel + release",
        len(&store) - committed
    );
    j("dispatch", live.begin_dispatch(&rel.correlation))?;
    drop(live); // lost while the release waits
    let (mut again, status) =
        j("recover", DurableRun::recover(&p, store.clone(), &log_bindings()))?;
    let pending = waiting("recover", status)?;
    ensure!(
        pending.recovered && pending.correlation == rel.correlation,
        "recovered {} {}, lost at {}",
        label(&pending),
        pending.correlation,
        rel.correlation
    );
    ensure!(
        matches!(pending.delivery, Delivery::MaybeDelivered(_)),
        "the release recovered as {:?}",
        pending.delivery
    );
    let out = j("answer", again.answer(&pending.correlation, &HostValue::Unit))?;
    ensure!(out == Status::Finished(Outcome::Cancelled), "the run ended {out:?}");
    let (_, verified) = j("verify", DurableRun::verify(&p, store, &log_bindings()))?;
    ensure!(verified == out, "verification gave {verified:?}");
    Ok(format!(
        "cancel committed, then Log.Ev(\"rel\") {}; recovered after loss as maybe-delivered; \
         ended cancelled and verified",
        rel.correlation.op
    ))
}

fn masked_release(text: &str) -> Check {
    let p = load("cleanup/masked-release.telos", text)?;
    // In memory.
    let (mut exec, state) = start_log(&p)?;
    let (before, rel) = log_until(&mut exec, state, "rel")?;
    ensure!(before == ["acq", "use"], "requests before the release {before:?}");
    let state = exec.cancel(rel.token).map_err(|e| format!("cancel: {e}"))?;
    let telos::State::Suspended(still) = state else {
        return Err(format!("the cancel did not wait for the release: {state:?}"));
    };
    ensure!(still.token == rel.token, "the masked release request changed token");
    let state = exec.resume(rel.token, &HostValue::Unit).map_err(|e| format!("release: {e}"))?;
    ensure!(matches!(state, telos::State::Cancelled), "after the release the run is {state:?}");
    // Journaled, then verified.
    let store = MemoryStore::new();
    let (mut live, rel_op, before) = journaled_until(&p, &store, "mr", "rel")?;
    ensure!(before == ["acq", "use"], "journaled requests before the release {before:?}");
    let status = j("cancel", live.cancel(&rel_op.correlation))?;
    let still = waiting("cancel", status)?;
    ensure!(still.correlation == rel_op.correlation, "the cancel moved on to {}", label(&still));
    let out = j("answer", live.answer(&rel_op.correlation, &HostValue::Unit))?;
    ensure!(out == Status::Finished(Outcome::Cancelled), "journaled run ended {out:?}");
    let (_, verified) = j("verify", DurableRun::verify(&p, store.clone(), &log_bindings()))?;
    ensure!(verified == out, "verification gave {verified:?}");
    Ok("in memory and journaled: the cancel left Log.Ev(\"rel\") pending, the release ran \
        once, then the run ended cancelled (verified)"
        .to_owned())
}

fn secondary_cause(text: &str) -> Check {
    let p = load("cleanup/release-failure.telos", text)?;
    let (mut exec, state) = start_log(&p)?;
    let telos::State::Suspended(acq) = state else {
        return Err(format!("expected Log.Ev(\"acq\"), got {state:?}"));
    };
    ensure!(ev(&acq) == "acq", "first request {}", ev(&acq));
    let primary = match exec.resume(acq.token, &HostValue::Unit) {
        Ok(telos::State::Done(v)) => format!("{v:?}"),
        Ok(other) => return Err(format!("main ended {other:?}")),
        Err(e) => return Err(format!("main failed outside its result: {e}")),
    };
    ensure!(primary.contains("First"), "primary outcome {primary}");
    ensure!(!primary.contains("Second"), "the release failure leaked into the primary: {primary}");
    let causes: Vec<String> = exec.secondary_causes().iter().map(|v| format!("{v:?}")).collect();
    ensure!(causes.len() == 1 && causes[0].contains("Second"), "secondary causes {causes:?}");
    Ok(format!("primary {primary}; secondary causes {causes:?}"))
}

fn recover_cancels(text: &str) -> Check {
    let p = load("durability/worker-loss.telos", text)?;
    let store = MemoryStore::new();
    let (live, use_op, before) = journaled_until(&p, &store, "wl", "use")?;
    ensure!(before == ["acq"], "requests before the loss {before:?}");
    drop(live); // lost while the body is suspended in the resource scope
    let (mut again, status) =
        j("recover", DurableRun::recover(&p, store.clone(), &log_bindings()))?;
    let pending = waiting("recover", status)?;
    ensure!(pending.correlation == use_op.correlation, "recovered at {}", label(&pending));
    let rel = waiting("cancel", j("cancel", again.cancel(&pending.correlation))?)?;
    ensure!(label(&rel) == "rel", "cleanup after the cancel asked {}", label(&rel));
    let out = j("answer", again.answer(&rel.correlation, &HostValue::Unit))?;
    ensure!(out == Status::Finished(Outcome::Cancelled), "the run ended {out:?}");
    let (_, verified) = j("verify", DurableRun::verify(&p, store, &log_bindings()))?;
    ensure!(verified == out, "verification gave {verified:?}");
    Ok(format!(
        "recovered at Log.Ev(\"use\"), cancelled; Log.Ev(\"rel\") {} once after the cancel; \
         ended cancelled and verified",
        rel.correlation.op
    ))
}

// ------------------------------------------------------------ control/recursion-limit

/// A lowered frame limit, so the limit is reached quickly.
fn low_frames() -> Limits {
    Limits { max_frames: 10_000, ..Limits::default() }
}

/// The code of the defect `main` of `p` ends with under `limits`.
fn limit_of(p: &DurableProgram, limits: Limits) -> Check {
    let program = p.program();
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut exec = program.start_with("main", &[], &[], limits)?;
        exec.run()
    }));
    match run {
        Err(_) => Err("main panicked".to_owned()),
        Ok(Ok(state)) => Err(format!("main ended {state:?}, not with a limit")),
        Ok(Err(telos::CallError::Failed(d))) => Ok(d.code.to_string()),
        Ok(Err(e)) => Err(format!("main ended with a non-defect error: {e}")),
    }
}

fn limit_outcome(text: &str) -> Check {
    let p = load("control/recursion-limit.telos", text)?;
    let lowered = limit_of(&p, low_frames())?;
    ensure!(lowered == "frame-limit", "lowered limit ended with {lowered}");
    let default = limit_of(&p, Limits::default())?;
    ensure!(
        default == "frame-limit" || default == "heap-limit",
        "default limits ended with {default}"
    );
    Ok(format!("lowered frame limit: {lowered}; default limits: {default}"))
}

fn limit_releases(text: &str) -> Check {
    let p = load("control/recursion-limit.telos", text)?;
    // In memory.
    let mut exec = p
        .program()
        .start_with("guarded", &[], &["Log"], low_frames())
        .map_err(|e| format!("start: {e}"))?;
    let mut seen = Vec::new();
    let mut state = exec.run();
    let ended = loop {
        match state {
            Ok(telos::State::Suspended(s)) => {
                seen.push(ev(&s));
                ensure!(seen.len() < 4, "requests {seen:?}");
                state = exec.resume(s.token, &HostValue::Unit);
            }
            Ok(other) => return Err(format!("guarded ended {other:?} after {seen:?}")),
            Err(telos::CallError::Failed(d)) => break d.code.to_string(),
            Err(e) => return Err(format!("guarded ended with {e} after {seen:?}")),
        }
    };
    ensure!(seen == ["acq", "rel"], "in-memory requests {seen:?}");
    ensure!(ended == "frame-limit", "in memory ended with {ended}");
    // Journaled, then verified.
    let p = p.with_limits(low_frames());
    let store = MemoryStore::new();
    let (mut live, status) = j(
        "start",
        DurableRun::start(&p, store.clone(), run_id("rl")?, "guarded", &[], &log_bindings()),
    )?;
    let mut status = status;
    let mut journaled = Vec::new();
    let out = loop {
        match status {
            Status::Waiting(op) => {
                journaled.push(label(&op));
                ensure!(journaled.len() < 4, "journaled requests {journaled:?}");
                status = j("answer", live.answer(&op.correlation, &HostValue::Unit))?;
            }
            Status::Finished(o) => break o,
        }
    };
    ensure!(journaled == ["acq", "rel"], "journaled requests {journaled:?}");
    ensure!(
        matches!(&out, Outcome::Failed { code, .. } if code == "frame-limit"),
        "journaled run ended {out:?}"
    );
    let (_, verified) = j("verify", DurableRun::verify(&p, store, &log_bindings()))?;
    ensure!(verified == Status::Finished(out.clone()), "verification gave {verified:?}");
    Ok(format!(
        "in memory and journaled: Log.Ev(\"acq\"), Log.Ev(\"rel\") once, then {out:?} (verified)"
    ))
}

// ------------------------------------------------------------- cleanup/file-open

const LOG_FILE: &str = "dashboard.log";

/// A granted directory, holding `dashboard.log` (empty) when `with_log`.
fn file_root(with_log: bool) -> Result<TempDir, String> {
    let dir = TempDir::new("file-open").map_err(|e| format!("temp dir: {e}"))?;
    if with_log {
        std::fs::write(dir.path().join(LOG_FILE), "").map_err(|e| format!("create: {e}"))?;
    }
    Ok(dir)
}

/// Run `main` of `p` in memory against `files`, cancelling at the first request
/// `cancel_at` accepts. The requests come from `files.log`; the end state is returned.
fn run_files(
    p: &DurableProgram,
    files: &mut NativeFiles,
    cancel_at: impl Fn(&telos::Request) -> bool,
) -> Result<telos::State, String> {
    let mut exec = p.program().start("main", &[], &["File"]).map_err(|e| format!("start: {e}"))?;
    let mut state = exec.run().map_err(|e| format!("run: {e}"))?;
    let mut cancelled = false;
    for _ in 0..16 {
        let telos::State::Suspended(s) = state else { return Ok(state) };
        if !cancelled && cancel_at(&s.request) {
            cancelled = true;
            files.log.push(format!("<cancel at {}>", s.request.op));
            state = exec.cancel(s.token).map_err(|e| format!("cancel: {e}"))?;
            continue;
        }
        let answer = files.answer(&s.request)?;
        state = exec.resume(s.token, &answer).map_err(|e| format!("resume: {e}"))?;
    }
    Err(format!("no end after {:?}", files.log))
}

fn read(dir: &TempDir, name: &str) -> Result<String, String> {
    std::fs::read_to_string(dir.path().join(name)).map_err(|e| format!("read {name}: {e}"))
}

fn file_writes(text: &str) -> Check {
    let p = load("cleanup/file-open.telos", text)?;
    let dir = file_root(true)?;
    let mut files = NativeFiles::new(dir.path());
    let state = run_files(&p, &mut files, |_| false)?;
    let expected =
        ["Open(\"dashboard.log\")", "Write(1, \"one\")", "Write(1, \"two\")", "Close(1)"];
    ensure!(files.log == expected, "requests {:?}", files.log);
    ensure!(format!("{state:?}").contains("Ok"), "main ended {state:?}");
    ensure!(files.open_handles().is_empty(), "left open: {:?}", files.open_handles());
    let content = read(&dir, LOG_FILE)?;
    ensure!(content == "onetwo", "dashboard.log holds {content:?}");
    Ok(format!("requests {}; file holds {content:?}; main ended {state:?}", files.log.join(", ")))
}

fn file_open_fails(text: &str) -> Check {
    let p = load("cleanup/file-open.telos", text)?;
    let dir = file_root(false)?;
    let mut files = NativeFiles::new(dir.path());
    let state = run_files(&p, &mut files, |_| false)?;
    ensure!(files.log == ["Open(\"dashboard.log\")"], "requests {:?}", files.log);
    let ended = format!("{state:?}");
    ensure!(
        ended.contains("Err") && ended.contains("FileNotFound"),
        "main ended {ended}, not Err(FileNotFound)"
    );
    ensure!(!dir.path().join(LOG_FILE).exists(), "opening created the file");
    Ok(format!("only Open asked; main ended {ended}"))
}

fn file_outside_grant(text: &str) -> Check {
    let outer = file_root(false)?;
    let granted = outer.path().join("granted");
    std::fs::create_dir(&granted).map_err(|e| format!("mkdir: {e}"))?;
    std::fs::write(outer.path().join(LOG_FILE), "outside").map_err(|e| format!("write: {e}"))?;
    let absolute = outer.path().join(LOG_FILE).display().to_string();
    let mut seen = Vec::new();
    for path in ["../dashboard.log".to_owned(), absolute] {
        let quoted = format!("\"{}\"", path.replace('\\', "\\\\"));
        let p = load("cleanup/file-open.telos", &text.replace("\"dashboard.log\"", &quoted))?;
        let mut files = NativeFiles::new(&granted);
        let state = run_files(&p, &mut files, |_| false)?;
        ensure!(files.log.len() == 1, "{path}: requests {:?}", files.log);
        let ended = format!("{state:?}");
        ensure!(ended.contains("PermissionDenied"), "{path}: main ended {ended}");
        seen.push(format!("{path}: {ended}"));
    }
    let content = read(&outer, LOG_FILE)?;
    ensure!(content == "outside", "the file outside the grant changed: {content:?}");
    Ok(seen.join("; "))
}

fn file_cancel_closes(text: &str) -> Check {
    let p = load("cleanup/file-open.telos", text)?;
    let dir = file_root(true)?;
    let mut files = NativeFiles::new(dir.path());
    let state = run_files(&p, &mut files, |r| r.op == "Write")?;
    let expected = ["Open(\"dashboard.log\")", "<cancel at Write>", "Close(1)"];
    ensure!(files.log == expected, "requests {:?}", files.log);
    ensure!(state == telos::State::Cancelled, "run ended {state:?}");
    ensure!(files.open_handles().is_empty(), "left open: {:?}", files.open_handles());
    let content = read(&dir, LOG_FILE)?;
    ensure!(content.is_empty(), "the cancelled write happened: {content:?}");
    Ok(format!("requests {}; run cancelled; no handle open", files.log.join(", ")))
}

fn file_journaled(text: &str) -> Check {
    let p = load("cleanup/file-open.telos", text)?;
    let memory_dir = file_root(true)?;
    let mut memory = NativeFiles::new(memory_dir.path());
    let in_memory = run_files(&p, &mut memory, |_| false)?;
    let dir = file_root(true)?;
    let mut files = NativeFiles::new(dir.path());
    let store = MemoryStore::new();
    let bindings = [Binding::new("File", "native-files-v1", OperationClass::Command)];
    let (mut live, mut status) =
        j("start", DurableRun::start(&p, store.clone(), run_id("fo")?, "main", &[], &bindings))?;
    let out = loop {
        match status {
            Status::Waiting(op) => {
                ensure!(files.log.len() < 8, "journaled requests {:?}", files.log);
                let request = telos::Request {
                    effect: op.effect.clone(),
                    op: op.operation.clone(),
                    args: op.args.clone(),
                };
                let answer = files.answer(&request)?;
                status = j("answer", live.answer(&op.correlation, &answer))?;
            }
            Status::Finished(o) => break o,
        }
    };
    ensure!(files.log == memory.log, "journaled {:?} vs in memory {:?}", files.log, memory.log);
    ensure!(files.open_handles().is_empty(), "left open: {:?}", files.open_handles());
    let telos::State::Done(value) = in_memory else {
        return Err(format!("in memory ended {in_memory:?}"));
    };
    ensure!(out == Outcome::Done(value.clone()), "journaled {out:?} vs in memory {value:?}");
    let before = read(&dir, LOG_FILE)?;
    let (_, verified) = j("verify", DurableRun::verify(&p, store, &bindings))?;
    ensure!(verified == Status::Finished(out.clone()), "verification gave {verified:?}");
    let after = read(&dir, LOG_FILE)?;
    ensure!(before == "onetwo" && after == before, "file {before:?} then {after:?}");
    Ok(format!(
        "journaled = in memory ({} requests, {out:?}); verified; file unchanged",
        files.log.len()
    ))
}

// ------------------------------------------------------------ concurrency

/// `task Effect.Op(label)` of each outstanding request.
fn outstanding(exec: &telos::Execution) -> Vec<String> {
    exec.outstanding().iter().map(|o| format!("{} {}", o.task, ev(&o.suspension))).collect()
}

fn fork_order(text: &str) -> Check {
    let p = load("concurrency/scheduling-order.telos", text)?;
    let (exec, state) = start_log(&p)?;
    ensure!(matches!(state, telos::State::Suspended(_)), "ended {state:?}");
    let seen = outstanding(&exec);
    ensure!(seen == ["0.0 a", "0.1 b"], "outstanding {seen:?}");
    let o = exec.outstanding();
    ensure!(o[0].suspension.token != o[1].suspension.token, "the requests share a token");
    Ok("Log.Ev(\"a\") from 0.0 and Log.Ev(\"b\") from 0.1 outstanding at once, distinct tokens"
        .to_owned())
}

fn any_answer_order(text: &str) -> Check {
    let p = load("concurrency/scheduling-order.telos", text)?;
    for reverse in [false, true] {
        let (mut exec, _) = start_log(&p)?;
        let mut tokens: Vec<telos::Token> =
            exec.outstanding().iter().map(|o| o.suspension.token).collect();
        ensure!(tokens.len() == 2, "{} outstanding requests", tokens.len());
        if reverse {
            tokens.reverse();
        }
        for t in tokens {
            exec.complete(t, &HostValue::Unit).map_err(|e| format!("complete: {e}"))?;
        }
        let state = exec.run().map_err(|e| format!("run: {e}"))?;
        let telos::State::Done(v) = state else {
            return Err(format!("reverse={reverse}: ended {state:?}"));
        };
        let want = HostValue::Tuple(vec![HostValue::Unit, HostValue::Unit]);
        ensure!(v == want, "reverse={reverse}: returned {v:?}");
    }
    Ok("answered in fork order and in reverse order: both ((), ())".to_owned())
}

fn selective_waiting(text: &str, receive_wins: bool) -> Check {
    let p = load("concurrency/selective-waiting.telos", text)?;
    let mut exec = p.program().start("main", &[], &["Wait"]).map_err(|e| format!("start: {e}"))?;
    let state = exec.run().map_err(|e| format!("run: {e}"))?;
    ensure!(matches!(state, telos::State::Suspended(_)), "ended {state:?}");
    let o = exec.outstanding();
    let seen: Vec<String> = o.iter().map(|o| format!("{} {}", o.task, ev(&o.suspension))).collect();
    ensure!(
        seen == ["0 Wait.Receive[String(\"inbox\")]", "0 Wait.Sleep[Int(Int(Small(5)))]"],
        "outstanding {seen:?}"
    );
    let (win, lose) = if receive_wins { (&o[0], &o[1]) } else { (&o[1], &o[0]) };
    let answer = if receive_wins { HostValue::String("hi".into()) } else { HostValue::Unit };
    exec.complete(win.suspension.token, &answer).map_err(|e| format!("complete: {e}"))?;
    let withdrawn: Vec<telos::Token> =
        exec.take_withdrawn().iter().map(|w| w.suspension.token).collect();
    ensure!(withdrawn == [lose.suspension.token], "withdrawn {withdrawn:?}");
    let late = if receive_wins { HostValue::Unit } else { HostValue::String("kept".into()) };
    ensure!(exec.complete(lose.suspension.token, &late).is_err(), "the loser's answer was taken");
    let state = exec.run().map_err(|e| format!("run: {e}"))?;
    let telos::State::Done(v) = state else { return Err(format!("ended {state:?}")) };
    let shown = format!("{v:?}");
    let want = if receive_wins { "Received" } else { "TimedOut" };
    ensure!(shown.contains(want), "returned {shown}");
    Ok(if receive_wins {
        "receive and timer outstanding from 0 in list order; the receive won with \"hi\"; the \
         timer was withdrawn and its late answer refused"
    } else {
        "the timer won: TimedOut; the receive was withdrawn and refused, consuming nothing"
    }
    .to_owned())
}

fn ready_together(text: &str) -> Check {
    let p = load("concurrency/selective-waiting.telos", text)?;
    let mut exec = p.program().start("main", &[], &["Wait"]).map_err(|e| format!("start: {e}"))?;
    exec.run().map_err(|e| format!("run: {e}"))?;
    let o = exec.outstanding();
    ensure!(o.len() == 2, "{} outstanding requests", o.len());
    let (receive, timer) = (o[0].suspension.token, o[1].suspension.token);
    let delivered = exec
        .complete_together(&[(timer, HostValue::Unit), (receive, HostValue::String("hi".into()))])
        .map_err(|e| format!("complete_together: {e}"))?;
    ensure!(delivered == [receive], "delivered {delivered:?}");
    let withdrawn: Vec<telos::Token> =
        exec.take_withdrawn().iter().map(|w| w.suspension.token).collect();
    ensure!(withdrawn == [timer], "withdrawn {withdrawn:?}");
    ensure!(exec.complete(timer, &HostValue::Unit).is_err(), "the timer's answer was taken");
    let state = exec.run().map_err(|e| format!("run: {e}"))?;
    let telos::State::Done(v) = state else { return Err(format!("ended {state:?}")) };
    ensure!(format!("{v:?}").contains("Received"), "returned {v:?}");
    Ok("timer and message delivered together: the receive (first in list order) won; the \
        timer was withdrawn and refused"
        .to_owned())
}

fn runtime_cancel(text: &str) -> Check {
    let p = load("concurrency/fail-fast.telos", text)?;
    let (mut exec, state) = start_log(&p)?;
    let withdrawn = exec.take_withdrawn();
    let seen: Vec<String> =
        withdrawn.iter().map(|o| format!("{} {}", o.task, ev(&o.suspension))).collect();
    ensure!(seen == ["0.0 b"], "withdrawn {seen:?}");
    let telos::State::Done(v) = state else { return Err(format!("ended {state:?}")) };
    let shown = format!("{v:?}");
    ensure!(shown.contains("Err") && shown.contains("Boom"), "returned {shown}");
    let reuse = exec.complete(withdrawn[0].suspension.token, &HostValue::Unit);
    ensure!(reuse.is_err(), "answering the withdrawn request succeeded");
    Ok("Log.Ev(\"b\") of 0.0 withdrawn by the runtime; main returned Err(Boom); the \
        withdrawn token is refused"
        .to_owned())
}

/// `task/seq label` of each pending operation of a journaled run.
fn task_ops(ops: &[PendingOperation]) -> Vec<String> {
    ops.iter()
        .map(|o| {
            let l = match o.args.as_slice() {
                [HostValue::String(s)] => s.clone(),
                _ => o.operation.clone(),
            };
            format!("{}/{} {l}", o.correlation.op.task, o.correlation.op.seq)
        })
        .collect()
}

fn scheduling_journaled(text: &str) -> Check {
    let p = load("concurrency/scheduling-order.telos", text)?;
    let both = HostValue::Tuple(vec![HostValue::Unit, HostValue::Unit]);
    let mut journals = Vec::new();
    for reverse in [false, true] {
        let store = MemoryStore::new();
        let (mut live, _) = j(
            "start",
            DurableRun::start(&p, store.clone(), run_id("so")?, "main", &[], &log_bindings()),
        )?;
        let mut ops = live.pending();
        let seen = task_ops(&ops);
        ensure!(seen == ["0.0/0 a", "0.1/0 b"], "pending {seen:?}");
        if reverse {
            ops.reverse();
        }
        let first = ops.remove(0);
        j("answer", live.answer(&first.correlation, &HostValue::Unit))?;
        if reverse {
            // Lose the worker after one answer; recovery replays it without asking.
            let committed = len(&store);
            drop(live);
            let (again, _) = j("recover", DurableRun::recover(&p, store.clone(), &log_bindings()))?;
            ensure!(
                len(&store) == committed,
                "recovery appended {} records",
                len(&store) - committed
            );
            let left = again.pending();
            ensure!(task_ops(&left) == ["0.0/0 a"], "recovered pending {:?}", task_ops(&left));
            ensure!(left.iter().all(|o| o.recovered), "a pending operation was not recovered");
            live = again;
        }
        let dup = live.answer(&first.correlation, &HostValue::Unit);
        ensure!(matches!(dup, Err(JournalError::Stale(_))), "a duplicate answer gave {dup:?}");
        let out = j("answer", live.answer(&ops[0].correlation, &HostValue::Unit))?;
        ensure!(out == Status::Finished(Outcome::Done(both.clone())), "reverse={reverse}: {out:?}");
        let (_, verified) = j("verify", DurableRun::verify(&p, store.clone(), &log_bindings()))?;
        ensure!(verified == out, "verification gave {verified:?}");
        journals.push(records(&store)?);
    }
    ensure!(journals[0] != journals[1], "different answer orders gave the same journal");
    Ok("so/0.0/0 and so/0.1/0 pending at once; ((), ()) in fork order and in reverse order \
        across a lost worker (nothing appended on recovery); duplicates stale; both verify"
        .to_owned())
}

fn fail_fast_journaled(text: &str) -> Check {
    let p = load("concurrency/fail-fast.telos", text)?;
    let store = MemoryStore::new();
    let (mut live, status) = j(
        "start",
        DurableRun::start(&p, store.clone(), run_id("ff")?, "main", &[], &log_bindings()),
    )?;
    let Status::Finished(Outcome::Done(v)) = &status else {
        return Err(format!("the run ended {status:?}"));
    };
    let shown = format!("{v:?}");
    ensure!(shown.contains("Err") && shown.contains("Boom"), "returned {shown}");
    let withdrawn = live.take_withdrawn();
    ensure!(task_ops(&withdrawn) == ["0.0/0 b"], "withdrawn {:?}", task_ops(&withdrawn));
    // Header, b's request, its withdrawal, the outcome.
    ensure!(len(&store) == 4, "{} records", len(&store));
    let late = live.answer(&withdrawn[0].correlation, &HostValue::Unit);
    ensure!(matches!(late, Err(JournalError::Stale(_))), "a late answer gave {late:?}");
    let (_, verified) = j("verify", DurableRun::verify(&p, store, &log_bindings()))?;
    ensure!(verified == status, "verification gave {verified:?}");
    Ok("ff/0.0/0 Log.Ev(\"b\") committed, then its withdrawal, then Err(Boom); a late \
        answer is stale; verified"
        .to_owned())
}

fn selective_journaled(text: &str) -> Check {
    let p = load("concurrency/selective-waiting.telos", text)?;
    let bindings = [Binding::new("Wait", "wait-v1", OperationClass::Wait)];
    let store = MemoryStore::new();
    let (live, _) =
        j("start", DurableRun::start(&p, store.clone(), run_id("sw")?, "main", &[], &bindings))?;
    let seen = task_ops(&live.pending());
    ensure!(seen == ["0/0 inbox", "0/1 Sleep"], "pending {seen:?}");
    let committed = len(&store);
    drop(live);
    let (mut live, _) = j("recover", DurableRun::recover(&p, store.clone(), &bindings))?;
    ensure!(len(&store) == committed, "recovery appended {} records", len(&store) - committed);
    let ops = live.pending();
    ensure!(task_ops(&ops) == seen, "recovered {:?}", task_ops(&ops));
    ensure!(ops.iter().all(|o| o.recovered), "a leaf was not recovered");
    let (receive, timer) = (&ops[0], &ops[1]);
    let out = j(
        "answer together",
        live.answer_together(&[
            (timer.correlation.clone(), HostValue::Unit),
            (receive.correlation.clone(), HostValue::string("hi")),
        ]),
    )?;
    let Status::Finished(Outcome::Done(v)) = &out else {
        return Err(format!("the run ended {out:?}"));
    };
    ensure!(format!("{v:?}").contains("Received"), "returned {v:?}");
    let withdrawn = live.take_withdrawn();
    ensure!(task_ops(&withdrawn) == ["0/1 Sleep"], "withdrawn {:?}", task_ops(&withdrawn));
    // The batch, the timer's withdrawal, the outcome.
    ensure!(len(&store) == committed + 3, "{} records after the batch", len(&store) - committed);
    let late = live.answer(&timer.correlation, &HostValue::Unit);
    ensure!(matches!(late, Err(JournalError::Stale(_))), "the timer's late answer gave {late:?}");
    let (_, verified) = j("verify", DurableRun::verify(&p, store, &bindings))?;
    ensure!(verified == out, "verification gave {verified:?}");
    Ok("both leaves recovered after loss without appending; the batch (timer first) committed \
        with the receive as winner, then the timer's withdrawal; Received(..); verified"
        .to_owned())
}

// ------------------------------------------------------- ownership/heap-counter-aliases

/// `(1, 2, 1)`: two calls through one counter's aliases, one through a fresh counter.
fn counter_result() -> HostValue {
    HostValue::Tuple(vec![HostValue::int(1), HostValue::int(2), HostValue::int(1)])
}

fn heap_discharged(text: &str) -> Check {
    let p = load("ownership/heap-counter-aliases.telos", text)?;
    let program = p.program();
    for entry in ["main", "counter"] {
        let s = program.signature(entry).map_err(|e| format!("signature of {entry}: {e}"))?;
        ensure!(s.requirements.is_empty(), "{entry} advertises {:?}", s.requirements);
    }
    let value = program.call("main", &[]).map_err(|e| format!("call: {e}"))?;
    ensure!(value == counter_result(), "main returned {value:?}");
    let mut exec = program.start("main", &[], &[]).map_err(|e| format!("start: {e}"))?;
    let state = exec.run().map_err(|e| format!("run: {e}"))?;
    ensure!(state == telos::State::Done(counter_result()), "started main ended {state:?}");
    let granted = program.start("main", &[], &["Heap"]);
    ensure!(
        matches!(&granted, Err(telos::CallError::Host(_))),
        "granting Heap as a capability gave {:?}",
        granted.map(|_| ())
    );
    Ok("main and counter advertise no requirement; call and start with no capabilities \
        return (1, 2, 1); offering Heap as a capability is refused"
        .to_owned())
}

fn heap_collected_journaled(text: &str) -> Check {
    let p = load("ownership/heap-counter-aliases.telos", text)?;
    let forced = p.clone().with_limits(collecting(Collection::EverySafePoint));
    let mut exec = forced
        .program()
        .start_with("main", &[], &[], collecting(Collection::EverySafePoint))
        .map_err(|e| format!("start: {e}"))?;
    let state = exec.run().map_err(|e| format!("run: {e}"))?;
    let gcs = exec.collections();
    ensure!(gcs > 3, "forced collection ran only {gcs} times");
    ensure!(state == telos::State::Done(counter_result()), "collected main ended {state:?}");
    let store = MemoryStore::new();
    let (_, status) =
        j("start", DurableRun::start(&forced, store.clone(), run_id("hc")?, "main", &[], &[]))?;
    let want = Status::Finished(Outcome::Done(counter_result()));
    ensure!(status == want, "the journaled run gave {status:?}");
    // The header and the outcome: no Heap operation is journaled.
    ensure!(len(&store) == 2, "{} records", len(&store));
    let (_, verified) = j("verify", DurableRun::verify(&p, store, &[]))?;
    ensure!(verified == want, "verification gave {verified:?}");
    Ok(format!(
        "(1, 2, 1) with {gcs} collections in memory, and journaled with no bindings (header and \
         outcome only); verified"
    ))
}
