//! The Rust reference for `blood/tools/RUN-PROTOCOL.md`: telos-embed behind the protocol.
use std::io::{BufRead, Write};

use serde_json::{Value as Json, json};
use telos_conformance::format::Value;
use telos_conformance::runtime::{to_fixture, to_host};
use telos_embed::{CallError, Execution, HostValue, Program, State, Token};

fn host(message: impl Into<String>) -> Json {
    json!({"failed": {"kind": "host", "code": "host", "message": message.into(), "span": null}})
}

fn failed(e: &CallError) -> Json {
    match e {
        CallError::Host(d) => host(d.message.clone()),
        CallError::Failed(d) => json!({"failed": {
            "kind": "runtime", "code": d.code.as_str(), "message": d.message,
            "span": d.span.map(|s| [s.start, s.end]),
        }}),
        CallError::Unsupported(d) => json!({"unsupported": d.message}),
    }
}

fn done(v: &HostValue) -> Json {
    json!({"done": to_fixture(v), "display": v.to_string()})
}

struct Session {
    program: Program,
    execution: Option<Execution>,
    pending: Option<Token>,
    consumed: Option<Token>,
}

impl Session {
    fn state(&mut self, state: Result<State, CallError>) -> Json {
        self.pending = None;
        match state {
            Ok(State::Done(v)) => done(&v),
            Ok(State::Cancelled) => json!({"cancelled": true}),
            Ok(State::Suspended(s)) => {
                self.pending = Some(s.token);
                let args: Vec<Value> = s.request.args.iter().map(to_fixture).collect();
                json!({"suspended": {"effect": s.request.effect, "op": s.request.op, "args": args}})
            }
            Err(e) => {
                // A refused answer leaves the request pending.
                self.pending = self.execution.as_ref().and_then(|x| x.pending()).map(|s| s.token);
                failed(&e)
            }
        }
    }

    fn command(&mut self, line: &str) -> Result<Json, String> {
        let c: Json = serde_json::from_str(line).map_err(|e| e.to_string())?;
        let value = |v: &Json| -> Result<HostValue, String> {
            let v: Value = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
            to_host(&v).map_err(|f| f.message.unwrap_or_default())
        };
        if let Some(name) = c["signature"].as_str() {
            return Ok(match self.program.signature(name) {
                Ok(s) => json!({"signature": {"params": s.params, "requirements": s.requirements}}),
                Err(e) => failed(&e),
            });
        }
        if let Some(name) = c["call"].as_str() {
            (self.execution, self.pending, self.consumed) = (None, None, None);
            let args = c["args"].as_array().into_iter().flatten().map(value).collect::<Result<Vec<_>, _>>()?;
            let Some(grant) = c["grant"].as_array() else {
                return Ok(match self.program.call(name, &args) {
                    Ok(v) => done(&v),
                    Err(e) => failed(&e),
                });
            };
            let grant: Vec<&str> = grant.iter().filter_map(Json::as_str).collect();
            return Ok(match self.program.start(name, &args, &grant) {
                Err(e) => failed(&e),
                Ok(mut x) => {
                    let state = x.run();
                    self.execution = Some(x);
                    self.state(state)
                }
            });
        }
        let reuse = c["reuse"].as_str();
        let token = if reuse.is_some() { self.consumed } else { self.pending };
        let (Some(token), Some(x)) = (token, self.execution.as_mut()) else {
            return Err("no request is pending".into());
        };
        let cancel = reuse.map_or(c["cancel"] == true, |r| r == "cancel");
        let state = if cancel {
            x.cancel(token)
        } else if c["resume"].is_null() && reuse.is_none() {
            return Err(format!("unknown command: {line}"));
        } else {
            let answer = if c["resume"].is_null() { HostValue::Unit } else { value(&c["resume"])? };
            x.resume(token, &answer)
        };
        if reuse.is_some() {
            return Ok(match state {
                Err(e) => failed(&e),
                Ok(_) => return Err("reusing the token succeeded".into()),
            });
        }
        let event = self.state(state);
        if self.pending != Some(token) {
            self.consumed = Some(token);
        }
        Ok(event)
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: telos-run-ref FILE.telosc");
    let bytes = std::fs::read(&path).expect("reads the artifact");
    let program = match Program::load(&bytes) {
        Ok(p) => p,
        Err(e) => {
            println!("{}", json!({"refused": e.to_string()}));
            std::process::exit(1);
        }
    };
    let mut session = Session { program, execution: None, pending: None, consumed: None };
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin is UTF-8");
        if line.trim().is_empty() {
            continue;
        }
        let event = session.command(&line).unwrap_or_else(host);
        writeln!(out, "{event}").and_then(|()| out.flush()).expect("writes");
    }
}
