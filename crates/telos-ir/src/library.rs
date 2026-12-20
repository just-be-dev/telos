//! Names of the traversal prelude (spec §2.2, §2.3.8, §5.6.6) that the checker and
//! the runtime agree on. `telos_syntax::library` declares and links the prelude
//! itself; only the names live here, so the runtime needs no parser.

/// The traversal effect `for` loops use (spec §2.2, §5.6.6).
pub const ITERATE: &str = "Iterate";
/// The effect of sources that can be traversed last item first (spec §2.3.8).
pub const REVERSE: &str = "Reverse";
/// The effects of the traversal prelude. No host provides them: a request of one
/// that no evidence answers is an error at check time.
pub const TRAVERSAL_EFFECTS: [&str; 2] = [ITERATE, REVERSE];

/// The prefix of the names of the standard `Iterate` implementations, which `for`
/// may lower to the runtime's built-in traversal (iteration design D.9). No program
/// can write a name with `#`.
pub const STANDARD_ITERATE: &str = "impl Iterate#std/";
/// The prefix of the names of the standard `Reverse` implementations.
pub const STANDARD_REVERSE: &str = "impl Reverse#std/";

/// The built-in first state of a standard traversal: `0` for a list or the scalars
/// of a string (an index, a byte offset), the first integer of a range or an `Int`
/// view. Reachable only from the declarations below.
pub const ITERATE_START: &str = "#iterate_start";
/// The built-in step of a standard traversal: `(item, next state)` or `None`.
pub const ITERATE_STEP: &str = "#iterate_step";
/// The built-in first state of a standard reverse traversal: the last index of a
/// list, the last item of a range or `Range.by` view.
pub const REVERSE_START: &str = "#reverse_start";
/// The built-in step of a standard reverse traversal: `(item, previous state)` or
/// `None`.
pub const REVERSE_STEP: &str = "#reverse_step";
/// The constructor of `Reversed<S>`, which only `reversed` applies.
pub const REVERSED_VIEW: &str = "#reversed";
/// The view type `reversed` returns.
pub const REVERSED: &str = "Reversed";
