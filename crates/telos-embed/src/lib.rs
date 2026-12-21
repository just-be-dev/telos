//! The runtime-only Telos host API: load a checked program (an artifact
//! `telos compile` wrote, or a [`telos_ir::CheckedProgram`] in memory) and run its
//! entries with host values. It depends on `telos-core`, `telos-ir` and
//! `telos-runtime` only: no parser, no checker (`scripts/check-rust.sh` checks the
//! closure). The `telos` façade loads source through the checker and runs it with
//! this crate, so both share one host API: [`HostValue`] conversions, the
//! declared-type checks of arguments and answers, capabilities, executions and
//! tokens.
//!
//! ```
//! # fn compile(text: &str) -> Vec<u8> {
//! #     let source = telos_core::Source::new("add.telos", text).unwrap();
//! #     let loaded = telos_check::load(&source, telos_check::LoadPolicy::RequireVerified).unwrap();
//! #     telos_ir::artifact::encode(&loaded.into_checked().0).unwrap()
//! # }
//! use telos_embed::{HostValue, Program};
//!
//! // Bytes from `telos compile add.telos -o add.telos.bin`, here compiled in place.
//! let artifact = compile("fn add(a: Int, b: Int) -> Int { a + b }");
//! let program = Program::load(&artifact).unwrap();
//! let sum = program.call("add", &[HostValue::int(40), HostValue::int(2)]).unwrap();
//! assert_eq!(sum, HostValue::int(42));
//! ```
//!
//! # Loading
//!
//! [`Program::load`] decodes an artifact ([`artifact::decode`]: magic, format
//! version, size, checksum, then every tag and length, within
//! [`artifact::Limits`]) and hands the checked program to
//! `telos_runtime::Program::load_checked`. [`Program::from_checked`] skips the
//! bytes. Only a program whose completions the checker decided loads
//! ([`LoadError::Unchecked`]).
//!
//! # Trust
//!
//! The runtime does not re-check an artifact: it applies the completions and row
//! decisions recorded in it, and takes each entry's requirement row from it. Load
//! artifacts you compiled or authenticated (`docs/artifacts.md`, "Trust"). What
//! does not depend on the artifact being honest: no host access beyond the
//! capabilities the host grants (an operation of an ungranted effect ends the
//! execution with [`CallError::Host`] when it reaches the host), every argument
//! and answer checked against the declared types, and the runtime's frame and heap
//! [`Limits`] and step budgets.
//!
//! # Running
//!
//! As in the `telos` façade: [`Program::call`] runs an entry with no capabilities;
//! [`Program::start`] returns an [`Execution`] the host drives with
//! [`Execution::step`] (a budget) or [`Execution::run`]. Host requests suspend the
//! execution with a one-shot [`Token`] the host answers with [`Execution::resume`]
//! or ends with [`Execution::cancel`].
//!
//! # Diagnostics
//!
//! Runtime diagnostics carry byte spans into the program's sources, which an
//! artifact does not contain: render them with the sources if you have them
//! (`Diagnostic::render`), or report the message and code.

#![forbid(unsafe_code)]

mod conform;
mod entries;
mod error;
mod execution;
mod program;
mod value;

pub use error::{CallError, LoadError};
pub use execution::{Execution, Outstanding, Progress, Request, State, Suspension, Token};
pub use program::{Program, Signature};
pub use telos_ir::artifact;
pub use telos_runtime::{Cancel, Collection, Int, Limits, fast_stats};
pub use value::{Family, HostValue};
