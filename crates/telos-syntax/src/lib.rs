//! Telos syntax: lexer, spanned AST and parser, a port of the TypeScript reference
//! (`src/lexer.ts`, `src/ast.ts`, `src/parser.ts`).
//!
//! ```
//! use telos_core::Source;
//! use telos_syntax::{ast::Decl, parse};
//!
//! let source = Source::new("main.telos", "fn main() {\n  1 + 2\n}\n").unwrap();
//! let program = parse(&source).unwrap();
//! let Decl::Fn(main) = &program.decls[0] else { unreachable!() };
//! assert_eq!(main.name.name, "main");
//! assert_eq!(source.slice(main.body.span), Some("{\n  1 + 2\n}"));
//!
//! let bad = Source::new("bad.telos", "fn main() { 1 +\n}").unwrap();
//! let error = parse(&bad).unwrap_err();
//! assert_eq!(error.render(&bad), "bad.telos:2:1: error[syntax]: Unexpected '}'");
//! ```
//!
//! - [`parse`] (or [`parse_with`]) turns a [`Source`](telos_core::Source) into an
//!   [`ast::Program`] or the first error as a [`Diagnostic`](telos_core::Diagnostic)
//!   with [`Phase::Syntax`](telos_core::Phase::Syntax).
//! - [`ast`] is the tree the checker and the runtime consume. Every node has a byte
//!   span; its module documentation lists what the parser desugars.
//! - [`lexer`] exposes the tokens for tools such as highlighters.
//! - [`dump`] renders a tree in the format the TypeScript parity tests compare.
//!
//! Messages and error positions match the reference, so a syntax error renders the
//! same from both implementations. Parsing does no name resolution or type checking.

#![forbid(unsafe_code)]

use telos_core::Code;

/// The syntax tree, defined in [`telos_ir::ast`] so that the runtime needs no parser.
pub use telos_ir::ast;
pub mod dump;
pub mod layout;
pub mod lexer;
pub mod library;
mod parser;
pub mod prelude;

pub use parser::{DEFAULT_MAX_DEPTH, ParseOptions, parse, parse_module_with, parse_with};

/// The code of every lexical and syntax error but one, as the TypeScript CLI prints
/// them (`error[syntax]`).
pub const SYNTAX: Code = Code::new("syntax");

/// Nesting deeper than [`ParseOptions::max_depth`]. The reference has no such limit
/// (it overflows the JavaScript stack instead), so this code is the Rust crate's own.
pub const NESTING_TOO_DEEP: Code = Code::new("nesting-too-deep");
