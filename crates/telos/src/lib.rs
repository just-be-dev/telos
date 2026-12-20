//! The Telos host API: load a source through the static checker, then run its
//! entries with host values. This is the `telos` crate of `docs/rust-design.md`; the
//! CLI, the Wasm module and test adapters embed Telos through it, not through the
//! runtime directly.
//!
//! ```
//! use telos::{HostValue, load};
//! use telos_core::Source;
//!
//! let source = Source::new("example.telos", "fn add(a: Int, b: Int) -> Int { a + b }").unwrap();
//! let program = load(&source).unwrap();
//! let sum = program.call("add", &[HostValue::int(40), HostValue::int(2)]).unwrap();
//! assert_eq!(sum, HostValue::int(42));
//! ```
//!
//! # Loading
//!
//! [`load`] (or [`Program::from_parsed`] for a tree parsed with other options) passes
//! three gates, and nothing of a refused program runs:
//!
//! 1. **syntax**: `telos-syntax`;
//! 2. **check**: `telos-check`. Only a verified report is admitted (warnings
//!    allowed). A rejection is [`LoadError::Rejected`] with the checker's diagnostics;
//!    an incomplete report is [`LoadError::Incomplete`], never run with guesses. The checker
//!    infers every requirement row and checks written bounds, so an admitted
//!    program's rows are established;
//! 3. **runtime load**: the checker compiles the admitted program to a
//!    [`telos_ir::CheckedProgram`] (its elaborated tree, exactly its completions
//!    (§8.3.2) and row decisions, each entry's requirement row) and
//!    `telos_runtime::Program::load_checked` loads that, so the runtime never
//!    decides an `Ok` by looking at a value.
//!
//! # Running
//!
//! [`Program::call`](embed::Program::call) runs an entry with no capabilities; [`Program::start`](embed::Program::start) returns an
//! [`Execution`] the host drives with [`Execution::step`] (a budget) or
//! [`Execution::run`]. Arguments are checked against the entry's parameter
//! annotations and converted exactly ([`HostValue`]); results come back as host
//! values, an entry that fails as an `Err` value, and defects as
//! [`CallError::Failed`] with the runtime's located diagnostic.
//!
//! # Host requests
//!
//! Each entry's [`Signature`] lists the effects its checked requirement row needs
//! (`Heap` aside, a runtime operation). [`Program::call`](embed::Program::call) refuses an entry with
//! requirements, and [`Program::start`](embed::Program::start) one whose requirements the host does not grant
//! (§10, "Start").
//!
//! An operation no installation in the program handles reaches the host. If the host
//! granted its effect, the execution suspends with a [`Suspension`]: the [`Request`]
//! (arguments as host values) and a one-shot [`Token`]. The host answers once with
//! [`Execution::resume`] (or [`Execution::complete`], then steps), or ends the
//! execution with [`Execution::cancel`], which unwinds it and ends every installation
//! in it. The answer is converted exactly and checked against the operation's
//! declared answer type before the token is consumed, so a refused answer leaves the
//! request pending. A consumed token, or one from another execution, is refused with
//! [`CallError::Host`]. An operation whose effect was not granted ends the execution
//! with [`CallError::Host`], as does any operation reaching the host from
//! [`Program::call`](embed::Program::call). Effects, handlers and machines run in `telos-runtime`; there is
//! no fallback to the TypeScript reference.

#![forbid(unsafe_code)]

mod error;
mod program;

pub use error::{LoadError, Unestablished};
pub use program::{Compiled, Program, compile, load};
/// The runtime-only host API this crate's [`Program`] runs on.
pub use telos_embed as embed;
pub use telos_embed::{
    CallError, Cancel, Collection, Execution, Family, HostValue, Int, Limits, Outstanding,
    Progress, Request, Signature, State, Suspension, Token, artifact,
};
