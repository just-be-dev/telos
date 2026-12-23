//! Telos Bindings: the framework behind `telos bind`, which turns a checked Telos
//! program's host contract into code a host application compiles against.
//!
//! The pieces, in the order `telos bind` uses them:
//!
//! - [`model`]: the host contract (`docs/host-contract.md`, version 1) as typed,
//!   validated data, decoded from its JSON. Generators see the document, never the
//!   checker, so they depend on no compiler crate.
//! - [`generator`]: the [`Generator`] trait a target implements, its [`Input`] and
//!   [`Bindings`], and the [`Registry`] of targets compiled into the binary.
//! - [`names`]: the naming and escaping policy every target follows.
//! - [`output`]: the manifest, the overwrite and staleness rules, and writing.
//! - [`canonical`]: canonical JSON and the digests behind fingerprints.
//! - [`outline`]: the `outline` target, a Markdown description of the host surface.
//!
//! A target is a type implementing [`Generator`], usually in a crate of its own
//! (`telos-bindgen-typescript`), registered in the `telos` binary's registry. See
//! `docs/telos-bind.md`.

pub mod canonical;
pub mod compat;
pub mod generator;
pub mod model;
pub mod names;
pub mod outline;
pub mod output;

pub use generator::{
    Bindings, GenerateError, GeneratedFile, Generator, Input, OptionSpec, Options, Program,
    Registry, RegistryError, RelPath, SourceFile, generate, header,
};
pub use model::{Contract, ContractError};
pub use outline::Outline;
pub use output::{Manifest, Plan, plan};
