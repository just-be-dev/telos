//! Diagnostic codes of runtime failures. Where the TypeScript checker reports the same
//! condition statically, the runtime reuses its code (`src/check/diagnostics.ts`), so
//! a checked and an unchecked run of a program report comparably.

use telos_core::Code;

/// Two declarations with one name.
pub const DUPLICATE_DECLARATION: Code = Code::new("duplicate-declaration");
/// A name with no binding (`Unknown name x`, `Unknown variable x`).
pub const UNKNOWN_NAME: Code = Code::new("unknown-name");
/// Assignment to a binding declared without `mut`.
pub const IMMUTABLE_ASSIGN: Code = Code::new("immutable-assign");
/// An operand of the wrong type: `if`, `-`, `&&`, `||`, arithmetic and ordering.
pub const TYPE_MISMATCH: Code = Code::new("type-mismatch");
/// `==` or `!=` on a function or another value without equality.
pub const NOT_COMPARABLE: Code = Code::new("not-comparable");
/// `!` on a value that is not `Ok` or `Err`.
pub const PROPAGATE_NON_RESULT: Code = Code::new("propagate-non-result");
/// `Err(x)` where `x` is not a declared error.
pub const ERR_OPERAND: Code = Code::new("err-operand");
/// Calling a value that is not a function or constructor.
pub const NOT_CALLABLE: Code = Code::new("not-callable");
/// A call or partial application with the wrong number of arguments.
pub const ARITY_MISMATCH: Code = Code::new("arity-mismatch");
/// A pattern naming an unknown constructor or giving it the wrong number of fields,
/// a name bound twice, alternatives binding different names, or one position mixing
/// patterns of different kinds.
pub const PATTERN: Code = Code::new("pattern");
/// A `match` that does not cover every case (at load), or a value no arm covers (at
/// run time, for values the load-time check cannot see: literals, open error sets).
pub const NON_EXHAUSTIVE: Code = Code::new("non-exhaustive");
/// A `match` arm that earlier arms always match first.
pub const UNREACHABLE: Code = Code::new("unreachable");
/// A construct this runtime does not implement yet (machines).
pub const UNSUPPORTED: Code = Code::new("unsupported");
/// The run's frame stack reached [`Limits::max_frames`](crate::Limits::max_frames):
/// recursion too deep for the configured limit.
pub const FRAME_LIMIT: Code = Code::new("frame-limit");
/// The run's heap reached [`Limits::max_scopes`](crate::Limits::max_scopes).
pub const HEAP_LIMIT: Code = Code::new("heap-limit");
/// A violation of the runtime's own invariants (a stale environment, a run stepped
/// after it ended). Never caused by a program; report it as a bug.
pub const INTERNAL: Code = Code::new("internal");
/// A host called a function that does not exist or passed the wrong arguments.
pub const HOST_CALL: Code = Code::new("host-call");
/// An `impl` for an effect that is not declared.
pub const UNKNOWN_EFFECT: Code = Code::new("unknown-effect");
/// A member or clause naming an operation the effect does not declare.
pub const UNKNOWN_OPERATION: Code = Code::new("unknown-operation");
/// A request through, or a rebinding of, an installation whose `given` has ended.
pub const INACTIVE_INSTALLATION: Code = Code::new("inactive-installation");
/// A request to an installation from inside its own clause, or from code its prompt
/// does not enclose (spec §6.5, "Self calls").
pub const SELF_REQUEST: Code = Code::new("self-request");
/// A request no clause of the selected implementation handles or matches.
pub const NO_CLAUSE: Code = Code::new("no-clause");
/// An implicit clause failed for an operation whose answer is not a `Result`.
pub const UNDECLARED_ERROR: Code = Code::new("undeclared-error");
/// `resume` called a second time, or after its clause finished (spec §7).
pub const CONTINUATION_USED: Code = Code::new("continuation-used");
/// `/` or `%` with a zero divisor (provisional: audit decision P9 leaves open whether
/// this is a typed failure instead of a defect).
pub const DIVISION_BY_ZERO: Code = Code::new("division-by-zero");
/// A list index outside `0 <= i < length`, in a read `xs[i]` or at the commit of an
/// indexed place (spec §5.3.1).
pub const INDEX_OUT_OF_RANGE: Code = Code::new("index-out-of-range");
/// `List.filled` with a negative count (spec §5.3.1).
pub const NEGATIVE_COUNT: Code = Code::new("negative-count");
/// `Range.by` with a step of zero or less (spec §2.3.8).
pub const INVALID_STEP: Code = Code::new("invalid-step");
/// `List.filled` with a count over [`Limits::max_list_items`](crate::Limits::max_list_items)
/// or one the host cannot allocate: an execution limit (spec §2.5).
pub const LIST_LIMIT: Code = Code::new("list-limit");
/// An operator whose exact result its fixed-width type does not hold (spec §2.3.9).
pub const INTEGER_OVERFLOW: Code = Code::new("integer-overflow");
/// `shift_left` or `shift_right` with a count outside the width (spec §2.3.9).
pub const INVALID_SHIFT: Code = Code::new("invalid-shift");
/// A Float operation whose result is not finite (provisional: audit decision P9).
pub const FLOAT_OVERFLOW: Code = Code::new("float-overflow");
/// An exit function called after its `boundary` completed (§7.1).
pub const CONTROL: Code = Code::new("control");
