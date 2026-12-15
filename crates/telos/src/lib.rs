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
//! 3. **runtime load**: `telos_runtime::Program::load_elaborated` with exactly the
//!    checker's completions (§8.3.2), converted one for one, so the runtime never
//!    decides an `Ok` by looking at a value.
//!
//! # Running
//!
//! [`Program::call`] runs an entry with no capabilities; [`Program::start`] returns an
//! [`Execution`] the host steps with a budget. Arguments are checked against the
//! entry's parameter annotations and converted exactly ([`HostValue`]); results come
//! back as host values, an entry that fails as an `Err` value, and defects as
//! [`CallError::Failed`] with the runtime's located diagnostic.
//!
//! # Not implemented yet
//!
//! Each entry's [`Signature`] lists the effects its checked requirement row needs;
//! [`Program::call`] refuses an entry with requirements and [`Program::start`] one
//! whose requirements the host does not grant (§10, "Start"). The runtime does not
//! implement effects, handlers and machines yet: a run that reaches one is
//! [`CallError::Unsupported`]. There is no fallback to the TypeScript
//! reference. Executions never suspend on a host request yet, so there are no tokens,
//! `resume` or `cancel`.

#![forbid(unsafe_code)]

mod entries;
mod error;
mod program;
mod value;

pub use error::{CallError, LoadError, Unestablished};
pub use program::{Execution, Program, Progress, Signature, load};
pub use telos_runtime::Int;
pub use value::{Family, HostValue};
