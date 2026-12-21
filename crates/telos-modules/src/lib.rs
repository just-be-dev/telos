//! Static module graphs (spec §11.5): host-defined resolution and loading, then
//! linking into one program the checker and runtime take as they take one file.
//!
//! - [`ModuleGraph`]: a resumable state machine that asks its host to resolve
//!   specifiers to canonical [`ModuleId`]s and to load their sources, accepting
//!   answers in any order (an async host answers across awaits). It deduplicates
//!   requests, bounds the graph ([`Limits`]) and answers `std/` paths itself, from
//!   the standard library compiled into this crate ([`STD_MODULES`], [`STD_VERSION`]).
//! - [`load_graph`]: drive a graph to completion with a synchronous [`ModuleHost`],
//!   such as [`MemoryHost`] or the CLI's file-system host.
//! - [`ModuleGraph::link`]: reject cycles, unresolved paths and name errors, and link
//!   the modules into one [`telos_syntax::ast::Program`] with a [`telos_core::SourceMap`]
//!   for diagnostics ([`Linked`]).
//!
//! Nothing here reads files or runs code: importing evaluates nothing (§11.5). See
//! `docs/module-loading.md` for the design and the JS host contract.

#![forbid(unsafe_code)]

use telos_core::Code;

mod graph;
mod link;
mod std_lib;

pub use graph::{
    AnswerError, Limits, Loaded, MemoryHost, ModuleGraph, ModuleHost, ModuleId, Request, Ticket,
    load_graph, load_graph_with, load_graph_with_references,
};
pub use link::{Declaration, Linked, Rejected, Role};
pub use std_lib::{
    MODULES as STD_MODULES, StdModule, VERSION as STD_VERSION, module as std_module,
};

/// The host could not resolve an import's path.
pub const UNRESOLVED_MODULE: Code = Code::new("unresolved-module");
/// The host resolved a module but could not supply its source.
pub const MODULE_LOAD_FAILED: Code = Code::new("module-load-failed");
/// The host refused to let the program import a module (a policy, not a missing
/// file): [`ModuleGraph::denied`].
pub const MODULE_DENIED: Code = Code::new("module-denied");
/// Imports form a cycle (rejected in this revision, §11.5).
pub const IMPORT_CYCLE: Code = Code::new("import-cycle");
/// The graph exceeds [`Limits`].
pub const TOO_MANY_MODULES: Code = Code::new("too-many-modules");
/// An import or qualified name names a member the module does not declare.
pub const UNKNOWN_MEMBER: Code = Code::new("unknown-member");
/// An import or qualified name names a member that is not `pub`.
pub const PRIVATE_MEMBER: Code = Code::new("private-member");
/// One name bound twice in a module (by declarations or imports).
pub const DUPLICATE_BINDING: Code = Code::new("duplicate-binding");
/// Constructing or matching another module's opaque type.
pub const OPAQUE_TYPE: Code = Code::new("opaque-type");
/// A name a module neither declares nor imports, though another module declares it.
/// The checker's code for unknown names.
pub const UNKNOWN_NAME: Code = Code::new("unknown-name");
