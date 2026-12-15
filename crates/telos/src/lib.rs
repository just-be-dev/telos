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
//!    an incomplete report is [`LoadError::Incomplete`], never run with guesses. So is
//!    a program that declares effects and writes an explicit `requires` row, because
//!    the checker does not check rows yet ([`Unestablished::RequirementRows`]);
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
//! Effects, handlers, machines and requirement inference live on other branches. Until
//! they land, an entry is run only if its requirement row is *proven* empty (see
//! [`Requirements`]); anything else is [`CallError::Unsupported`], as is a run that
//! reaches an unimplemented construct. There is no fallback to the TypeScript
//! reference. Executions never suspend on a host request yet, so there are no tokens,
//! `resume` or `cancel`.

#![forbid(unsafe_code)]

mod entries;
mod error;
mod program;
mod value;

pub use entries::Requirements;
pub use error::{CallError, LoadError, Unestablished};
pub use program::{Execution, Program, Progress, REQUIREMENTS_UNKNOWN, Signature, load};
pub use telos_runtime::Int;
pub use value::{Family, HostValue};
