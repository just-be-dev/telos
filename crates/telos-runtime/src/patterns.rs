//! Extension seam for `match` and patterns (spec §2.2, §2.3.6). **Not implemented
//! yet**: `match` lowers to [`Node::Unsupported`], which fails at run time.
//!
//! Kept apart from [`handlers`](crate::handlers) so the two can be filled in
//! parallel; operation clauses and machine transitions will call the matcher this
//! module exports. The core machine routes to it:
//!
//! | Hook | Called by | For |
//! | --- | --- | --- |
//! | [`lower_match`] | [`Lowerer::expr`] | `match scrutinee { arms }` |
//! | [`eval`] | `Machine::eval` for [`Node::Pattern`] | pushing a [`PatternFrame`] and evaluating the scrutinee |
//! | [`resume`] | `Machine::resume` for `Frame::Pattern` | the scrutinee's value: pick an arm, bind its names in a new scope (`Heap::alloc`), evaluate the body in tail position |
//! | [`trace_frame`] | the collector | values a frame keeps |
//!
//! Matching itself is a pure function of a value and a pattern; write it with an
//! explicit work list, since values can be nested deeper than the native stack.
//! Fallibility of arm bodies (bindings of an `Err` payload) is already handled by
//! [`fallible`](crate::fallible).

use telos_core::Diagnostic;
use telos_syntax::ast;

use crate::heap::Tracer;
use crate::ir::Node;
use crate::lower::Lowerer;
use crate::machine::{Env, Machine};
use crate::value::Value;

/// A lowered `match`. None exist yet.
#[derive(Debug)]
pub(crate) enum PatternNode {}

/// A `match` waiting for its scrutinee. None exist yet.
#[derive(Debug)]
pub(crate) enum PatternFrame {}

/// Lower `match scrutinee { arms }`.
pub(crate) fn lower_match(_lw: &mut Lowerer, _m: &ast::Match) -> Node {
    Node::Unsupported("match")
}

/// Start evaluating `node` in `env`.
pub(crate) fn eval(
    _m: &mut Machine,
    node: &PatternNode,
    _env: Env,
    _capture: bool,
) -> Result<(), Diagnostic> {
    match *node {}
}

/// Deliver the scrutinee's value to `frame`, just popped from the stack.
pub(crate) fn resume(
    _m: &mut Machine,
    frame: PatternFrame,
    _value: Value,
) -> Result<(), Diagnostic> {
    match frame {}
}

/// Report the scopes and values `frame` keeps alive.
pub(crate) fn trace_frame(frame: &PatternFrame, _tracer: &mut Tracer) {
    match *frame {}
}
