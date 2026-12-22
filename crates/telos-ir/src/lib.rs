//! The executable checked representation of Telos programs: the boundary between
//! the compile side (`telos-syntax` parses, `telos-check` checks and elaborates) and
//! the runtime (`telos-runtime`), which depends on this crate and `telos-core` only.
//!
//! - [`ast`]: the spanned tree. The parser produces it, the checker elaborates it,
//!   and the runtime lowers it to its node table at load.
//! - [`elaboration`]: the checker's completion and row decisions (§8.3.2, §5.8.1).
//! - [`CheckedProgram`]: an elaborated tree with those decisions and each entry's
//!   requirement row; `telos_check::Loaded::into_checked` produces one and
//!   `telos_runtime::Program::load_checked` runs it.
//! - [`library`], [`prelude`]: names and declarations both sides agree on.
//!
//! ```
//! use telos_ir::ast::Program;
//! use telos_ir::{CheckedProgram, Completion, Insertion, Target, Wrap};
//!
//! let tail = Insertion { span: telos_core::Span::new(4, 9), wrap: Wrap::Ok, target: Target::Value };
//! let checked = CheckedProgram::new(Program { decls: Vec::new() }, Completion::Checked(vec![tail]));
//! assert_eq!(checked.completion(), &Completion::Checked(vec![tail]));
//! assert!(checked.requirements("main").is_empty());
//! ```

#![forbid(unsafe_code)]

pub mod artifact;
pub mod ast;
mod checked;
pub mod elaboration;
pub mod fixed;
pub mod int;
pub mod library;
pub mod prelude;

pub use checked::CheckedProgram;
pub use elaboration::{Completion, Insertion, RowArg, Rows, Target, Wrap};
pub use fixed::{FixedInt, FixedOp, Widths};
