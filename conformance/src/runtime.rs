//! The `telos` façade behind the runner's [`Runtime`] seam.
//!
//! Programs come from [`CheckedLoad`](crate::check::CheckedLoad), so every program this
//! runtime sees passed `telos-check` and runs with the checker's elaboration. Values
//! cross in fixture form and are converted exactly to and from [`HostValue`]:
//!
//! | Fixture | Host value |
//! | --- | --- |
//! | `int`, `bool`, `string`, `unit`, `tuple` | the same, `Int` unbounded |
//! | `float` | [`HostValue::Float`], finite binary64 (provisional: P9) |
//! | `list` | [`HostValue::List`] (provisional: P6) |
//! | `range` | [`HostValue::Range`], bounds unbounded (spec §2.3.7) |
//! | `ok`, `err` | [`Family::Result`] `Ok`, `Err` |
//! | `error` | [`Family::Error`] |
//! | `variant` with family `Option` | [`Family::Option`] `Some`, `None` (the reference has no `Option`) |
//! | `variant` with another family | [`Family::Named`] |
//! | `opaque` | [`HostValue::Opaque`] (refused as an argument, as in the reference) |
//!
//! Executions run in the façade, effects, handlers and machines included: a request
//! of a granted effect suspends with a [`telos::Token`], which `resume` and `cancel`
//! consume once. The runtime keeps every execution it started, and which execution
//! each token belongs to, so a reused token reaches its own execution and is refused
//! there with the façade's one-shot message.
//!
//! What the façade cannot do yet is [`Pending`] (component `runtime`), never a
//! failure and never a fallback to the TypeScript reference: signatures whose
//! requirement row is not established, and runs that reach a construct the runtime
//! does not implement.

use std::collections::HashMap;

use telos::{CallError, Execution, Family, HostValue, Int, Token};

use crate::adapter::{Component, Failed, Pending, Returned, Runtime, State, Step};
use crate::format::{FloatText, IntText, Request, Signature, Value};
use crate::syntax::failed_of;

/// The runtime of the `telos` crate.
#[derive(Debug, Default)]
pub struct TelosRuntime {
    executions: Vec<Execution>,
    /// The execution of each token issued, consumed ones included.
    tokens: HashMap<Token, usize>,
}

impl TelosRuntime {
    /// Drive execution `index` until it ends or suspends.
    fn advance(
        &mut self,
        index: usize,
        state: Result<telos::State, CallError>,
    ) -> Step<Result<State<Token>, Failed>> {
        Ok(match state {
            Ok(telos::State::Done(value)) => Ok(State::Done(returned(&value))),
            Ok(telos::State::Cancelled) => Err(Failed::host("the execution was cancelled")),
            Ok(telos::State::Suspended(s)) => {
                self.tokens.insert(s.token, index);
                Ok(State::Suspended { request: request(&s.request), token: s.token })
            }
            Err(e) => Err(failed(e)?),
        })
    }

    fn execution(&mut self, token: Token) -> Result<(usize, &mut Execution), Failed> {
        let index = *self
            .tokens
            .get(&token)
            .ok_or_else(|| Failed::host("This token was not issued by this runtime"))?;
        Ok((index, &mut self.executions[index]))
    }
}

impl Runtime<telos::embed::Program> for TelosRuntime {
    type Token = Token;

    fn signature(
        &mut self,
        program: &telos::embed::Program,
        entry: &str,
    ) -> Step<Result<Signature, Failed>> {
        Ok(match program.signature(entry) {
            Ok(s) => Ok(Signature { params: s.params, requirements: s.requirements }),
            Err(e) => Err(failed(e)?),
        })
    }

    fn call(
        &mut self,
        program: &telos::embed::Program,
        entry: &str,
        args: &[Value],
    ) -> Step<Result<Returned, Failed>> {
        let args = match host_args(args) {
            Ok(args) => args,
            Err(f) => return Ok(Err(f)),
        };
        Ok(match program.call(entry, &args) {
            Ok(value) => Ok(returned(&value)),
            Err(e) => Err(failed(e)?),
        })
    }

