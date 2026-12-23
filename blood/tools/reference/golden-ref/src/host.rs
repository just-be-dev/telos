//! A host's whole view of an execution, over telos-embed.
use std::io::{BufRead, Write};

use serde_json::{Value as Json, json};
use telos_conformance::format::Value;
use telos_conformance::runtime::{to_fixture, to_host};
use telos_embed::{CallError, Cancel, Collection, Execution, HostValue, Limits, Outstanding, Program, Progress};

fn failed(e: &CallError) -> Json {
    match e {
        CallError::Host(d) => json!({"failed": {"kind": "host", "code": "host", "message": d.message, "span": null}}),
        CallError::Unsupported(d) => json!({"unsupported": d.message}),
        CallError::Failed(d) => json!({"failed": {
            "kind": "runtime", "code": d.code.as_str(), "message": d.message,
            "span": d.span.map(|s| [s.start, s.end]),
        }}),
    }
}

fn unwilling(e: &CallError) -> Json {
    let (CallError::Host(d) | CallError::Failed(d) | CallError::Unsupported(d)) = e;
    json!({"refused": d.message})
}

fn value(v: &Json) -> HostValue {
    let v: Value = serde_json::from_value(v.clone()).expect("a value");
    to_host(&v).expect("a host value")
}

fn requests(items: &[Outstanding]) -> Json {
    items
        .iter()
        .map(|o| {
            let r = &o.suspension.request;
            let args: Vec<Value> = r.args.iter().map(to_fixture).collect();
            json!([o.suspension.token.index(), format!("{} {}.{}", o.task, r.effect, r.op), args])
        })
        .collect()
}

fn advance(x: &mut Execution, c: &Json, note: Option<(&str, Json)>) -> Json {
    let step = loop {
        match x.step(c["budget"].as_u64().unwrap_or(u64::MAX)) {
            Ok(Progress::Paused) => {}
            other => break other,
        }
    };
    let mut out = match step {
        Ok(Progress::Done(v)) => json!({"done": to_fixture(&v), "display": v.to_string()}),
        Ok(Progress::Cancelled) => json!({"cancelled": true}),
        Ok(_) => json!({"suspended": true}),
        Err(e) => failed(&e),
    };
    if let Some((k, v)) = note {
        out[k] = v;
    }
    for (label, items) in [("waiting", x.outstanding()), ("withdrawn", x.take_withdrawn())] {
        if !items.is_empty() {
            out[label] = requests(&items);
        }
    }
    let causes: Vec<Value> = x.secondary_causes().iter().map(to_fixture).collect();
    if !causes.is_empty() {
        out["causes"] = json!(causes);
    }
    out
}

fn command(program: &Program, execution: &mut Option<Execution>, c: &Json) -> Json {
    if let Some(name) = c["begin"].as_str() {
        let args: Vec<HostValue> = c["args"].as_array().into_iter().flatten().map(value).collect();
        let grant: Vec<&str> = c["grant"].as_array().into_iter().flatten().filter_map(Json::as_str).collect();
        let mut limits = Limits::default();
        for (key, limit) in [
            ("frames", &mut limits.max_frames),
            ("scopes", &mut limits.max_scopes),
            ("items", &mut limits.max_list_items),
        ] {
            if let Some(n) = c[key].as_u64() {
                *limit = usize::try_from(n).expect("small");
            }
        }
        if c["collect"] == true {
            limits.collection = Collection::EverySafePoint;
        }
        return match program.start_with(name, &args, &grant, limits) {
            Ok(x) => advance(execution.insert(x), c, None),
            Err(e) => unwilling(&e),
        };
    }
    let x = execution.as_mut().expect("an execution");
    let result = if let Some(t) = c["stop"].as_u64() {
        let t = x.token(t);
        x.begin_cancel(t).map(|c| (c == Cancel::Deferred).then_some(("deferred", json!(true))))
    } else if let Some(items) = c["answers"].as_array() {
        let answers: Vec<_> =
            items.iter().map(|p| (x.token(p[0].as_u64().expect("a token")), value(&p[1]))).collect();
        x.complete_together(&answers)
            .map(|ts| Some(("delivered", ts.iter().map(|t| t.index()).collect::<Vec<_>>().into())))
    } else {
        let t = x.token(c["answer"].as_u64().expect("a token"));
        x.complete(t, &value(&c["with"])).map(|()| None)
    };
    match result {
        Ok(note) => advance(x, c, note),
        Err(e) => unwilling(&e),
    }
}

pub(crate) fn main(path: &str) {
    let program = Program::load(&std::fs::read(path).expect("reads the artifact")).expect("loads");
    let mut execution = None;
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let c: Json = serde_json::from_str(&line.expect("UTF-8")).expect("JSON");
        let event = command(&program, &mut execution, &c);
        writeln!(out, "{event}").and_then(|()| out.flush()).expect("writes");
    }
}
