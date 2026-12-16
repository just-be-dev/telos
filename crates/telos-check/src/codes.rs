//! The diagnostic codes of the checker. They are the codes the TypeScript checker
//! used for the same conditions; `missing-ok` is gone because the
//! spec inserts `Ok` by type (§8.3.2) instead of rejecting the body.

use telos_core::Code;

/// A name is declared twice (also an inline machine effect, or an operation).
pub const DUPLICATE_DECLARATION: Code = Code::new("duplicate-declaration");
/// A name that no binding, declaration or prelude constructor defines.
pub const UNKNOWN_NAME: Code = Code::new("unknown-name");
/// A type annotation names an unknown type or gives a type the wrong arity.
pub const UNKNOWN_TYPE: Code = Code::new("unknown-type");
/// An `impl` or `machine` for an effect that is not declared.
pub const UNKNOWN_EFFECT: Code = Code::new("unknown-effect");
/// An operation the effect does not declare.
pub const UNKNOWN_OPERATION: Code = Code::new("unknown-operation");
/// Two types that must agree do not.
pub const TYPE_MISMATCH: Code = Code::new("type-mismatch");
/// A call or clause with the wrong number of arguments or patterns.
pub const ARITY: Code = Code::new("arity");
/// A call of a value that is not a function, or `.Op` on a value that is not an effect.
pub const NOT_CALLABLE: Code = Code::new("not-callable");
/// `==` or `!=` on functions, handlers or effects.
pub const NOT_COMPARABLE: Code = Code::new("not-comparable");
/// Assignment to an immutable binding or a global.
pub const IMMUTABLE_ASSIGN: Code = Code::new("immutable-assign");
/// An `if` without `else` whose branch is not `()`.
pub const IF_WITHOUT_ELSE: Code = Code::new("if-without-else");
/// An error used as an ordinary type, or a non-error in an error set (§8.1).
pub const ERROR_TYPE_POSITION: Code = Code::new("error-type-position");
/// `Err(...)` around something that is not an error construction or occurrence (§8.2).
pub const ERR_OPERAND: Code = Code::new("err-operand");
/// `!` on a value that is not a `Result` (§8.2).
pub const PROPAGATE_NON_RESULT: Code = Code::new("propagate-non-result");
/// A failure, or a returned result, whose error is not in the declared error set.
pub const UNDECLARED_ERROR: Code = Code::new("undeclared-error");
/// A failure in a function or clause whose return type has no `Result` layer.
pub const NO_ERROR_LAYER: Code = Code::new("no-error-layer");
/// A `Result` discarded in statement position (§8.2, §12 "Discard a fallible statement").
pub const UNUSED_RESULT: Code = Code::new("unused-result");
/// A pattern that cannot match its scrutinee, or bad binders.
pub const PATTERN: Code = Code::new("pattern");
/// A match or clause set that misses a case (reserved for the coverage analysis).
pub const NON_EXHAUSTIVE: Code = Code::new("non-exhaustive");
/// An arm or clause that earlier ones shadow (reserved for the coverage analysis).
pub const UNREACHABLE: Code = Code::new("unreachable");
/// A `given` operand that is not a configured implementation.
pub const HANDLER: Code = Code::new("handler");
/// A machine's `initial` state or a transition of the wrong shape.
pub const MACHINE: Code = Code::new("machine");
/// A `requires` clause names something that is not an effect.
pub const REQUIREMENTS: Code = Code::new("requirements");
/// `break`, `continue` or `return` without a target, or a `break` value a loop cannot
/// carry (§2.2).
pub const CONTROL: Code = Code::new("control");
/// A construct with more than one interpretation that nothing in its declaration group
/// decides, such as `.Op` on a receiver of unknown effect when several effects declare
/// `Op`: rejected at its source until annotated (§5 "Inference and interfaces" 3), or
/// a requirement left to callers whose type arguments its signature does not
/// determine (§5.6.3).
pub const AMBIGUOUS: Code = Code::new("ambiguous");
/// Interface inclusion that is cyclic or gives one effect two operations with the
/// same name from different interfaces (spec §5.6.5).
pub const INCLUSION: Code = Code::new("inclusion");
/// Canonical implementations whose heads overlap, or a canonical implementation
/// outside the rules of spec §5.6.2–§5.6.3.
pub const CANONICAL: Code = Code::new("canonical");
/// Something the checker did not establish; always [`Severity::Incomplete`](telos_core::Severity).
pub const UNCHECKED: Code = Code::new("unchecked");
/// A record names a field twice, lacks a field that is read, or a spread overlaps
/// (spec §2.3.2).
pub const RECORD: Code = Code::new("record");
/// A short constructor name that several unions declare, or a `type` declaration that
/// is cyclic or malformed (spec §2.3.3, §2.3.5).
pub const TYPE_DECLARATION: Code = Code::new("type-declaration");
/// `expr?` on something other than an option, or where the enclosing function cannot
/// return absence (spec §2.3.1).
pub const ABSENCE: Code = Code::new("absence");
/// A value retains a scoped instance, continuation or private cell beyond where it is
/// valid (spec §5.2, §6.3, §6.4.2).
pub const CAPTURE: Code = Code::new("capture");
/// A one-shot continuation is used more than once on some path, or escapes its clause
/// (spec §7, §6.4.2 "Multiplicity").
pub const AFFINE: Code = Code::new("affine");