    fn start(
        &mut self,
        program: &telos::embed::Program,
        entry: &str,
        args: &[Value],
        capabilities: &[String],
    ) -> Step<Result<State<Token>, Failed>> {
        let args = match host_args(args) {
            Ok(args) => args,
            Err(f) => return Ok(Err(f)),
        };
        let capabilities: Vec<&str> = capabilities.iter().map(String::as_str).collect();
        let mut execution = match program.start(entry, &args, &capabilities) {
            Ok(execution) => execution,
            Err(e) => return Ok(Err(failed(e)?)),
        };
        let state = execution.run();
        let index = self.executions.len();
        self.executions.push(execution);
        self.advance(index, state)
    }

    fn resume(
        &mut self,
        _: &telos::embed::Program,
        token: &Token,
        answer: &Value,
    ) -> Step<Result<State<Token>, Failed>> {
        let answer = match to_host(answer) {
            Ok(answer) => answer,
            Err(f) => return Ok(Err(f)),
        };
        let (index, execution) = match self.execution(*token) {
            Ok(found) => found,
            Err(f) => return Ok(Err(f)),
        };
        let state = execution.resume(*token, &answer);
        self.advance(index, state)
    }

    fn cancel(&mut self, _: &telos::embed::Program, token: &Token) -> Step<Result<(), Failed>> {
        let (_, execution) = match self.execution(*token) {
            Ok(found) => found,
            Err(f) => return Ok(Err(f)),
        };
        Ok(match execution.cancel(*token) {
            Ok(telos::State::Cancelled) => Ok(()),
            // The case format has no steps after a cancel; cleanup that waits on the
            // host is exercised by the host scenarios (`host.rs`) instead.
            Ok(telos::State::Suspended(s)) => {
                execution.abandon();
                Err(Failed::host(format!(
                    "cleanup after the cancel waits on {}.{}, which a case cannot answer",
                    s.request.effect, s.request.op
                )))
            }
            Ok(telos::State::Done(_)) => {
                Err(Failed::host("the execution returned after being cancelled"))
            }
            Err(e) => Err(failed(e)?),
        })
    }
}

fn request(r: &telos::Request) -> Request {
    Request {
        effect: r.effect.clone(),
        op: r.op.clone(),
        args: r.args.iter().map(to_fixture).collect(),
    }
}

/// A call error as the runner judges it: unsupported is pending.
fn failed(error: CallError) -> Step<Failed> {
    match error {
        CallError::Host(d) => Ok(Failed::host(d.message)),
        CallError::Failed(d) => Ok(failed_of(&d)),
        CallError::Unsupported(d) => Err(Pending::new(Component::Runtime, d.message)),
    }
}

fn returned(value: &HostValue) -> Returned {
    Returned { value: to_fixture(value), display: Some(value.to_string()) }
}

fn host_args(args: &[Value]) -> Result<Vec<HostValue>, Failed> {
    args.iter().map(to_host).collect()
}

fn int(text: &IntText) -> Result<Int, Failed> {
    Int::parse(text.as_str()).ok_or_else(|| Failed::host(format!("Not an Int: {}", text.as_str())))
}

/// A fixture value as a host value. Fixture values are small; this recurses.
///
/// # Errors
///
/// A host failure for an `int` the runtime cannot parse (fixtures validate them, so
/// this does not happen for a valid case).
pub fn to_host(value: &Value) -> Result<HostValue, Failed> {
    let all = |values: &[Value]| values.iter().map(to_host).collect::<Result<Vec<_>, _>>();
    Ok(match value {
        Value::Int(text) => HostValue::Int(int(text)?),
        Value::Range { first, last } => HostValue::Range { first: int(first)?, last: int(last)? },
        Value::Float(x) => HostValue::Float(x.get()),
        Value::Bool(b) => HostValue::Bool(*b),
        Value::String(s) => HostValue::String(s.clone()),
        Value::Unit => HostValue::Unit,
        Value::Tuple(items) => HostValue::Tuple(all(items)?),
        Value::List(items) => HostValue::List(all(items)?),
        Value::Ok(v) => HostValue::ok(to_host(v)?),
        Value::Err(v) => HostValue::err(to_host(v)?),
        Value::Error { name, fields } => HostValue::error(name.clone(), all(fields)?),
        Value::Variant { family, tag, fields } => HostValue::Variant {
            family: match family.as_str() {
                "Option" => Family::Option,
                "Result" => Family::Result,
                "error" => Family::Error,
                other => Family::Named(other.to_owned()),
            },
            tag: tag.clone(),
            fields: all(fields)?,
        },
        Value::Opaque(text) => HostValue::Opaque(text.clone()),
    })
}

