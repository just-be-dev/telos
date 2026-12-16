//! Runs the portable conformance corpus (`conformance/cases`, format
//! `telos-conformance/1`) against a Rust implementation of Telos.
//!
//! - [`format`](mod@format): serde types for case files, strict, with [`format::Case::validate`].
//! - [`corpus`]: finding and reading cases and their sources.
//! - [`extensions`]: the extension corpus (`conformance/extensions`): its index of README
//!   bullets, feature selection, and pending programs that are not cases yet.
//! - [`host`]: host checks: the documented scenarios of pending programs, run by a
//!   [`HostAdapter`] with a machine-readable [`HostState`]; [`durable`] is the
//!   `telos-journal` adapter ([`JournalHost`]).
//! - [`adapter`]: the seam an implementation plugs into, as a [`Parser`], a [`Checker`]
//!   and a [`Runtime`]; any operation may answer [`Pending`].
//! - [`syntax`]: the real parser adapter: `telos-syntax` as the syntax gate of loading,
//!   with a pluggable semantic gate ([`SemanticLoad`]).
//! - [`check`](mod@check): `telos-check` as the [`Checker`] and as the semantic load gate
//!   ([`CheckedLoad`]): a checker rejection is a static load rejection.
//! - [`runtime`](mod@runtime): the `telos` façade as the [`Runtime`] ([`TelosRuntime`]):
//!   checked programs run with exact host value conversion; what the façade cannot run
//!   yet is pending.
//! - [`runner`]: one [`Verdict`] per expectation (load, check, signature, run), with its
//!   tier, and a [`Summary`] that keeps legacy divergences apart from normative failures.
//! - [`loc`]: the one conversion from byte spans to fixture locations (columns count
//!   Unicode scalar values).
//! - [`compare`]: normative and informative comparison with JSON-path mismatches.
//! - [`cli`]: the `telos-conformance` command, reusable with another adapter.
//!
//! See `conformance/README.md` for usage and how to plug in an implementation.

pub mod adapter;
pub mod check;
pub mod cli;
pub mod compare;
pub mod corpus;
pub mod durable;
pub mod extensions;
pub mod files;
pub mod format;
pub mod host;
pub mod loc;
pub mod modules;
pub mod runner;
pub mod runtime;
pub mod spec;
pub mod syntax;

pub use adapter::{
    CheckDiagnostic, CheckReport, Checker, Component, Failed, Implementation, NoChecker, NoParser,
    NoRuntime, Parser, Pending, Returned, Runtime, State, Step,
};
pub use check::{CheckedLoad, TelosChecker, checked_parser};
pub use compare::{Mismatch, Strictness};
pub use durable::JournalHost;
pub use host::{HostAdapter, HostState, NoHost};
pub use runner::{
    CaseReport, Item, LoadLocations, Policy, Settings, Subject, Summary, Tally, Verdict, run_all,
    run_all_with, run_case, run_case_with,
};
pub use runtime::TelosRuntime;
pub use syntax::{NoSemanticLoad, SemanticLoad, SyntaxParser};
