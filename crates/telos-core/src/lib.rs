//! Shared foundation of the Rust implementation of Telos.
//!
//! Every other Telos crate depends on this one, and it depends on none of them:
//!
//! - [`source`]: source text, byte [`Span`]s and the [`LineIndex`] that turns byte
//!   offsets into UTF-8 and JavaScript (UTF-16) positions.
//! - [`diagnostic`]: stable, phase-tagged [`Diagnostic`]s with kebab-case [`Code`]s and a
//!   rendering that matches the TypeScript reference (`file:line:col: severity[code]: message`).
//! - [`source_map`]: several sources in one span space (a module graph), rendering each
//!   span against the source it falls in.
//! - [`token`]: one-shot [`Token`]s for suspended host work (spec §10, "Suspend" and
//!   "Complete"): each token completes once; duplicate and stale completions fail.
//!
//! Nothing in this crate knows Telos syntax, types or values. It builds for native
//! targets and for `wasm32-unknown-unknown` with no dependencies.

#![forbid(unsafe_code)]

pub mod diagnostic;
pub mod source;
pub mod source_map;
pub mod token;

pub use diagnostic::{Code, Diagnostic, Phase, Severity};
pub use source::{LineIndex, Position, Source, SourceTooLarge, Span};
pub use source_map::SourceMap;
pub use token::{Token, TokenError, TokenTable};
