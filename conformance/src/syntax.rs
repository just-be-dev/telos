//! The real [`Parser`] adapter: `telos-syntax` behind the runner's load seam.
//!
//! Loading a Telos program has two gates, and the reference's `load` ran them in
//! order: `parse`, then `buildGlobals`.
//!
//! 1. **Syntax**: lexing and parsing. A failure here is the whole load outcome: a
//!    `syntax` failure at the parser's error position.
//! 2. **Semantics**: building declarations from the tree (names bound twice, unknown
//!    effects, unreachable arms, ... reported as `runtime` failures at load). The binary
//!    uses `telos-check` here ([`crate::check::CheckedLoad`]).
//!
//! In the reference only the lexer and the parser raise `syntax` failures, but the
//! format lets building declarations raise them too ([`FailureKind::Syntax`]), so a
//! source that parses stays pending even when its case expects a `syntax` failure.
//!
//! [`SyntaxParser`] runs gate 1 for real and hands a parsed tree to a [`SemanticLoad`]
//! for gate 2. The default, [`NoSemanticLoad`], answers [`Pending`] for every source
//! that parses: a successful parse is **not** a successful load, so the runner keeps
//! the load item (and every signature and run that needs the program) pending instead
//! of passing it. Plug a real declaration builder in by implementing [`SemanticLoad`].
//!
//! # Locations
//!
//! A syntax failure crosses the seam as the diagnostic's byte [`Span`](telos_core::Span),
//! never as a line and column. [`crate::loc`] converts it, counting columns in Unicode
//! scalar values as the fixtures do. `Diagnostic::js_location` and
//! `Diagnostic::render` count UTF-16 units (the TypeScript lexer's `col`); using them
//! here would shift every column after a character outside the BMP.

use telos_core::{Diagnostic, Phase, Source};
use telos_syntax::{ParseOptions, ast};

use crate::adapter::{Component, Failed, Parser, Pending, Step};
use crate::format::FailureKind;

/// What [`NoSemanticLoad`] reports as pending for a source that parses.
pub const SEMANTIC_LOAD: &str = "semantic load (source parsed; declarations not built)";

/// Parse `source` with `options`: the parsed tree, or the first syntax error as a
/// load [`Failed`].
///
/// This is the syntax gate on its own, for a checker or runtime adapter that needs the
/// tree of a source.
///
/// # Errors
///
/// The first lexical or syntax error, converted by [`failed_of`].
pub fn parse(source: &Source, options: ParseOptions) -> Result<ast::Program, Failed> {
    telos_syntax::parse_with(source, options).map_err(|d| failed_of(&d))
}

/// A load failure from a diagnostic: `syntax` for [`Phase::Syntax`] (every code the
/// parser emits, `nesting-too-deep` included), `runtime` for [`Phase::Runtime`] and
/// [`Phase::Check`], `host` for [`Phase::Host`]. The span and message are kept as they
/// are; the runner converts the span to a fixture location.
#[must_use]
pub fn failed_of(d: &Diagnostic) -> Failed {
    let kind = match d.phase {
        Phase::Syntax => FailureKind::Syntax,
        Phase::Check | Phase::Runtime => FailureKind::Runtime,
        Phase::Host => FailureKind::Host,
    };
    Failed { kind, span: d.span, message: Some(d.message.clone()) }
}

/// Gate 2 of loading: build a program's declarations from its parsed tree.
pub trait SemanticLoad {
    /// The loaded program the runtime runs.
    type Program;

    /// Build `parsed`, the tree of `source`. Answer `Ok(Err(..))` for a load failure
    /// (the reference reports these as `runtime` failures with a location) and
    /// [`Pending`] while this is not implemented.
    fn load_parsed(
        &mut self,
        source: &Source,
        parsed: ast::Program,
    ) -> Step<Result<Self::Program, Failed>>;
}

/// No declaration builder yet: every source that parses is pending.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoSemanticLoad;

impl SemanticLoad for NoSemanticLoad {
    /// The parsed tree; never produced, since every load is pending.
    type Program = ast::Program;

