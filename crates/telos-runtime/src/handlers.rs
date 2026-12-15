//! Extension seam for effects, operations, implementations, machines and `with`
//! (spec §3.3–§3.4, §5–§7). **Not implemented yet**: every type here is uninhabited
//! and every construct lowers to [`Node::Unsupported`], which fails at run time naming
//! the feature. Declarations still occupy their names, so duplicates and shadowing
//! behave as in the reference.
//!
//! The work that fills this module owns it alone; the core machine already routes
//! to it:
//!
//! | Hook | Called by | For |
//! | --- | --- | --- |
//! | [`globals`] | [`lower::load`](crate::lower) | the values of `effect`, `impl`, `machine` declarations |
//! | [`lower_member`], [`lower_with`] | [`Lowerer::expr`] | `Effect.Op`, `body with impl as alias` |
//! | [`eval`] | `Machine::eval` for [`Node::Handler`] | starting those nodes |
//! | [`resume`] | `Machine::resume` for [`Frame::Handler`](crate::machine::Frame) | a value reaching a handler frame (an installation's body finishing, an answer) |
//! | [`unwind`] | `Machine::unwind` | an expected error passing a handler frame (a clause is a completion boundary) |
//! | [`apply`], [`arity`] | `Machine::apply`, partial application | calling handler values (`Effect.Op(x)`, `impl(args)`) |
//! | [`format_value`], [`trace_value`], [`trace_frame`] | printing, the collector | the module's values and frames |
//!
//! A handler installation is a frame (a delimiter) on the run's frame stack. To
//! perform an operation, search the stack for the installation's frame; a one-shot
//! continuation is `machine.frames.split_off(index)` (plus the control state), and
//! resuming it extends the stack again. A request that reaches the host leaves the
//! frames in place and returns a suspended step from `Run::step`, which already
//! returns with no Rust frames left on the native or Wasm stack.

use telos_core::Diagnostic;
use telos_syntax::ast::{self, Decl};

use crate::heap::Tracer;
use crate::ir::Node;
use crate::lower::{Global, Lowerer};
use crate::machine::{Env, Machine};
use crate::value::{Name, Value};

/// A value owned by this module (an effect namespace, a configured implementation, an
/// installation reference, an operation constructor). None exist yet.
#[derive(Clone, Debug)]
pub enum HandlerValue {}

/// A lowered handler construct. None exist yet.
#[derive(Debug)]
pub(crate) enum HandlerNode {}

/// A frame owned by this module (an installation's delimiter, a clause awaiting its
/// body). None exist yet.
#[derive(Debug)]
pub(crate) enum HandlerFrame {}

/// The globals a declaration introduces, in declaration order. Called only for
/// `effect`, `impl` and `machine` declarations.
pub(crate) fn globals(_lw: &mut Lowerer, decl: &Decl) -> Result<Vec<(Name, Global)>, Diagnostic> {
    let name: Name = decl.name().as_str().into();
    Ok(match decl {
        Decl::Machine(m) => {
            let mut out = Vec::new();
            if let Some(effect) = &m.inline_effect {
                out.push((effect.name.as_str().into(), Global::Unsupported { feature: "effects" }));
            }
            out.push((name, Global::Unsupported { feature: "machines" }));
            out
        }
        Decl::Impl(_) => vec![(name, Global::Unsupported { feature: "implementations" })],
        _ => vec![(name, Global::Unsupported { feature: "effects" })],
    })
}

/// Lower `object.name`.
pub(crate) fn lower_member(_lw: &mut Lowerer, _object: &ast::Expr, _name: &ast::Ident) -> Node {
    Node::Unsupported("effect operations")
}

/// Lower `body with implementation as alias`.
pub(crate) fn lower_with(_lw: &mut Lowerer, _with: &ast::With) -> Node {
    Node::Unsupported("with")
}

/// Start evaluating `node` in `env`: set the machine's control and push frames.
pub(crate) fn eval(
    _m: &mut Machine,
    node: &HandlerNode,
    _env: Env,
    _capture: bool,
) -> Result<(), Diagnostic> {
    match *node {}
}

/// Deliver `value` to `frame`, just popped from the stack.
pub(crate) fn resume(
    _m: &mut Machine,
    frame: HandlerFrame,
    _value: Value,
) -> Result<(), Diagnostic> {
    match frame {}
}

/// An expected error is unwinding through `frame`, just popped. Return `Ok(true)` if
/// the frame is a completion boundary that took over (it set the control); `Ok(false)`
/// lets the error continue outward.
pub(crate) fn unwind(
    _m: &mut Machine,
    frame: HandlerFrame,
    _error: &Value,
) -> Result<bool, Diagnostic> {
    match frame {}
}

/// Call a handler value.
pub(crate) fn apply(
    _m: &mut Machine,
    callee: &HandlerValue,
    _args: Vec<Value>,
    _site: Option<telos_core::Span>,
    _capture: bool,
) -> Result<(), Diagnostic> {
    match *callee {}
}

/// The number of arguments a handler value takes, for partial application, or `None`
/// if it is not callable.
pub(crate) fn arity(value: &HandlerValue) -> Option<usize> {
    match *value {}
}

/// `formatValue` of a handler value.
pub(crate) fn format_value(value: &HandlerValue) -> String {
    match *value {}
}

/// Report the scopes and values `value` keeps alive.
pub(crate) fn trace_value(value: &HandlerValue, _tracer: &mut Tracer) {
    match *value {}
}

/// Report the scopes and values `frame` keeps alive.
pub(crate) fn trace_frame(frame: &HandlerFrame, _tracer: &mut Tracer) {
    match *frame {}
}
