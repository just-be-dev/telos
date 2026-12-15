//! The `telos` façade behind the runner's [`Runtime`] seam.
//!
//! Programs come from [`CheckedLoad`](crate::check::CheckedLoad), so every program this
//! runtime sees passed `telos-check` and runs with the checker's elaboration. Values
//! cross in fixture form and are converted exactly to and from [`HostValue`]:
//!
//! | Fixture | Host value |
//! | --- | --- |
//! | `int`, `bool`, `string`, `unit`, `tuple` | the same, `Int` unbounded |
//! | `ok`, `err` | [`Family::Result`] `Ok`, `Err` |
//! | `error` | [`Family::Error`] |
//! | `variant` with family `Option` | [`Family::Option`] `Some`, `None` (the reference has no `Option`) |
//! | `variant` with another family | [`Family::Named`] |
//! | `opaque` | [`HostValue::Opaque`] (refused as an argument, as in the reference) |
//!
//! What the façade cannot do yet is [`Pending`] (component `runtime`), never a
//! failure and never a fallback to the TypeScript reference: signatures, calls and
//! starts of entries whose requirement row is not proven empty, and runs that reach an
//! effect, handler or machine. Executions never suspend yet, so `resume` and `cancel`
//! stay pending.

use std::convert::Infallible;

use telos::{CallError, Family, HostValue, Int};

use crate::adapter::{Component, Failed, Pending, Returned, Runtime, State, Step};
use crate::format::{IntText, Signature, Value};
use crate::syntax::failed_of;

/// The runtime of the `telos` crate.
#[derive(Clone, Copy, Debug, Default)]
pub struct TelosRuntime;

impl Runtime<telos::Program> for TelosRuntime {
    type Token = Infallible;

    fn signature(
        &mut self,
        program: &telos::Program,
        entry: &str,
    ) -> Step<Result<Signature, Failed>> {
        Ok(match program.signature(entry) {
            Ok(s) => Ok(Signature { params: s.params, requirements: s.requirements }),
            Err(e) => Err(failed(e)?),
        })
    }

    fn call(
        &mut self,
        program: &telos::Program,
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
        program: &telos::Program,
        entry: &str,
        args: &[Value],
        capabilities: &[String],
    ) -> Step<Result<State<Infallible>, Failed>> {
        let args = match host_args(args) {
            Ok(args) => args,
            Err(f) => return Ok(Err(f)),
        };
        let capabilities: Vec<&str> = capabilities.iter().map(String::as_str).collect();
        let finished =
            program.start(entry, &args, &capabilities).and_then(|mut execution| execution.finish());
        Ok(match finished {
            Ok(value) => Ok(State::Done(returned(&value))),
            Err(e) => Err(failed(e)?),
        })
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

/// A fixture value as a host value. Fixture values are small; this recurses.
///
/// # Errors
///
/// A host failure for an `int` the runtime cannot parse (fixtures validate them, so
/// this does not happen for a valid case).
pub fn to_host(value: &Value) -> Result<HostValue, Failed> {
    let all = |values: &[Value]| values.iter().map(to_host).collect::<Result<Vec<_>, _>>();
    Ok(match value {
        Value::Int(text) => HostValue::Int(
            Int::parse(text.as_str())
                .ok_or_else(|| Failed::host(format!("Not an Int: {}", text.as_str())))?,
        ),
        Value::Bool(b) => HostValue::Bool(*b),
        Value::String(s) => HostValue::String(s.clone()),
        Value::Unit => HostValue::Unit,
        Value::Tuple(items) => HostValue::Tuple(all(items)?),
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
        HostValue::Int(n) => {
            Value::Int(IntText::new(n.to_string()).unwrap_or_else(|_| IntText::from(0_i64)))
        }
        HostValue::String(s) => Value::String(s.clone()),
        HostValue::Tuple(items) => Value::Tuple(all(items)),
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
        ];
        for v in values {
            assert_eq!(to_fixture(&to_host(&v).expect("converts")), v);
        }
    }
}