    fn load_parsed(&mut self, _: &Source, _: ast::Program) -> Step<Result<ast::Program, Failed>> {
        Err(Pending::new(Component::Parser, SEMANTIC_LOAD))
    }
}

/// The `telos-syntax` parser followed by a [`SemanticLoad`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SyntaxParser<S = NoSemanticLoad> {
    /// Options for the syntax gate.
    pub options: ParseOptions,
    /// The semantic gate.
    pub semantics: S,
}

impl SyntaxParser {
    /// The syntax gate with the default options and no semantic gate.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl<S> SyntaxParser<S> {
    /// The same syntax gate followed by `semantics`.
    #[must_use]
    pub fn with_semantics<T>(self, semantics: T) -> SyntaxParser<T> {
        SyntaxParser { options: self.options, semantics }
    }
}

impl<S: SemanticLoad> Parser for SyntaxParser<S> {
    type Program = S::Program;

    fn load(&mut self, source: &Source) -> Step<Result<S::Program, Failed>> {
        match parse(source, self.options) {
            Err(failed) => Ok(Err(failed)),
            Ok(parsed) => self.semantics.load_parsed(source, parsed),
        }
    }

    /// Link the graph ([`crate::modules::link`]), then hand the linked program to the
    /// semantic gate like a parsed one. A linking error is the load outcome: `syntax`
    /// for a parse error in any module, `runtime` for resolution and name errors.
    fn load_modules(
        &mut self,
        source: &Source,
        modules: &[(String, Source)],
    ) -> Step<Result<S::Program, Failed>> {
        let linked = match crate::modules::link(source, modules) {
            Ok(linked) => linked,
            Err(rejected) => return Ok(Err(crate::modules::rejection(&rejected))),
        };
        let sources = linked.sources;
        Ok(self.semantics.load_parsed(source, linked.program)?.map_err(|mut f| {
            f.span = crate::modules::entry_span(&sources, f.span);
            f
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loc::loc_of_span;

    fn src(text: &str) -> Source {
        Source::new("t.telos", text).expect("small source")
    }

    #[test]
    fn a_source_that_parses_is_pending_not_loaded() {
        let pending = SyntaxParser::new().load(&src("fn main() {\n  1\n}\n"));
        let Err(p) = pending else { panic!("a parse must not count as a load: {pending:?}") };
        assert_eq!(p, Pending::new(Component::Parser, SEMANTIC_LOAD));
    }

    #[test]
    fn a_syntax_error_is_the_load_outcome() {
        let s = src("fn main() { 1 +\n}");
        let Ok(Err(f)) = SyntaxParser::new().load(&s) else { panic!("expected a failure") };
        assert_eq!(f.kind, FailureKind::Syntax);
        assert_eq!(f.message.as_deref(), Some("Unexpected '}'"));
        let loc = loc_of_span(&s, f.span.expect("located"));
        assert_eq!((loc.line, loc.col), (2, 1));
    }

    #[test]
    fn columns_after_astral_characters_count_scalar_values() {
        // "𝄞" is one scalar, two UTF-16 units: the reference's raw `col` is one more.
        let s = src("fn main() {\n  \"𝄞\" )\n}");
        let Ok(Err(f)) = SyntaxParser::new().load(&s) else { panic!("expected a failure") };
        let span = f.span.expect("located");
        let loc = loc_of_span(&s, span);
        assert_eq!((loc.line, loc.col), (2, 7));
        let d = telos_syntax::parse(&s).expect_err("fails");
        assert_eq!(d.js_location(&s), Some((2, 8)));
    }

    #[test]
    fn a_semantic_gate_receives_the_tree() {
        struct Count;
        impl SemanticLoad for Count {
            type Program = usize;
            fn load_parsed(&mut self, _: &Source, p: ast::Program) -> Step<Result<usize, Failed>> {
                Ok(Ok(p.decls.len()))
            }
        }
        let mut parser = SyntaxParser::new().with_semantics(Count);
        assert_eq!(parser.load(&src("fn a() {\n  1\n}\nfn b() {\n  2\n}\n")), Ok(Ok(2)));
    }
}
