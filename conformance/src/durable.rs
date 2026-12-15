//! [`JournalHost`]: the Rust host adapter for the [`host`](crate::host) checks, on
//! `telos-journal` and the checked `telos` façade.
//!
//! Worker loss is dropping a [`DurableRun`] (a lost worker runs no code) and recovering
//! from its store; the in-memory baseline is a plain [`telos::Execution`]. The adapter
//! provides [`Hook::Journal`] and [`Hook::ForcedCollection`] (the runtime's
//! [`Collection`] policy, through [`DurableProgram::with_limits`] and
//! [`telos::Program::start_with`]). The façade has no protocol for requests issued by
//! cleanup after a cancel, so scenarios needing [`Hook::CleanupRequests`] stay pending.

use telos::{Collection, HostValue, Limits};
use telos_core::Source;
use telos_journal::{
    Binding, Delivery, DurableProgram, DurableRun, JournalError, MemoryStore, OperationClass,
    Outcome, PendingOperation, RunId, Status, Store, codec,
};

use crate::host::{Hook, HostAdapter, Observed, ScenarioInput};

/// The `telos-journal` host adapter.
#[derive(Clone, Copy, Debug, Default)]
pub struct JournalHost;

impl HostAdapter for JournalHost {
    fn supports(&self, hook: Hook) -> bool {
        matches!(hook, Hook::Journal | Hook::ForcedCollection)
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
            ("durability/collection-independence", "baseline") => collection_baseline(input.source),
            ("durability/collection-independence", "forced-collection") => {
                forced_collection(input.source)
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