/// A host value in fixture form, the inverse of [`to_host`].
#[must_use]
pub fn to_fixture(value: &HostValue) -> Value {
    let all = |values: &[HostValue]| values.iter().map(to_fixture).collect();
    match value {
        HostValue::Unit => Value::Unit,
        HostValue::Bool(b) => Value::Bool(*b),
        HostValue::Int(n) => Value::Int(int_text(n)),
        // The façade only produces finite floats; a non-finite one (a façade bug)
        // has no fixture form and stays visible as an opaque rendering.
        HostValue::Float(x) => {
            FloatText::finite(*x).map_or_else(|| Value::Opaque(value.to_string()), Value::Float)
        }
        HostValue::String(s) => Value::String(s.clone()),
        HostValue::Range { first, last } => {
            Value::Range { first: int_text(first), last: int_text(last) }
        }
        HostValue::Tuple(items) => Value::Tuple(all(items)),
        HostValue::List(items) => Value::List(all(items)),
        HostValue::Variant { family: Family::Result, tag, fields } if fields.len() == 1 => {
            let inner = Box::new(to_fixture(&fields[0]));
            if tag == "Ok" { Value::Ok(inner) } else { Value::Err(inner) }
        }
        HostValue::Variant { family: Family::Error, tag, fields } => {
            Value::Error { name: tag.clone(), fields: all(fields) }
        }
        HostValue::Variant { family, tag, fields } => Value::Variant {
            family: match family {
                Family::Result => "Result".to_owned(),
                Family::Option => "Option".to_owned(),
                Family::Error => "error".to_owned(),
                Family::Named(name) => name.clone(),
            },
            tag: tag.clone(),
            fields: all(fields),
        },
        // telos-conformance/1 has no record form: a record compares by its rendering.
        HostValue::Record(_) => Value::Opaque(value.to_string()),
        HostValue::Opaque(text) => Value::Opaque(text.clone()),
    }
}

/// An `Int` as fixture text (an `Int` always renders as `-?(0|[1-9][0-9]*)`).
fn int_text(n: &Int) -> IntText {
    IntText::new(n.to_string()).unwrap_or_else(|_| IntText::from(0_i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_values_round_trip_exactly() {
        let big = Value::Int(IntText::new("-98765432109876543210987654321").expect("int"));
        let values = [
            big,
            Value::Tuple(vec![Value::Unit, Value::Bool(false), Value::String("ü\u{1F600}".into())]),
            Value::Ok(Box::new(Value::Error {
                name: "NotFound".into(),
                fields: vec![Value::int(3)],
            })),
            Value::Err(Box::new(Value::Error { name: "Timeout".into(), fields: vec![] })),
            Value::Variant {
                family: "Option".into(),
                tag: "Some".into(),
                fields: vec![Value::int(1)],
            },
            Value::Variant { family: "Door".into(), tag: "Open".into(), fields: vec![] },
            Value::Opaque("<fn f>".into()),
            Value::Range {
                first: IntText::new("-98765432109876543210987654321").expect("int"),
                last: IntText::from(3_i64),
            },
            Value::List(vec![
                Value::Float(FloatText::new("-0.0").expect("float")),
                Value::Float(FloatText::new("0.30000000000000004").expect("float")),
                Value::List(vec![]),
                Value::List(vec![Value::Tuple(vec![Value::int(1), Value::string("a")])]),
            ]),
        ];
        for v in values {
            assert_eq!(to_fixture(&to_host(&v).expect("converts")), v);
        }
    }
}
