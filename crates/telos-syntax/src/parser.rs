//! Recursive-descent parser, a port of `src/parser.ts`.
//!
//! The parser stops at the first error, as the reference does, and reports it with
//! the reference's message at the reference's position. Nesting is bounded by
//! [`ParseOptions::max_depth`] so that no input overflows the native or Wasm stack,
//! and so that consumers may walk the tree recursively.

use std::collections::HashSet;

use telos_core::{Diagnostic, Phase, Source, Span};

use crate::ast::*;
use crate::layout::LayoutRole;
use crate::lexer::{InterpPiece, Keyword, Symbol, Token, TokenKind, tokenize};
use crate::{NESTING_TOO_DEEP, SYNTAX};

/// What one `error` declaration declares.
enum ErrorDecls {
    One(ErrorDecl),
    /// A named set, with the members a grouped set declares.
    Set(ErrorSetDecl, Vec<ErrorDecl>),
}

/// The default for [`ParseOptions::max_depth`].
///
/// At this depth, parsing needs at most about 400 KiB of stack in an optimized build
/// (the default Wasm stack is 1 MiB) and about 1 MiB unoptimized; the tests check
/// that every nested construct parses at the limit within 2 MiB.
pub const DEFAULT_MAX_DEPTH: u32 = 256;

/// Settings for [`parse_with`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParseOptions {
    /// The deepest nesting accepted. Every nested expression, block, pattern and
    /// type counts one level, and so does every operator, call, member access, `!`,
    /// pipe stage, `given` or `?` applied to an operand, since each adds a level to
    /// the tree. A tree from a successful parse is never deeper than about this many
    /// nodes, so code that walks it recursively needs stack for that depth only.
    pub max_depth: u32,
    /// Added to every span: where this source starts in the span space of a module
    /// graph ([`telos_core::SourceMap`]). 0 for a program on its own.
    pub base: u32,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self { max_depth: DEFAULT_MAX_DEPTH, base: 0 }
    }
}

impl ParseOptions {
    /// These options with spans starting at `base`.
    #[must_use]
    pub const fn at_base(mut self, base: u32) -> Self {
        self.base = base;
        self
    }
}

/// Parse a whole script with the default options.
///
/// # Errors
///
/// The first lexical or syntax error, as a [`Phase::Syntax`] diagnostic with code
/// [`SYNTAX`] (or [`NESTING_TOO_DEEP`] past the depth limit) and a span whose start is
/// the reference's error position.
pub fn parse(source: &Source) -> Result<Program, Diagnostic> {
    parse_with(source, ParseOptions::default())
}

/// Parse a whole script.
///
/// # Errors
///
/// As [`parse`].
pub fn parse_with(source: &Source, options: ParseOptions) -> Result<Program, Diagnostic> {
    let module = parse_module_with(source, options)?;
    if let Some(import) = module.imports.first() {
        return Err(syntax_error(
            "An import needs a module host: load the program as a module graph (spec \u{a7}11.5)",
            import.span,
        ));
    }
    Ok(module.program)
}

/// Parse a whole source file as a module (spec \u{a7}11.5): its imports, declarations and
/// their visibility. [`parse_with`] accepts the same text but rejects imports.
///
/// # Errors
///
/// As [`parse`].
pub fn parse_module_with(source: &Source, options: ParseOptions) -> Result<Module, Diagnostic> {
    parse_module_inner(source, options, false).map(|(module, _, _)| module)
}

/// Parse once with token roles enabled for source-preserving tooling.
pub(crate) fn parse_layout(source: &Source) -> PResult<(Module, Vec<Token>, Vec<LayoutRole>)> {
    parse_module_inner(source, ParseOptions::default(), true)
}

fn parse_module_inner(
    source: &Source,
    options: ParseOptions,
    layout: bool,
) -> PResult<(Module, Vec<Token>, Vec<LayoutRole>)> {
    let base = options.base;
    let shift = |span: Span| Span::new(span.start + base, span.end + base);
    if base.checked_add(source.len()).is_none() {
        return Err(syntax_error("The module graph is larger than 4 GiB", Span::empty(0)));
    }
    let mut tokens = tokenize(source).map_err(|mut d| {
        d.span = d.span.map(shift);
        d
    })?;
    if base != 0 {
        for token in &mut tokens {
            token.span = shift(token.span);
            if let TokenKind::Interp(pieces) = &mut token.kind {
                for piece in pieces.iter_mut() {
                    if let InterpPiece::Path(names) = piece {
                        for (_, span) in names.iter_mut() {
                            *span = shift(*span);
                        }
                    }
                }
            }
        }
    }
    parse_tokens(source, options, tokens, layout)
}

/// Reparse the same lexemes and spans with different newline flags (used to
/// compare full ASTs without confusing source-location changes with syntax).
pub(crate) fn reparse(source: &Source, tokens: Vec<Token>) -> PResult<Module> {
    parse_tokens(source, ParseOptions::default(), tokens, false).map(|(module, _, _)| module)
}

fn parse_tokens(
    source: &Source,
    options: ParseOptions,
    tokens: Vec<Token>,
    layout: bool,
) -> PResult<(Module, Vec<Token>, Vec<LayoutRole>)> {
    let base = options.base;
    let roles = if layout { vec![LayoutRole::Plain; tokens.len()] } else { Vec::new() };
    let mut parser = Parser {
        source,
        base,
        tokens,
        roles,
        pos: 0,
        label: None,
        prev_end: base,
        depth: 0,
        max_depth: options.max_depth,
        grouped: HashSet::new(),
        header: Header::None,
        trailing: HashSet::new(),
    };
    let module = parser.module()?;
    Ok((module, parser.tokens, parser.roles))
}

type PResult<T> = Result<T, Diagnostic>;

fn syntax_error(message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::error(Phase::Syntax, SYNTAX, message).with_span(span)
}

/// The capitalized form of a machine name, the name of its inline effect.
fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

struct Parser<'s> {
    source: &'s Source,
    /// [`ParseOptions::base`]: token spans are shifted by it.
    base: u32,
    tokens: Vec<Token>,
    /// Empty during ordinary parsing. Rewritten on each consumption, including after lookahead.
    roles: Vec<LayoutRole>,
    pos: usize,
    // Bracketed field names are scoped to the enclosing declaration.
    label: Option<Ident>,
    /// End of the last consumed token: the end of the node being finished.
    prev_end: u32,
    depth: u32,
    max_depth: u32,
    /// Spans of parenthesized calls, which a pipe calls as a whole.
    grouped: HashSet<Span>,
    /// Parsing the header of a `while`, `for` or `match`, outside any
    /// bracket: a `{` after a call ends the header instead of starting a
    /// trailing closure (spec §3.1.1).
    header: Header,
    /// Spans of calls written with a trailing closure, which must stay their last
    /// argument: a `<|` or `<-` stage cannot append after it.
    trailing: HashSet<Span>,
}

/// Where an expression is parsed, for trailing closures (spec §3.1.1).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Header {
    /// Anywhere a trailing closure may follow a call.
    None,
    /// The header of a `while` or `for`: a `{` after a call starts the body.
    Block,
    /// The scrutinee of a `match`: a `{` after a call starts the arms.
    Match,
}

// Keep the callable ABI positional. A structured parameter receives one
// argument and destructures it once, before any user statements run.
#[derive(Default)]
struct Parameters {
    params: Vec<Param>,
    prefix: Vec<Stmt>,
}

fn binding_names<'a>(p: &'a Pattern, out: &mut Vec<&'a Ident>) {
    match &p.kind {
        PatternKind::Bind(id) => out.push(id),
        PatternKind::Alias { pattern, name, .. } => {
            binding_names(pattern, out);
            out.push(name);
        }
        PatternKind::Tuple(items)
        | PatternKind::Ctor { args: items, .. }
        | PatternKind::Request { args: items, .. } => {
            for item in items {
                binding_names(item, out);
            }
        }
        PatternKind::Record { fields, rest } => {
            for f in fields {
                if let Some(p) = &f.pattern {
                    binding_names(p, out);
                } else {
                    out.push(&f.name);
                }
            }
            out.extend(rest.iter().filter(|id| id.name != "_"));
        }
        // The checker verifies that every alternative binds the same names.
        PatternKind::Or(alts) => {
            if let Some(first) = alts.first() {
                binding_names(first, out);
            }
        }
        PatternKind::Wild | PatternKind::Lit(_) | PatternKind::Range { .. } => {}
    }
}

fn variable(name: &Ident) -> Expr {
    Expr { kind: ExprKind::Var(name.name.clone()), span: name.span }
}

impl Parameters {
    fn push(&mut self, pattern: Pattern, ty: Option<Type>, span: Span) {
        let name = match &pattern.kind {
            PatternKind::Bind(id) => id.clone(),
            PatternKind::Wild => Ident { name: "_".into(), span: pattern.span },
            _ => {
                let name =
                    Ident { name: format!("#pattern{}", self.params.len()), span: pattern.span };
                let init = variable(&name);
                self.prefix.push(Stmt {
                    span: pattern.span,
                    kind: StmtKind::LetPattern { pattern, init },
                });
                name
            }
        };
        self.params.push(Param { name, ty, span });
    }

    fn install(self, requires: &Option<Requires>, body: &mut Vec<Stmt>) -> PResult<Vec<Param>> {
        let mut seen = HashSet::new();
        for param in &self.params {
            if param.name.as_str() != "_" && !seen.insert(param.name.as_str()) {
                return Err(syntax_error(
                    format!("{} is bound twice in the parameters", param.name.name),
                    param.name.span,
                ));
            }
        }
        if !self.prefix.is_empty() {
            let mut names = Vec::new();
            for stmt in &self.prefix {
                if let StmtKind::LetPattern { pattern, .. } = &stmt.kind {
                    binding_names(pattern, &mut names);
                }
            }
            for name in names {
                if !seen.insert(name.as_str()) {
                    return Err(syntax_error(
                        format!("{} is bound twice in the parameters", name.name),
                        name.span,
                    ));
                }
                if requires
                    .iter()
                    .flat_map(|r| r.bindings.iter().flatten())
                    .any(|id| id.name == name.name)
                {
                    return Err(syntax_error(
                        "Requirement binding duplicates a parameter",
                        name.span,
                    ));
                }
            }
            body.splice(..0, self.prefix);
        }
        Ok(self.params)
    }
}

/// The header of an `impl`, before its body.
struct ImplHead {
    kind: ImplKind,
    start: Span,
    name: Ident,
    type_params: Vec<Ident>,
    params: Parameters,
    effect: Ident,
    effect_args: Vec<Type>,
    requires: Option<Requires>,
}

/// The made-up name of an unnamed `impl`: `impl Effect#offset`, which no program
/// can write, so distinct unnamed implementations never collide.
fn made_up_name(effect: &Ident, keyword: Span) -> Ident {
    Ident { name: format!("impl {}#{}", effect.name, keyword.start), span: keyword }
}

impl Parser<'_> {
    // --- token helpers -------------------------------------------------------

    fn peek_at(&self, offset: usize) -> &Token {
        let last = self.tokens.len() - 1;
        &self.tokens[(self.pos + offset).min(last)]
    }

    fn peek(&self) -> &Token {
        self.peek_at(0)
    }

    fn next(&mut self) -> Token {
        self.next_as(LayoutRole::Plain)
    }

    fn next_as(&mut self, role: LayoutRole) -> Token {
        if let Some(slot) = self.roles.get_mut(self.pos) {
            *slot = role;
        }
        let token = self.peek().clone();
        if token.kind != TokenKind::Eof {
            self.pos += 1;
            self.prev_end = token.span.end;
        }
        token
    }

    /// Give the token at `pos`, already consumed, a layout role.
    fn mark(&mut self, pos: usize, role: LayoutRole) {
        if let Some(slot) = self.roles.get_mut(pos) {
            *slot = role;
        }
    }

    fn text(&self, token: &Token) -> &str {
        let span = Span::new(token.span.start - self.base, token.span.end - self.base);
        self.source.slice(span).unwrap_or("")
    }

    fn is_sym_at(&self, symbol: Symbol, offset: usize) -> bool {
        self.peek_at(offset).kind == TokenKind::Symbol(symbol)
    }

    fn is_sym(&self, symbol: Symbol) -> bool {
        self.is_sym_at(symbol, 0)
    }

    fn is_kw_at(&self, keyword: Keyword, offset: usize) -> bool {
        self.peek_at(offset).kind == TokenKind::Keyword(keyword)
    }

    fn is_kw(&self, keyword: Keyword) -> bool {
        self.is_kw_at(keyword, 0)
    }

    fn is_ident(&self) -> bool {
        self.peek().kind == TokenKind::Ident
    }

    fn is_upper_at(&self, offset: usize) -> bool {
        self.peek_at(offset).kind == TokenKind::Upper
    }

    /// An identifier spelled `word` (a contextual keyword such as `machine`).
    fn is_word(&self, word: &str) -> bool {
        self.is_ident() && self.text(self.peek()) == word
    }

    fn is_eof(&self) -> bool {
        self.peek().kind == TokenKind::Eof
    }

    fn describe(&self, token: &Token) -> String {
        match &token.kind {
            TokenKind::Eof => "end of input".into(),
            TokenKind::Str(value) => format!("string \"{value}\""),
            TokenKind::Int(value) => format!("'{value}'"),
            _ => format!("'{}'", self.text(token)),
        }
    }

    fn error_here(&self, message: impl Into<String>) -> Diagnostic {
        syntax_error(message, self.peek().span)
    }

    #[cold]
    #[inline(never)]
    fn expected(&self, what: &str) -> Diagnostic {
        self.error_here(format!("Expected {what} but found {}", self.describe(self.peek())))
    }

    fn expect_sym(&mut self, symbol: Symbol) -> PResult<Span> {
        if !self.is_sym(symbol) {
            return Err(self.expected(symbol.as_str()));
        }
        Ok(self.next().span)
    }

    fn expect_as(&mut self, symbol: Symbol, role: LayoutRole) -> PResult<Span> {
        if !self.is_sym(symbol) {
            return Err(self.expected(symbol.as_str()));
        }
        Ok(self.next_as(role).span)
    }

    fn expect_kw(&mut self, keyword: Keyword) -> PResult<Span> {
        if !self.is_kw(keyword) {
            return Err(self.expected(keyword.as_str()));
        }
        Ok(self.next().span)
    }

    fn ident_of(&self, token: &Token) -> Ident {
        Ident { name: self.text(token).to_owned(), span: token.span }
    }

    fn expect_ident(&mut self) -> PResult<Ident> {
        if !self.is_ident() {
            return Err(self.expected("ident"));
        }
        let token = self.next();
        Ok(self.ident_of(&token))
    }

    fn expect_upper(&mut self) -> PResult<Ident> {
        if !self.is_upper_at(0) {
            return Err(self.expected("upper"));
        }
        let token = self.next();
        Ok(self.ident_of(&token))
    }

    /// From `start` to the end of the last consumed token.
    fn span_from(&self, start: u32) -> Span {
        Span::new(start, self.prev_end.max(start))
    }

    fn start(&self) -> u32 {
        self.peek().span.start
    }

    /// Count one level of nesting, failing past the limit.
    fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(Diagnostic::error(
                Phase::Syntax,
                NESTING_TOO_DEEP,
                format!("Nesting is deeper than {} levels", self.max_depth),
            )
            .with_span(self.peek().span));
        }
        Ok(())
    }

    /// Run `f` one level deeper.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> PResult<T>) -> PResult<T> {
        self.enter()?;
        let result = f(self);
        self.depth -= 1;
        result
    }

    /// Run `f` with trailing closures off (`header`) or on again inside brackets.
    fn with_header<T>(
        &mut self,
        header: Header,
        f: impl FnOnce(&mut Self) -> PResult<T>,
    ) -> PResult<T> {
        let saved = std::mem::replace(&mut self.header, header);
        let result = f(self);
        self.header = saved;
        result
    }

    /// The expression in the header of a `while`, `for` or `match`.
    fn header_expression(&mut self, header: Header) -> PResult<Expr> {
        self.with_header(header, Self::expression)
    }

    fn expect_new_line(&self) -> PResult<()> {
        if !self.is_sym(Symbol::RBrace) && !self.peek().newline_before {
            return Err(self.expected_new_line());
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn expected_new_line(&self) -> Diagnostic {
        self.error_here(format!("Expected a new line but found {}", self.describe(self.peek())))
    }

    /// `( item, ... )` with an optional trailing comma, after the `(` was seen.
    fn comma_list<T>(&mut self, item: impl FnMut(&mut Self) -> PResult<T>) -> PResult<Vec<T>> {
        self.with_header(Header::None, |p| p.comma_items(item))
    }

    fn comma_items<T>(&mut self, mut item: impl FnMut(&mut Self) -> PResult<T>) -> PResult<Vec<T>> {
        self.expect_as(Symbol::LParen, LayoutRole::CallOpen)?;
        let mut items = Vec::new();
        while !self.is_sym(Symbol::RParen) {
            items.push(item(self)?);
            if !self.is_sym(Symbol::RParen) {
                self.expect_sym(Symbol::Comma)?;
            }
        }
        self.expect_sym(Symbol::RParen)?;
        Ok(items)
    }

    /// A `(` on the same line: an argument list rather than a new expression.
    fn at_same_line_paren(&self) -> bool {
        self.is_sym(Symbol::LParen) && !self.peek().newline_before
    }

    // --- declarations --------------------------------------------------------

    fn module(&mut self) -> PResult<Module> {
        let mut decls = Vec::new();
        let mut visibility = Vec::new();
        let mut imports = Vec::new();
        while !self.is_eof() {
            if !(self.peek().newline_before || decls.is_empty() && imports.is_empty()) {
                return Err(self.error_here("Expected a new line before the next declaration"));
            }
            // `pub`, `opaque` and `import` are contextual, like `error` and `machine`.
            let public = if self.is_word("pub") && !self.peek_at(1).newline_before {
                Some(self.next().span)
            } else {
                None
            };
            if self.is_word("import") {
                imports.push(self.import(public)?);
                continue;
            }
            let vis = match public {
                None if self.is_word("opaque") && self.is_word_at("type", 1) => {
                    return Err(self.error_here(
                        "An opaque type is an exported type: write pub opaque type (spec \u{a7}11.5)",
                    ));
                }
                None => Visibility::Private,
                Some(span) if self.is_word("opaque") => {
                    let opaque = self.next().span;
                    if !(self.is_word("type") && self.is_upper_at(1)) {
                        return Err(self.expected("type"));
                    }
                    Visibility::Opaque { span: span.cover(opaque) }
                }
                Some(span) => Visibility::Public { span },
            };
            let before = decls.len();
            let decl = if self.is_kw(Keyword::Effect) {
                Decl::Effect(self.effect_decl()?)
            } else if self.is_kw(Keyword::Impl) {
                Decl::Impl(self.impl_decl()?)
            } else if self.is_kw(Keyword::Let) && self.is_kw_at(Keyword::Impl, 3) {
                Decl::Impl(self.let_decl()?)
            } else if self.is_kw(Keyword::Fn) {
                Decl::Fn(self.fn_decl()?)
            // `error` and `machine` are contextual so that existing scripts may keep
            // them as ordinary names.
            } else if self.is_word("error") && self.is_upper_at(1) {
                match self.error_decl()? {
                    ErrorDecls::One(d) => Decl::Error(d),
                    ErrorDecls::Set(set, members) => {
                        decls.extend(members.into_iter().map(Decl::Error));
                        Decl::ErrorSet(set)
                    }
                }
            } else if self.is_word("machine") {
                Decl::Machine(self.machine_decl()?)
            } else if self.is_word("type") && self.is_upper_at(1) {
                Decl::Type(self.type_decl()?)
            } else {
                return Err(self.error_here(format!(
                    "Expected a declaration (effect, error, impl, machine or fn) but found {}",
                    self.describe(self.peek())
                )));
            };
            if let Some(label) = self.label.take() {
                let input = |t: &Type| match &t.kind {
                    TypeKind::Record { fields, .. } => {
                        fields.iter().any(|f| f.name.label() == Some(label.name.as_str()))
                    }
                    _ => false,
                };
                let bound = match &decl {
                    Decl::Fn(f) => f.params.iter().filter_map(|p| p.ty.as_ref()).any(input),
                    Decl::Impl(i) if i.kind == ImplKind::Canonical => {
                        i.effect_args.iter().any(input)
                    }
                    _ => false,
                };
                if !bound {
                    return Err(syntax_error(
                        "A label must be determined by a function input or canonical implementation head",
                        label.span,
                    ));
                }
            }
            decls.push(decl);
            visibility.resize(decls.len(), vis);
            debug_assert!(decls.len() > before);
        }
        Ok(Module { imports, program: Program { decls }, visibility })
    }

    /// An identifier spelled `word`, `offset` tokens ahead.
    fn is_word_at(&self, word: &str, offset: usize) -> bool {
        let token = self.peek_at(offset);
        token.kind == TokenKind::Ident && self.text(token) == word
    }

    /// `import a/b`, `import a/b as c`, `import a/b.{x, Y as Z}` (spec \u{a7}11.5), at
    /// `import`; `public` is the `pub` before it.
    fn import(&mut self, public: Option<Span>) -> PResult<Import> {
        let keyword = self.next().span;
        let start = public.unwrap_or(keyword).start;
        let mut path = vec![self.import_segment()?];
        while self.is_sym(Symbol::Slash) && !self.peek().newline_before {
            self.next_as(LayoutRole::Tight);
            path.push(self.import_segment()?);
        }
        let mut alias = None;
        let mut items = None;
        if self.is_kw(Keyword::As) && !self.peek().newline_before {
            self.next();
            alias = Some(self.expect_ident()?);
        } else if self.is_sym(Symbol::Dot) && !self.peek().newline_before {
            self.next();
            if self.is_sym(Symbol::Star) {
                return Err(self.error_here(
                    "Wildcard imports are not supported: list the names, import a.{x, y} (spec \u{a7}11.5)",
                ));
            }
            self.expect_as(Symbol::LBrace, LayoutRole::ImportOpen)?;
            let mut list = Vec::new();
            while !self.is_sym(Symbol::RBrace) {
                let upper = self.is_upper_at(0);
                let name = if upper { self.expect_upper()? } else { self.expect_ident()? };
                let alias = if self.is_kw(Keyword::As) {
                    self.next();
                    Some(if upper { self.expect_upper()? } else { self.expect_ident()? })
                } else {
                    None
                };
                list.push(ImportItem { name, alias });
                if !self.is_sym(Symbol::RBrace) {
                    self.expect_sym(Symbol::Comma)?;
                }
            }
            self.expect_as(Symbol::RBrace, LayoutRole::ImportClose)?;
            if list.is_empty() {
                return Err(syntax_error(
                    "An import list names at least one member",
                    self.span_from(start),
                ));
            }
            items = Some(list);
        }
        if !self.is_eof() && !self.peek().newline_before {
            return Err(self.expected_new_line());
        }
        Ok(Import { public, path, alias, items, span: self.span_from(start) })
    }

    /// One segment of an import path: a lower-case identifier.
    fn import_segment(&mut self) -> PResult<Ident> {
        if !self.is_ident() {
            return Err(self.expected("a module path segment"));
        }
        let token = self.next();
        Ok(self.ident_of(&token))
    }

    /// At `q.Name` or `q.r.Name`: a name qualified by a module (spec \u{a7}11.5).
    fn at_qualified(&self) -> bool {
        let mut k = 0;
        while self.peek_at(k).kind == TokenKind::Ident
            && self.is_sym_at(Symbol::Dot, k + 1)
            && !self.peek_at(k + 1).newline_before
        {
            k += 2;
        }
        k > 0 && self.is_upper_at(k)
    }

    /// `Name`, or a qualified `q.Name` whose [`Ident`] is spelled with the dots.
    fn expect_upper_path(&mut self) -> PResult<Ident> {
        if !self.at_qualified() {
            return self.expect_upper();
        }
        let start = self.start();
        let mut name = String::new();
        while self.is_ident() {
            let token = self.next();
            name.push_str(self.text(&token));
            name.push('.');
            self.next();
        }
        name.push_str(&self.expect_upper()?.name);
        Ok(Ident { name, span: self.span_from(start) })
    }

    fn effect_decl(&mut self) -> PResult<EffectDecl> {
        let start = self.expect_kw(Keyword::Effect)?;
        let name = self.expect_upper()?;
        let (type_params, keys) = self.effect_type_params()?;
        self.expect_sym(Symbol::Eq)?;
        let mut includes = Vec::new();
        let cases = self.op_cases(&name.name, Some(&mut includes))?;
        if cases.is_empty() && includes.is_empty() {
            return Err(syntax_error(
                format!("Effect {} declares no operations", name.name),
                start,
            ));
        }
        Ok(EffectDecl {
            name,
            type_params,
            keys,
            cases,
            includes,
            span: self.span_from(start.start),
        })
    }

    /// The `| Op ...` cases; `| ..Name` inclusions go to `includes`, where allowed.
    /// The `|` before the first case may be left out only when that case is on
    /// the line of the `=` (`effect E = Op -> T`); a case on its own line, and
    /// every later case, needs its own.
    fn op_cases(
        &mut self,
        effect: &str,
        mut includes: Option<&mut Vec<Include>>,
    ) -> PResult<Vec<OpCase>> {
        let mut cases: Vec<OpCase> = Vec::new();
        let mut first = true;
        let mut unmarked = None;
        loop {
            if self.is_sym(Symbol::Bar) {
                self.next_as(if first { LayoutRole::VariantFirst } else { LayoutRole::Variant });
            } else if first
                && (self.is_ident() || self.is_upper_at(0) || self.is_sym(Symbol::DotDot))
            {
                if self.peek().newline_before {
                    return Err(
                        self.error_here("An operation case on its own line starts with `|`")
                    );
                }
                unmarked = Some(self.pos);
            } else {
                break;
            }
            first = false;
            if self.is_sym(Symbol::DotDot) {
                let Some(includes) = includes.as_deref_mut() else {
                    return Err(
                        self.error_here("An inline machine effect cannot include (| ..Name)")
                    );
                };
                let start = self.next().span.start;
                let name = self.expect_upper_path()?;
                let args = self.type_args()?;
                if includes.iter().any(|i: &Include| i.name.name == name.name) {
                    return Err(syntax_error(
                        format!("{effect} includes {} twice", name.name),
                        name.span,
                    ));
                }
                includes.push(Include { name, args, span: self.span_from(start) });
                continue;
            }
            let name = self.member_name()?;
            let mut params = Vec::new();
            if self.at_same_line_paren() {
                params = self.comma_list(|p| {
                    let start = p.start();
                    // Either `name: Type` or a positional `Type`.
                    let name = if p.is_ident() && p.is_sym_at(Symbol::Colon, 1) {
                        let name = p.expect_ident()?;
                        p.next();
                        Some(name)
                    } else {
                        None
                    };
                    let ty = p.ty()?;
                    Ok(OpParam { name, ty, span: p.span_from(start) })
                })?;
            }
            let answer = if self.is_sym(Symbol::Arrow) {
                self.next();
                Some(self.ty()?)
            } else {
                None
            };
            if cases.iter().any(|c| c.name.name == name.name) {
                return Err(syntax_error(
                    format!("Duplicate operation {effect}.{}", name.name),
                    name.span,
                ));
            }
            let span = self.span_from(name.span.start);
            cases.push(OpCase { name, params, answer, span });
        }
        if let Some(pos) = unmarked {
            self.mark(pos, LayoutRole::VariantName);
        }
        Ok(cases)
    }

    /// `error Name(fields)`, a named set `error Name = A | ..Set` or a group
    /// `error Name { A(fields) B }` (§8.5).
    fn error_decl(&mut self) -> PResult<ErrorDecls> {
        let start = self.next().span.start; // `error`
        let name = self.expect_upper()?;
        if self.is_sym(Symbol::Eq) && !self.peek().newline_before {
            self.next();
            let unmarked = if self.is_sym(Symbol::Bar) {
                self.next_as(LayoutRole::VariantFirst);
                None
            } else {
                Some(self.pos)
            };
            let mut members = Vec::new();
            loop {
                let spread = self.is_sym(Symbol::DotDot);
                if spread {
                    self.next();
                }
                members.push(ErrorSetMember { name: self.expect_upper_path()?, spread });
                if !self.is_sym(Symbol::Bar) {
                    break;
                }
                self.next_as(LayoutRole::Variant);
            }
            if let Some(pos) = unmarked {
                self.mark(pos, LayoutRole::VariantName);
            }
            let span = self.span_from(start);
            let set = ErrorSetDecl { name, members, grouped: false, span };
            return Ok(ErrorDecls::Set(set, Vec::new()));
        }
        if self.is_sym(Symbol::LBrace) && !self.peek().newline_before {
            let open = self.next_as(LayoutRole::BlockOpen).span;
            let mut errors = Vec::new();
            while !self.is_sym(Symbol::RBrace) {
                if self.is_eof() {
                    return Err(self.error_here("Unterminated error group"));
                }
                let member_start = self.start();
                let member = self.expect_upper()?;
                let fields =
                    if self.at_same_line_paren() { self.param_list()? } else { Vec::new() };
                errors.push(ErrorDecl { name: member, fields, span: self.span_from(member_start) });
                self.expect_new_line()?;
            }
            self.expect_as(Symbol::RBrace, LayoutRole::BlockClose)?;
            if errors.is_empty() {
                return Err(syntax_error(format!("Error group {} is empty", name.name), open));
            }
            let members = errors
                .iter()
                .map(|e| ErrorSetMember { name: e.name.clone(), spread: false })
                .collect();
            let span = self.span_from(start);
            return Ok(ErrorDecls::Set(
                ErrorSetDecl { name, members, grouped: true, span },
                errors,
            ));
        }
        let fields = if self.at_same_line_paren() { self.param_list()? } else { Vec::new() };
        Ok(ErrorDecls::One(ErrorDecl { name, fields, span: self.span_from(start) }))
    }

    // --- type declarations (spec §2.3) ---------------------------------------

    /// `type Name<T, ...> = Type` or `type Name<T, ...> = Ctor(T, ...) | ..Union<X>`.
    fn type_decl(&mut self) -> PResult<TypeDecl> {
        let start = self.next().span.start; // `type`
        let name = self.expect_upper()?;
        let mut params = Vec::new();
        if self.is_sym(Symbol::Lt) {
            self.next_as(LayoutRole::GenericOpen);
            while !self.is_sym(Symbol::Gt) {
                params.push(self.expect_upper()?);
                if !self.is_sym(Symbol::Gt) {
                    self.expect_sym(Symbol::Comma)?;
                }
            }
            self.expect_as(Symbol::Gt, LayoutRole::GenericClose)?;
        }
        self.expect_sym(Symbol::Eq)?;
        let body = if self.is_sym(Symbol::Bar) || self.at_alternatives(0) {
            TypeBody::Union(self.alternatives()?)
        } else {
            TypeBody::Alias(self.ty()?)
        };
        Ok(TypeDecl { name, params, body, span: self.span_from(start) })
    }

    /// Whether the tokens `k` ahead can only start alternatives, never a type, so
    /// that no `|` is needed to tell the two apart: `..Union`, `Ctor(` or `Ctor |`.
    /// A single `Ctor` is a type name; as an alternative it is written `| Ctor`.
    fn at_alternatives(&self, k: usize) -> bool {
        self.is_sym_at(Symbol::DotDot, k)
            || (self.is_upper_at(k)
                && (self.is_sym_at(Symbol::Bar, k + 1)
                    || (self.is_sym_at(Symbol::LParen, k + 1)
                        && !self.peek_at(k + 1).newline_before)))
    }

    /// The `|` of the first alternative, optional where [`Self::at_alternatives`]
    /// holds and that alternative is on the line of the `=`. Returns the position of
    /// a first alternative written without it, to mark once it is parsed.
    fn first_bar(&mut self) -> PResult<Option<usize>> {
        if self.is_sym(Symbol::Bar) {
            self.next_as(if self.at_alternatives(1) {
                LayoutRole::VariantFirst
            } else {
                LayoutRole::VariantOnly
            });
            return Ok(None);
        }
        if self.peek().newline_before {
            return Err(self.error_here("An alternative on its own line starts with `|`"));
        }
        Ok(Some(self.pos))
    }

    /// The `|` before a later alternative, if there is one.
    fn next_bar(&mut self) -> bool {
        let bar = self.is_sym(Symbol::Bar);
        if bar {
            self.next_as(LayoutRole::Variant);
        }
        bar
    }

    fn alternatives(&mut self) -> PResult<Vec<Alternative>> {
        let unmarked = self.first_bar()?;
        let mut alternatives = vec![self.alternative()?];
        while self.next_bar() {
            alternatives.push(self.alternative()?);
        }
        if let Some(pos) = unmarked {
            self.mark(pos, LayoutRole::VariantName);
        }
        Ok(alternatives)
    }

    fn alternative(&mut self) -> PResult<Alternative> {
        if self.is_sym(Symbol::DotDot) {
            self.next();
            return Ok(Alternative::Spread(self.ty()?));
        }
        let name = self.expect_upper()?;
        let fields = if self.at_same_line_paren() {
            self.comma_list(|p| {
                let start = p.start();
                let name = if p.is_ident() && p.is_sym_at(Symbol::Colon, 1) {
                    let name = p.expect_ident()?;
                    p.next();
                    Some(name)
                } else {
                    None
                };
                let ty = p.ty()?;
                Ok(OpParam { name, ty, span: p.span_from(start) })
            })?
        } else {
            Vec::new()
        };
        let span = self.span_from(name.span.start);
        Ok(Alternative::Ctor { name, fields, span })
    }

    // --- machines (spec §6.5) ------------------------------------------------

    fn machine_decl(&mut self) -> PResult<MachineDecl> {
        let start = self.next().span; // `machine`
        if !self.is_ident() {
            return Err(self.error_here(format!(
                "A machine needs a lower-case name, found {}",
                self.describe(self.peek())
            )));
        }
        let name = self.expect_ident()?;
        if !self.is_sym(Symbol::LParen) {
            return Err(self.error_here(format!(
                "machine {0} needs a parameter list; write {0}() for none",
                name.name
            )));
        }
        let params = self.binding_params()?;
        let mut effect = None;
        let mut requires = None;
        if self.is_kw(Keyword::For) {
            self.next();
            effect = Some(self.expect_upper_path()?);
            requires = self.requirements()?;
        }
        self.expect_as(Symbol::LBrace, LayoutRole::BlockOpen)?;
        let mut inline_effect = None;
        if self.is_kw(Keyword::Effect) {
            let keyword = self.next().span;
            if let Some(effect) = &effect {
                return Err(syntax_error(
                    format!(
                        "machine {} implements {1}; drop `for {1}` or the inline `effect =`",
                        name.name, effect.name
                    ),
                    keyword,
                ));
            }
            let inline_name = Ident { name: capitalize(&name.name), span: keyword };
            self.expect_sym(Symbol::Eq)?;
            let cases = self.op_cases(&inline_name.name, None)?;
            if cases.is_empty() {
                return Err(syntax_error(
                    format!("machine {} declares no operations", name.name),
                    keyword,
                ));
            }
            effect = Some(inline_name.clone());
            inline_effect = Some(EffectDecl {
                name: inline_name,
                type_params: Vec::new(),
                keys: 0,
                cases,
                includes: Vec::new(),
                span: self.span_from(keyword.start),
            });
        }
        let Some(effect) = effect else {
            return Err(self.error_here(format!(
                "machine {} needs `for Effect` or an inline `effect =` declaration",
                name.name
            )));
        };
        if !(self.is_word("state") && self.is_sym_at(Symbol::Eq, 1)) {
            return Err(self.error_here(format!(
                "Expected `state =` but found {}",
                self.describe(self.peek())
            )));
        }
        self.next();
        self.next();
        let state = if self.is_sym(Symbol::Bar) || self.at_alternatives(0) {
            let unmarked = self.first_bar()?;
            let mut cases: Vec<StateCase> = Vec::new();
            loop {
                let case = self.expect_upper()?;
                if cases.iter().any(|c| c.name.name == case.name) {
                    return Err(syntax_error(format!("Duplicate state {}", case.name), case.span));
                }
                let fields =
                    if self.at_same_line_paren() { self.param_list()? } else { Vec::new() };
                let span = self.span_from(case.span.start);
                cases.push(StateCase { name: case, fields, span });
                if !self.next_bar() {
                    break;
                }
            }
            if let Some(pos) = unmarked {
                self.mark(pos, LayoutRole::VariantName);
            }
            MachineState::Cases(cases)
        } else {
            MachineState::Type(self.ty()?)
        };
        let mut init = Vec::new();
        while !self.is_word("initial") || self.is_sym_at(Symbol::Eq, 1) {
            // A clause (`_, Op` or `State, Op`) or a group (`State {`) before `initial`.
            let clause_ahead = self.is_sym(Symbol::Underscore)
                || (self.is_upper_at(0)
                    && (self.is_sym_at(Symbol::Comma, 1)
                        || self.is_sym_at(Symbol::Bar, 1)
                        || self.is_sym_at(Symbol::LBrace, 1)
                        || self.is_kw_at(Keyword::As, 1)));
            if self.is_sym(Symbol::RBrace) || self.is_eof() || clause_ahead {
                return Err(
                    self.error_here(format!("machine {} needs an `initial` state", name.name))
                );
            }
            self.statement(&mut init)?;
            self.expect_new_line()?;
        }
        self.next();
        let initial = self.expression()?;
        self.expect_new_line()?;
        let mut clauses = Vec::new();
        while !self.is_sym(Symbol::RBrace) {
            if self.is_eof() {
                return Err(self.error_here(format!("Unterminated machine {}", name.name)));
            }
            // Each item starts on its own line, so `initial` ends at its line.
            self.machine_item(&mut clauses)?;
            self.expect_new_line()?;
        }
        self.expect_as(Symbol::RBrace, LayoutRole::BlockClose)?;
        if clauses.is_empty() {
            return Err(syntax_error(format!("machine {} has no clauses", name.name), start));
        }
        let params = params.install(&requires, &mut init)?;
        Self::bind_requirements(&requires, &params, &mut init)?;
        Ok(MachineDecl {
            name,
            params,
            effect,
            inline_effect,
            requires,
            state,
            init,
            initial,
            clauses,
            span: self.span_from(start.start),
        })
    }

    /// One machine item: a paired clause `P1 | P2, Op(p, ...) => body`, or a clause
    /// group `P1 | P2 { Op(p, ...) => body ... }`, which expands in place to one
    /// paired clause per group clause (spec §6.5). After the state pattern, `,`
    /// chooses a paired clause and `{` a group.
    fn machine_item(&mut self, clauses: &mut Vec<MachineClause>) -> PResult<()> {
        let start = self.start();
        let state = self.pattern()?;
        if self.is_sym(Symbol::Comma) {
            self.next();
            let (op, patterns, _) = self.operation_head(false)?;
            let body = self.expression()?;
            let span = self.span_from(start);
            clauses.push(MachineClause { state, op, patterns, body, span, group: None });
            return Ok(());
        }
        if !self.is_sym(Symbol::LBrace) {
            return Err(self.error_here(format!(
                "Expected ',' (a clause) or '{{' (a clause group) after the state pattern, found {}",
                self.describe(self.peek())
            )));
        }
        let open = self.expect_as(Symbol::LBrace, LayoutRole::BlockOpen)?;
        if self.is_sym(Symbol::RBrace) {
            return Err(syntax_error("A clause group needs at least one clause", open));
        }
        let first = clauses.len();
        while !self.is_sym(Symbol::RBrace) {
            if self.is_eof() {
                return Err(self.error_here("Unterminated clause group"));
            }
            let clause_start = self.peek().span;
            match self.group_clause_form() {
                Some(Symbol::LBrace) => {
                    return Err(syntax_error("Clause groups cannot be nested", clause_start));
                }
                Some(Symbol::Comma) if self.group_has_continuation() => {}
                Some(Symbol::Comma) => {
                    return Err(syntax_error(
                        "A group clause takes no state pattern; the group's head is its state",
                        clause_start,
                    ));
                }
                _ => {}
            }
            let (op, patterns, _) = self.operation_head(false)?;
            let body = self.expression()?;
            let span = self.span_from(clause_start.start);
            clauses.push(MachineClause {
                state: state.clone(),
                op,
                patterns,
                body,
                span,
                group: None,
            });
            self.expect_new_line()?;
        }
        self.expect_as(Symbol::RBrace, LayoutRole::BlockClose)?;
        let group = self.span_from(start);
        for clause in &mut clauses[first..] {
            clause.group = Some(group);
        }
        Ok(())
    }

    fn group_has_continuation(&self) -> bool {
        let mut depth = 0;
        for k in 0.. {
            let token = self.peek_at(k);
            if token.kind == TokenKind::Eof || (k > 0 && token.newline_before) {
                return false;
            }
            match token.kind {
                TokenKind::Symbol(Symbol::LParen) => depth += 1,
                TokenKind::Symbol(Symbol::RParen) => depth -= 1,
                TokenKind::Symbol(Symbol::Comma) if depth == 0 => {
                    return matches!(
                        self.peek_at(k + 1).kind,
                        TokenKind::Ident | TokenKind::Symbol(Symbol::Underscore)
                    ) && self.is_sym_at(Symbol::FatArrow, k + 2);
                }
                _ => {}
            }
        }
        false
    }

    /// Scan the rest of a group clause's head: `=>`, `{` or `,` at paren depth 0.
    fn group_clause_form(&self) -> Option<Symbol> {
        let mut depth = 0i32;
        for k in 0.. {
            let token = self.peek_at(k);
            if token.kind == TokenKind::Eof || (k > 0 && token.newline_before) {
                return None;
            }
            match token.kind {
                TokenKind::Symbol(Symbol::LParen) => depth += 1,
                TokenKind::Symbol(Symbol::RParen) => depth -= 1,
                TokenKind::Symbol(s @ (Symbol::FatArrow | Symbol::LBrace | Symbol::Comma))
                    if depth == 0 =>
                {
                    return Some(s);
                }
                _ => {}
            }
        }
        None
    }

    /// `Op(p, ...) =>` (or `, k =>` in an impl). The argument patterns may
    /// carry `as`; the operation pattern as a whole is a request, not a value, and
    /// may not (spec §2.3.6).
    fn operation_head(&mut self, in_impl: bool) -> PResult<(Ident, Vec<Pattern>, Option<Ident>)> {
        if !self.is_upper_at(0) && !self.is_ident() {
            return Err(self.error_here(format!(
                "Expected an operation but found {}",
                self.describe(self.peek())
            )));
        }
        let op = self.member_name()?;
        let patterns =
            if self.at_same_line_paren() { self.comma_list(Self::pattern)? } else { Vec::new() };
        if self.is_kw(Keyword::As) {
            return Err(self.error_here(format!(
                "An operation pattern cannot take `as`; alias its arguments instead, as in {}(x as y)",
                op.name
            )));
        }
        let mut resume = None;
        if self.is_sym(Symbol::Comma) {
            if !in_impl {
                return Err(self.error_here(
                    "A machine clause cannot take an explicit continuation; its value is the transition",
                ));
            }
            self.next();
            resume = Some(if self.is_sym(Symbol::Underscore) {
                let token = self.next();
                self.ident_of(&token)
            } else {
                self.expect_ident()?
            });
        }
        self.expect_sym(Symbol::FatArrow)?;
        Ok((op, patterns, resume))
    }

    // Only a canonical head can match a row. Keep ordinary type syntax
    // unambiguous, including nested record and callable types.
    fn structural_head(&mut self, params: &[Ident]) -> PResult<(Vec<Type>, RowPattern)> {
        self.expect_as(Symbol::Lt, LayoutRole::GenericOpen)?;
        let start = self.expect_sym(Symbol::LBrace)?.start;
        let name = self.field_label()?;
        self.expect_as(Symbol::LParen, LayoutRole::CallOpen)?;
        let payload = self.expect_upper()?;
        self.expect_sym(Symbol::RParen)?;
        let member = if self.is_sym(Symbol::Arrow) {
            self.next();
            RowMember::Operation(self.expect_upper()?)
        } else {
            RowMember::Constructor
        };
        let rest = if self.is_sym(Symbol::Comma) {
            self.next();
            self.expect_sym(Symbol::DotDot)?;
            Some(self.expect_upper()?)
        } else {
            None
        };
        self.expect_sym(Symbol::RBrace)?;
        let alias = if self.is_kw(Keyword::As) {
            self.next();
            Some(self.expect_upper()?)
        } else {
            None
        };
        self.expect_as(Symbol::Gt, LayoutRole::GenericClose)?;
        let mut used = HashSet::new();
        let answer = match &member {
            RowMember::Operation(a) => Some(a),
            _ => None,
        };
        for id in std::iter::once(&payload).chain(answer).chain(&rest) {
            if !params.iter().any(|p| p.name == id.name) || !used.insert(&id.name) {
                return Err(syntax_error(
                    "Row binders must be distinct declared type parameters",
                    id.span,
                ));
            }
        }
        if let Some(id) = &alias
            && params.iter().any(|p| p.name == id.name)
        {
            return Err(syntax_error("A whole-row alias must be fresh", id.span));
        }
        let ty = Type { span: payload.span, kind: TypeKind::Name { name: payload, args: vec![] } };
        let kind = TypeKind::Record { fields: vec![FieldType { name, ty }], rest };
        Ok((
            vec![Type { kind, span: self.span_from(start) }],
            RowPattern { payload_requirements: vec![], hidden: Default::default(), member, alias },
        ))
    }

    /// A module-level `impl`: `impl name<T>(params) for Effect<Args> { ... }`, or the
    /// canonical `impl<T> Effect<Args> requires R { ... }` (spec §5.6).
    fn impl_decl(&mut self) -> PResult<ImplDecl> {
        let start = self.expect_kw(Keyword::Impl)?;
        let named = self.is_ident();
        if !named {
            let type_params = self.type_params()?;
            let effect = self.expect_upper_path()?;
            let (effect_args, row) = if self.is_sym(Symbol::Lt)
                && self.is_sym_at(Symbol::LBrace, 1)
                && self.is_sym_at(Symbol::LBracket, 2)
                && self.is_sym_at(Symbol::LParen, 5)
            {
                let (args, row) = self.structural_head(&type_params)?;
                (args, Some(Box::new(row)))
            } else {
                let mut alias = None;
                let args = self.type_args_inner(Some(&mut alias))?;
                if let Some(a) = &alias {
                    if !matches!(args.as_slice(),[Type{kind:TypeKind::Record{fields,..},..}] if fields.iter().any(|f| f.name.label().is_some()))
                    {
                        return Err(syntax_error(
                            "Only a structural row head can bind an alias",
                            a.span,
                        ));
                    }
                    if type_params.iter().any(|p| p.name == a.name) {
                        return Err(syntax_error("A whole-row alias must be fresh", a.span));
                    }
                }
                (
                    args,
                    alias.map(|a| {
                        Box::new(RowPattern {
                            payload_requirements: vec![],
                            hidden: Default::default(),
                            member: RowMember::Field,
                            alias: Some(a),
                        })
                    }),
                )
            };
            let requires = self.requirements()?;
            let name = made_up_name(&effect, start);
            let mut d = self.impl_rest(ImplHead {
                kind: ImplKind::Canonical,
                start,
                name,
                type_params,
                params: Parameters::default(),
                effect,
                effect_args,
                requires,
            })?;
            d.row = row;
            return Ok(d);
        }
        let name = self.expect_ident()?;
        let type_params = self.type_params()?;
        let params = self.binding_params()?;
        self.expect_kw(Keyword::For)?;
        let effect = self.expect_upper_path()?;
        let effect_args = self.type_args()?;
        let requires = self.requirements()?;
        self.impl_rest(ImplHead {
            kind: ImplKind::Named,
            start,
            name,
            type_params,
            params,
            effect,
            effect_args,
            requires,
        })
    }

    /// A module-level `let name = impl ...`: an installer bound to an immutable name
    /// (spec §6.1.6). Only an implementation expression is accepted as the
    /// initializer of a module-level `let`.
    fn let_decl(&mut self) -> PResult<ImplDecl> {
        let start = self.expect_kw(Keyword::Let)?;
        let name = self.expect_ident()?;
        self.expect_sym(Symbol::Eq)?;
        if !self.is_kw(Keyword::Impl) {
            return Err(self.error_here(
                "A module-level let accepts only an implementation expression (impl ... { ... }) in this prototype",
            ));
        }
        let mut decl = self.impl_expr()?;
        decl.kind = ImplKind::Named;
        decl.name = name;
        decl.span = self.span_from(start.start);
        Ok(decl)
    }

    /// `impl Effect<Args> { ... }` or `impl<T>(params) for Effect<Args> { ... }` in
    /// expression position (spec §6.1.5, §6.1.7).
    fn impl_expr(&mut self) -> PResult<ImplDecl> {
        let start = self.expect_kw(Keyword::Impl)?;
        let type_params = self.type_params()?;
        let (params, effect, effect_args) = if self.is_sym(Symbol::LParen) {
            let params = self.binding_params()?;
            self.expect_kw(Keyword::For)?;
            let effect = self.expect_upper_path()?;
            (params, effect, self.type_args()?)
        } else {
            if !type_params.is_empty() {
                return Err(self.error_here(
                    "A generic implementation expression takes a parameter list: impl<T>(params) for Effect<T> { ... }",
                ));
            }
            let effect = self.expect_upper_path()?;
            (Parameters::default(), effect, self.type_args()?)
        };
        let name = made_up_name(&effect, start);
        self.impl_rest(ImplHead {
            kind: ImplKind::Expression,
            start,
            name,
            type_params,
            params,
            effect,
            effect_args,
            requires: None,
        })
    }

    /// The `{ spreads setup clauses completion }` of an `impl`.
    fn impl_rest(&mut self, head: ImplHead) -> PResult<ImplDecl> {
        let display = match head.kind {
            ImplKind::Named => head.name.name.clone(),
            _ => format!("impl {}", head.effect.name),
        };
        self.expect_as(Symbol::LBrace, LayoutRole::BlockOpen)?;
        let mut spreads: Vec<Ident> = Vec::new();
        let mut init = Vec::new();
        let mut clauses = Vec::new();
        let mut completion: Option<Completion> = None;
        while !self.is_sym(Symbol::RBrace) {
            if self.is_sym(Symbol::DotDot) {
                if !clauses.is_empty() || completion.is_some() {
                    return Err(self.error_here(format!(
                        "A spread (..name) in {display} must come before its first clause"
                    )));
                }
                self.next();
                // `..base` spreads a parameter; `..Effect` (or `..q.Effect`) the outer
                // default (§6.1.2).
                let name = if self.is_upper_at(0) || self.at_qualified() {
                    self.expect_upper_path()?
                } else {
                    self.expect_ident()?
                };
                if spreads.iter().any(|s| s.name == name.name) {
                    return Err(syntax_error(
                        format!("{display} spreads {} twice", name.name),
                        name.span,
                    ));
                }
                spreads.push(name);
            } else if self.at_completion_start() {
                let clause_start = self.start();
                if completion.is_some() {
                    return Err(self.error_here(format!(
                        "{display} has more than one completion clause return(...) =>"
                    )));
                }
                self.next();
                self.expect_as(Symbol::LParen, LayoutRole::CallOpen)?;
                let pattern = self.pattern()?;
                self.expect_sym(Symbol::RParen)?;
                self.expect_sym(Symbol::FatArrow)?;
                let body = self.expression()?;
                let span = self.span_from(clause_start);
                completion = Some(Completion { pattern, body, span });
            } else if self.at_clause_start() {
                let clause_start = self.start();
                let (op, patterns, resume) = self.operation_head(true)?;
                let body = self.expression()?;
                let span = self.span_from(clause_start);
                clauses.push(Clause { op, patterns, resume, body, span });
            } else {
                if (self.is_upper_at(0) || self.is_ident()) && self.at_reverse_conditional(1) {
                    return Err(syntax_error(
                        "Guards are allowed on match arms only, not on operation clauses",
                        self.peek_at(1).span,
                    ));
                }
                if !clauses.is_empty() || completion.is_some() {
                    return Err(self.error_here(
                        "Only operation clauses may follow the first clause of an impl",
                    ));
                }
                self.statement(&mut init)?;
            }
            if !self.is_sym(Symbol::RBrace) && !self.peek().newline_before {
                return Err(self.error_here(format!(
                    "Expected a new line but found {}",
                    self.describe(self.peek())
                )));
            }
        }
        self.expect_as(Symbol::RBrace, LayoutRole::BlockClose)?;
        let ImplHead { kind, start, name, type_params, params, effect, effect_args, requires } =
            head;
        let params = params.install(&requires, &mut init)?;
        Self::bind_requirements(&requires, &params, &mut init)?;
        Self::bind_label(&type_params, &params, effect_args.iter(), &mut init)?;
        Ok(ImplDecl {
            row: None,
            kind,
            name,
            type_params,
            params,
            effect,
            effect_args,
            requires,
            spreads,
            init,
            clauses,
            completion,
            span: self.span_from(start.start),
        })
    }

    /// A completion clause starts with `return(...) =>` (provisional syntax, §13.1);
    /// a `return` statement in setup is never followed by `=>`.
    fn at_completion_start(&self) -> bool {
        if !self.is_kw(Keyword::Return) || !self.is_sym_at(Symbol::LParen, 1) {
            return false;
        }
        let mut depth = 0i32;
        let mut k = 1;
        loop {
            match self.peek_at(k).kind {
                TokenKind::Eof => return false,
                TokenKind::Symbol(Symbol::LParen) => depth += 1,
                TokenKind::Symbol(Symbol::RParen) => {
                    depth -= 1;
                    if depth == 0 {
                        return self.is_sym_at(Symbol::FatArrow, k + 1);
                    }
                }
                _ => {}
            }
            k += 1;
        }
    }

    /// A clause starts with `Op =>`, `Op, k`, `Op(...) =>` or `Op(...), k`.
    fn at_clause_start(&self) -> bool {
        if !self.is_upper_at(0) && !self.is_ident() {
            return false;
        }
        let mut k = 1;
        if self.is_sym_at(Symbol::LParen, k) {
            let mut depth = 0i32;
            loop {
                let token = self.peek_at(k);
                match token.kind {
                    TokenKind::Eof => return false,
                    TokenKind::Symbol(Symbol::LParen) => depth += 1,
                    TokenKind::Symbol(Symbol::RParen) => {
                        depth -= 1;
                        if depth == 0 {
                            k += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                k += 1;
            }
        }
        // `as` is not valid here; operation_head reports it.
        self.is_sym_at(Symbol::FatArrow, k)
            || self.is_sym_at(Symbol::Comma, k)
            || self.is_kw_at(Keyword::As, k)
    }

    // --- patterns ------------------------------------------------------------

    // pattern      = alternatives
    // alternatives = aliased { "|" aliased }
    // aliased      = base [ "as" identifier ]   (`as` binds tighter than `|`)
    fn pattern(&mut self) -> PResult<Pattern> {
        self.enter()?;
        let start = self.start();
        let first = self.aliased_pattern()?;
        let pattern = if self.is_sym(Symbol::Bar) { self.or_pattern(start, first)? } else { first };
        self.depth -= 1;
        Ok(pattern)
    }

    #[inline(never)]
    fn or_pattern(&mut self, start: u32, first: Pattern) -> PResult<Pattern> {
        let mut alternatives = vec![first];
        while self.is_sym(Symbol::Bar) {
            self.next();
            alternatives.push(self.aliased_pattern()?);
        }
        Ok(Pattern { kind: PatternKind::Or(alternatives), span: self.span_from(start) })
    }

    fn aliased_pattern(&mut self) -> PResult<Pattern> {
        let start = self.start();
        let pattern = self.base_pattern()?;
        if !self.is_kw(Keyword::As) {
            return Ok(pattern);
        }
        self.alias_pattern(start, pattern)
    }

    #[inline(never)]
    fn alias_pattern(&mut self, start: u32, pattern: Pattern) -> PResult<Pattern> {
        let as_span = self.next().span;
        if !self.is_ident() {
            return Err(self.error_here(format!(
                "Expected a lower-case name after `as` but found {}",
                self.describe(self.peek())
            )));
        }
        let name = self.expect_ident()?;
        let kind = PatternKind::Alias { pattern: Box::new(pattern), name, as_span };
        Ok(Pattern { kind, span: self.span_from(start) })
    }

    #[inline(never)]
    fn contextual_base_pattern(&mut self) -> PResult<Pattern> {
        let start = self.next_as(LayoutRole::ConstructorDot).span.start;
        let name = self.expect_upper()?;
        let args =
            if self.at_same_line_paren() { self.comma_list(Self::pattern)? } else { Vec::new() };
        Ok(Pattern { kind: PatternKind::Ctor { name, args }, span: self.span_from(start) })
    }

    fn base_pattern(&mut self) -> PResult<Pattern> {
        match self.peek().kind {
            TokenKind::Symbol(Symbol::Dot) => self.contextual_base_pattern(),
            TokenKind::Upper => self.ctor_pattern(),
            TokenKind::Ident if self.at_qualified() => self.ctor_pattern(),
            TokenKind::Symbol(Symbol::LParen) => self.tuple_pattern(),
            TokenKind::Symbol(Symbol::LBrace) => self.record_pattern(),
            _ => self.atom_pattern(),
        }
    }

    /// `{ name, id: p, ..rest }` (spec §2.3.2).
    #[inline(never)]
    fn record_pattern(&mut self) -> PResult<Pattern> {
        let start = self.next().span.start;
        let mut fields = Vec::new();
        let mut rest = None;
        while !self.is_sym(Symbol::RBrace) {
            if self.is_sym(Symbol::DotDot) {
                self.next();
                rest = Some(if self.is_sym(Symbol::Underscore) {
                    Ident { name: "_".into(), span: self.next().span }
                } else {
                    self.expect_ident()?
                });
                break;
            }
            let name = self.field_label()?;
            let pattern = if self.is_sym(Symbol::Colon) {
                self.next();
                Some(self.pattern()?)
            } else {
                None
            };
            if name.label().is_some() && pattern.is_none() {
                return Err(syntax_error(
                    "A polymorphic label needs a binding after ':'",
                    name.span,
                ));
            }
            fields.push(FieldPattern { name, pattern });
            if !self.is_sym(Symbol::RBrace) {
                self.expect_sym(Symbol::Comma)?;
            }
        }
        if self.is_sym(Symbol::Comma) {
            self.next();
        }
        self.expect_sym(Symbol::RBrace)?;
        Ok(Pattern { kind: PatternKind::Record { fields, rest }, span: self.span_from(start) })
    }

    fn ctor_pattern(&mut self) -> PResult<Pattern> {
        let name = self.expect_upper_path()?;
        let name_start = name.span.start;
        // `Effect.Op(...)`: a request pattern (spec §5.9.1).
        let request = self.is_sym(Symbol::Dot) && !self.peek().newline_before;
        let op = if request {
            self.next();
            Some(self.member_name()?)
        } else {
            None
        };
        let args =
            if self.at_same_line_paren() { self.comma_list(Self::pattern)? } else { Vec::new() };
        let kind = match op {
            Some(op) => PatternKind::Request { effect: name, op, args },
            None => PatternKind::Ctor { name, args },
        };
        Ok(Pattern { kind, span: self.span_from(name_start) })
    }

    fn tuple_pattern(&mut self) -> PResult<Pattern> {
        let start = self.next().span.start;
        let mut items = Vec::new();
        while !self.is_sym(Symbol::RParen) {
            items.push(self.pattern()?);
            if !self.is_sym(Symbol::RParen) {
                self.expect_sym(Symbol::Comma)?;
            }
        }
        self.expect_sym(Symbol::RParen)?;
        // `()` is the unit pattern: an empty tuple pattern. `(P)` only groups.
        if items.len() == 1 {
            return Ok(items.remove(0));
        }
        Ok(Pattern { kind: PatternKind::Tuple(items), span: self.span_from(start) })
    }

    #[inline(never)]
    fn atom_pattern(&mut self) -> PResult<Pattern> {
        let token =
            if self.is_sym(Symbol::Minus) { self.next_as(LayoutRole::Prefix) } else { self.next() };
        let kind = match &token.kind {
            TokenKind::Symbol(Symbol::Underscore) => PatternKind::Wild,
            TokenKind::Ident => PatternKind::Bind(self.ident_of(&token)),
            TokenKind::Int(value) => PatternKind::Lit(Literal::Int(value.clone())),
            TokenKind::Str(value) => PatternKind::Lit(Literal::Str(value.to_string())),
            TokenKind::Keyword(Keyword::True) => PatternKind::Lit(Literal::Bool(true)),
            TokenKind::Keyword(Keyword::False) => PatternKind::Lit(Literal::Bool(false)),
            TokenKind::Symbol(Symbol::Minus) if matches!(self.peek().kind, TokenKind::Int(_)) => {
                let TokenKind::Int(value) = self.next().kind else { unreachable!("checked above") };
                PatternKind::Lit(Literal::Int(value.negated()))
            }
            _ => {
                return Err(syntax_error(
                    format!("Unsupported pattern {}", self.describe(&token)),
                    token.span,
                ));
            }
        };
        let kind = if self.is_sym(Symbol::DotDot) && !self.peek().newline_before {
            self.range_pattern(kind)?
        } else {
            kind
        };
        Ok(Pattern { kind, span: self.span_from(token.span.start) })
    }

    /// `start..end` after the pattern `start` (spec §2.3.7): both bounds integer
    /// literals, optionally negative.
    #[inline(never)]
    fn range_pattern(&mut self, start: PatternKind) -> PResult<PatternKind> {
        let PatternKind::Lit(Literal::Int(start)) = start else {
            return Err(self.error_here(
                "A range pattern's bounds must be integer literals, as in 1..3 or -5..-1",
            ));
        };
        self.next_as(LayoutRole::Range);
        let negative = self.is_sym(Symbol::Minus);
        if negative {
            self.next_as(LayoutRole::Prefix);
        }
        let TokenKind::Int(end) = &self.peek().kind else {
            return Err(self.error_here(format!(
                "A range pattern's bounds must be integer literals, as in 1..3 or -5..-1, but found {}",
                self.describe(self.peek())
            )));
        };
        let end = if negative { end.negated() } else { end.clone() };
        self.next();
        if self.is_sym(Symbol::DotDot) && !self.peek().newline_before {
            return Err(self.error_here("Range patterns do not chain"));
        }
        Ok(PatternKind::Range { start, end })
    }

    // --- functions, requirements and parameters -------------------------------

    fn fn_decl(&mut self) -> PResult<FnDecl> {
        let start = self.expect_kw(Keyword::Fn)?;
        let name = self.expect_ident()?;
        let type_params = self.type_params()?;
        let params = self.binding_params()?;
        let ret = self.return_type()?;
        let requires = self.requirements()?;
        let mut body = self.block()?;
        let params = params.install(&requires, &mut body.stmts)?;
        Self::bind_requirements(&requires, &params, &mut body.stmts)?;
        Self::bind_label(
            &type_params,
            &params,
            params.iter().filter_map(|p| p.ty.as_ref()),
            &mut body.stmts,
        )?;
        Ok(FnDecl {
            name,
            type_params,
            params,
            ret,
            requires,
            body,
            span: self.span_from(start.start),
        })
    }

    /// `<A, B>` after a function name: its type parameters (spec §5.9.1 writes
    /// `fn answer<A>(request: Effect<Directory, A>) -> A`). Lowercase parameters must bind record labels.
    fn type_params(&mut self) -> PResult<Vec<Ident>> {
        if !self.is_sym(Symbol::Lt) {
            return Ok(Vec::new());
        }
        self.next_as(LayoutRole::GenericOpen);
        let mut out = Vec::new();
        loop {
            out.push(self.member_name()?);
            if !self.is_sym(Symbol::Comma) {
                break;
            }
            self.next();
        }
        self.expect_as(Symbol::Gt, LayoutRole::GenericClose)?;
        Ok(out)
    }

    /// `<K, ... -> D, ...>` after an effect name (spec §5.6.6): its type parameters
    /// and how many of them are keys. Without `->`, every parameter is a key; with it,
    /// both sides are non-empty.
    fn effect_type_params(&mut self) -> PResult<(Vec<Ident>, usize)> {
        if !self.is_sym(Symbol::Lt) {
            return Ok((Vec::new(), 0));
        }
        self.next_as(LayoutRole::GenericOpen);
        let mut out = Vec::new();
        let mut keys = None;
        loop {
            if self.is_sym(Symbol::Arrow) {
                let arrow = self.next().span;
                if keys.is_some() {
                    return Err(syntax_error(
                        "An effect's type parameters have at most one `->` between its key and its determined parameters (spec §5.6.6)",
                        arrow,
                    ));
                }
                if out.is_empty() {
                    return Err(syntax_error(
                        "Determined type parameters need at least one key parameter before `->` (spec §5.6.6)",
                        arrow,
                    ));
                }
                keys = Some(out.len());
            }
            out.push(self.expect_upper()?);
            if self.is_sym(Symbol::Comma) {
                self.next();
                continue;
            }
            if self.is_sym(Symbol::Arrow) {
                continue;
            }
            break;
        }
        self.expect_as(Symbol::Gt, LayoutRole::GenericClose)?;
        let keys = keys.unwrap_or(out.len());
        Ok((out, keys))
    }

    fn return_type(&mut self) -> PResult<Option<Type>> {
        if !self.is_sym(Symbol::Arrow) {
            return Ok(None);
        }
        self.next();
        let start = self.start();
        let payload = self.ty()?;
        if !self.is_sym(Symbol::DotDot) {
            return Ok(Some(payload));
        }
        // `-> B ..R ..S`: full computation rows around the payload (spec §5.8.1).
        let mut rows = Vec::new();
        while self.is_sym(Symbol::DotDot) {
            self.next();
            rows.push(self.expect_upper_path()?);
        }
        let kind = TypeKind::Full { payload: Box::new(payload), rows };
        Ok(Some(Type { kind, span: self.span_from(start) }))
    }

    fn requirements(&mut self) -> PResult<Option<Requires>> {
        if !self.is_kw(Keyword::Requires) {
            return Ok(None);
        }
        let start = self.next().span.start;
        let mut args: Vec<Vec<Type>> = Vec::new();
        let mut spreads: Vec<Ident> = Vec::new();
        let mut bindings: Vec<Option<Ident>> = Vec::new();
        let effects = if self.is_sym(Symbol::Underscore) {
            self.next();
            None
        } else {
            let grouped = self.is_sym(Symbol::LBrace);
            if grouped {
                self.next();
            }
            let mut names: Vec<Ident> = Vec::new();
            let mut keys = std::collections::HashMap::new();
            while !grouped || !self.is_sym(Symbol::RBrace) {
                if self.is_sym(Symbol::DotDot) {
                    self.next();
                    let row = self.expect_upper()?;
                    if !spreads.iter().any(|r| r.name == row.name) {
                        spreads.push(row);
                    }
                } else {
                    let binding = if self.is_ident() && self.is_sym_at(Symbol::Colon, 1) {
                        let id = self.expect_ident()?;
                        self.next();
                        if bindings.iter().flatten().any(|x| x.name == id.name) {
                            return Err(syntax_error(
                                format!("Duplicate requirement binding {}", id.name),
                                id.span,
                            ));
                        }
                        Some(id)
                    } else {
                        None
                    };
                    let pos = self.pos;
                    let name = self.expect_upper_path()?;
                    let these = self.type_args()?;
                    let key =
                        self.tokens[pos..self.pos].iter().map(|t| self.text(t)).collect::<String>();
                    let named = binding.is_some();
                    if let Some(previously_named) = keys.insert(key, named) {
                        if named || previously_named {
                            return Err(syntax_error("Duplicate requirement key", name.span));
                        }
                    } else {
                        bindings.push(binding);
                        names.push(name);
                        args.push(these);
                    }
                }
                if self.is_sym(Symbol::Bar) {
                    return Err(self.error_here(
                        "Group requirements with braces and commas: requires { A, B }",
                    ));
                }
                if !grouped || !self.is_sym(Symbol::Comma) {
                    break;
                }
                self.next();
            }
            if grouped {
                self.expect_sym(Symbol::RBrace)?;
            }
            Some(names)
        };
        Ok(Some(Requires {
            effects,
            bindings: bindings.into(),
            args: args.into(),
            spreads: spreads.into(),
            span: self.span_from(start),
        }))
    }

    /// A label is inferred from a record input. Its spelling becomes a literal
    /// in each specialization, never a runtime argument or a dynamic lookup.
    fn bind_label<'t>(
        generics: &[Ident],
        params: &[Param],
        inputs: impl Iterator<Item = &'t Type>,
        body: &mut Vec<Stmt>,
    ) -> PResult<()> {
        let mut label = None;
        for t in inputs {
            let TypeKind::Record { fields, .. } = &t.kind else { continue };
            for f in fields {
                let Some(k) = f.name.label() else { continue };
                let Some(id) = generics.iter().find(|p| p.name == k) else {
                    return Err(syntax_error(
                        format!("Undeclared label parameter {k}"),
                        f.name.span,
                    ));
                };
                if fields.len() != 1 || label.is_some_and(|prior: &Ident| prior.name != k) {
                    return Err(syntax_error(
                        "Select one label per record step, with the remaining fields in ..R",
                        f.name.span,
                    ));
                }
                label = Some(id);
            }
        }
        for id in generics {
            if id.name.starts_with(char::is_lowercase) && label != Some(id) {
                return Err(syntax_error(
                    "A lowercase parameter must select a record field with [k]",
                    id.span,
                ));
            }
        }
        if let Some(id) = label {
            let duplicate = body.iter().any(|s| match &s.kind {
                StmtKind::Let { name, .. } => name.name == id.name,
                StmtKind::LetPattern { pattern, .. } => {
                    let mut names = Vec::new();
                    binding_names(pattern, &mut names);
                    names.iter().any(|n| n.name == id.name)
                }
                _ => false,
            });
            if params.iter().any(|p| p.name.name == id.name) || duplicate {
                return Err(syntax_error("Label parameter duplicates a binding", id.span));
            }
            let span = id.span;
            let init = Expr { kind: ExprKind::Str(String::new()), span };
            body.insert(
                0,
                Stmt {
                    kind: StmtKind::Let { name: id.clone(), mutable: false, ty: None, init },
                    span,
                },
            );
        }
        Ok(())
    }

    fn bind_requirements(
        row: &Option<Requires>,
        params: &[Param],
        body: &mut Vec<Stmt>,
    ) -> PResult<()> {
        let Some(row) = row else { return Ok(()) };
        let Some(effects) = &row.effects else { return Ok(()) };
        let mut prefix = Vec::new();
        for (i, binding) in row.bindings.iter().enumerate() {
            let Some(name) = binding else { continue };
            if params.iter().any(|p| p.name.name == name.name) {
                return Err(syntax_error("Requirement binding duplicates a parameter", name.span));
            }
            let effect = effects[i].clone();
            let slot = effects[..i].iter().filter(|e| e.name == effect.name).count();
            let span = name.span;
            let init = Expr { kind: ExprKind::Incoming { effect, slot }, span };
            prefix.push(Stmt {
                kind: StmtKind::Let { name: name.clone(), mutable: false, ty: None, init },
                span,
            });
        }
        body.splice(..0, prefix);
        Ok(())
    }

    /// `<A, B>` after a type or effect name, or nothing.
    fn type_args(&mut self) -> PResult<Vec<Type>> {
        self.type_args_inner(None)
    }

    fn type_args_inner(&mut self, mut alias: Option<&mut Option<Ident>>) -> PResult<Vec<Type>> {
        let mut args = Vec::new();
        if self.is_sym(Symbol::Lt) {
            self.next_as(LayoutRole::GenericOpen);
            while !self.is_sym(Symbol::Gt) {
                args.push(self.type_union()?);
                if self.is_kw(Keyword::As)
                    && let Some(slot) = alias.take()
                {
                    self.next();
                    *slot = Some(self.expect_upper()?);
                }
                if !self.is_sym(Symbol::Gt) {
                    self.expect_sym(Symbol::Comma)?;
                }
            }
            self.expect_as(Symbol::Gt, LayoutRole::GenericClose)?;
        }
        Ok(args)
    }

    fn binding_pattern(&mut self) -> PResult<Pattern> {
        if let TokenKind::Keyword(kw) = self.peek().kind
            && !matches!(kw, Keyword::True | Keyword::False)
        {
            return Err(
                self.error_here(format!("Expected ident but found {}", self.describe(self.peek())))
            );
        }
        self.pattern()
    }

    fn binding_params(&mut self) -> PResult<Parameters> {
        let mut params = Parameters::default();
        self.comma_list(|p| {
            let start = p.start();
            let pattern = p.binding_pattern()?;
            let ty = if p.is_sym(Symbol::Colon) {
                p.next();
                Some(p.ty()?)
            } else {
                None
            };
            params.push(pattern, ty, p.span_from(start));
            Ok(())
        })?;
        Ok(params)
    }

    // Data declarations describe fields rather than binding argument values.
    fn param_list(&mut self) -> PResult<Vec<Param>> {
        self.comma_list(|p| {
            // `_` names a parameter the body ignores (provisional: audit decision P4).
            let name = if p.is_sym(Symbol::Underscore) {
                Ident { name: "_".into(), span: p.next().span }
            } else {
                p.expect_ident()?
            };
            let ty = if p.is_sym(Symbol::Colon) {
                p.next();
                Some(p.ty()?)
            } else {
                None
            };
            let span = p.span_from(name.span.start);
            Ok(Param { name, ty, span })
        })
    }

    // --- types (parsed, not checked) -----------------------------------------

    fn ty(&mut self) -> PResult<Type> {
        self.enter()?;
        let start = self.start();
        let ty = if self.is_sym(Symbol::LParen) {
            self.tuple_type()?
        } else if self.is_sym(Symbol::LBrace) {
            self.record_type()?
        } else if self.is_sym(Symbol::Underscore) {
            let span = self.next().span;
            Type { kind: TypeKind::Hole, span }
        } else if self.is_kw(Keyword::Fn) {
            self.fn_type()?
        } else {
            self.named_type()?
        };
        let ty = if self.is_sym(Symbol::Question) { self.option_suffixes(start, ty)? } else { ty };
        self.depth -= 1;
        Ok(ty)
    }

    /// `fn(A, B) -> C requires R` (spec §2.3.3); the result may carry full rows.
    #[inline(never)]
    fn fn_type(&mut self) -> PResult<Type> {
        let start = self.next().span.start;
        self.expect_as(Symbol::LParen, LayoutRole::CallOpen)?;
        let mut params = Vec::new();
        while !self.is_sym(Symbol::RParen) {
            params.push(self.ty()?);
            if !self.is_sym(Symbol::RParen) {
                self.expect_sym(Symbol::Comma)?;
            }
        }
        self.expect_sym(Symbol::RParen)?;
        let ret = self.return_type()?.map(Box::new);
        let requires = self.requirements()?;
        Ok(Type { kind: TypeKind::Fn { params, ret, requires }, span: self.span_from(start) })
    }

    fn tuple_type(&mut self) -> PResult<Type> {
        let start = self.next().span.start;
        let mut items = Vec::new();
        while !self.is_sym(Symbol::RParen) {
            items.push(self.ty()?);
            if !self.is_sym(Symbol::RParen) {
                self.expect_sym(Symbol::Comma)?;
            }
        }
        self.expect_sym(Symbol::RParen)?;
        if items.len() == 1 {
            return Ok(items.remove(0));
        }
        Ok(Type { kind: TypeKind::Tuple(items), span: self.span_from(start) })
    }

    /// `{ name: T, ..R }` (spec §2.3.2).
    #[inline(never)]
    fn field_label(&mut self) -> PResult<Ident> {
        if !self.is_sym(Symbol::LBracket) {
            return self.expect_ident();
        }
        let start = self.next().span.start;
        let id = self.member_name()?;
        self.expect_sym(Symbol::RBracket)?;
        if let Some(previous) = self.label.as_ref()
            && previous.name != id.name
        {
            return Err(syntax_error(
                format!("Expected label [{}], found [{}]", previous.name, id.name),
                id.span,
            ));
        }
        self.label.get_or_insert_with(|| id.clone());
        Ok(Ident { name: format!("[{}]", id.name), span: self.span_from(start) })
    }

    fn record_type(&mut self) -> PResult<Type> {
        let start = self.next().span.start;
        let mut fields = Vec::new();
        let mut rest = None;
        while !self.is_sym(Symbol::RBrace) {
            if self.is_sym(Symbol::DotDot) {
                self.next();
                rest = Some(self.expect_upper()?);
                if self.is_sym(Symbol::Comma) {
                    self.next();
                }
                break;
            }
            let name = self.field_label()?;
            self.expect_sym(Symbol::Colon)?;
            let ty = self.ty()?;
            fields.push(FieldType { name, ty });
            if !self.is_sym(Symbol::RBrace) {
                self.expect_sym(Symbol::Comma)?;
            }
        }
        self.expect_sym(Symbol::RBrace)?;
        Ok(Type { kind: TypeKind::Record { fields, rest }, span: self.span_from(start) })
    }

    fn named_type(&mut self) -> PResult<Type> {
        let name = self.expect_upper_path()?;
        let start = name.span.start;
        let args = self.type_args()?;
        Ok(Type { kind: TypeKind::Name { name, args }, span: self.span_from(start) })
    }

    /// `T?`, `T??`: each `?` wraps the type in `Option`.
    #[inline(never)]
    fn option_suffixes(&mut self, start: u32, mut ty: Type) -> PResult<Type> {
        let mut wraps = 0;
        while self.is_sym(Symbol::Question) {
            self.enter()?;
            wraps += 1;
            let question = self.next().span;
            let name = Ident { name: "Option".into(), span: question };
            ty =
                Type { kind: TypeKind::Name { name, args: vec![ty] }, span: self.span_from(start) };
        }
        self.depth -= wraps;
        Ok(ty)
    }

    /// `A | B` inside type arguments: error alternatives or requirement rows.
    fn type_union(&mut self) -> PResult<Type> {
        let start = self.start();
        let first = self.type_row_item()?;
        if !self.is_sym(Symbol::Bar) {
            // A row spread extends a row (`E | ..R`); alone it is no type argument.
            if matches!(first.kind, TypeKind::Spread(_)) {
                return Err(syntax_error(
                    "Row spreads are not supported by this prototype",
                    first.span,
                ));
            }
            return Ok(first);
        }
        let mut items = vec![first];
        while self.is_sym(Symbol::Bar) {
            self.next();
            items.push(self.type_row_item()?);
        }
        Ok(Type { kind: TypeKind::Union(items), span: self.span_from(start) })
    }

    fn type_row_item(&mut self) -> PResult<Type> {
        if self.is_sym(Symbol::DotDot) {
            let start = self.next().span.start;
            let name = self.expect_upper_path()?;
            return Ok(Type { kind: TypeKind::Spread(name), span: self.span_from(start) });
        }
        self.ty()
    }

    // --- records and absence (spec §2.3.1, §2.3.2, §5.3) ----------------------

    /// `{ name: ...` or `{ ..`: a record expression rather than a block.
    fn at_record(&self) -> bool {
        self.is_sym(Symbol::LBrace)
            && (self.is_sym_at(Symbol::DotDot, 1)
                || (self.is_sym_at(Symbol::LBracket, 1)
                    && self.is_sym_at(Symbol::RBracket, 3)
                    && self.is_sym_at(Symbol::Colon, 4))
                || (self.peek_at(1).kind == TokenKind::Ident
                    && (self.is_sym_at(Symbol::Colon, 2) || self.is_sym_at(Symbol::Comma, 2))))
    }

    /// `{ name: e, ..r }`, entries in source order.
    #[inline(never)]
    fn record_expr(&mut self) -> PResult<Expr> {
        self.with_header(Header::None, |p| p.nested(Self::record_entries))
    }

    fn record_entries(&mut self) -> PResult<Expr> {
        let p = self;
        let start = p.next().span.start;
        let mut entries = Vec::new();
        while !p.is_sym(Symbol::RBrace) {
            if p.is_sym(Symbol::DotDot) {
                p.next();
                entries.push(RecordEntry::Spread(p.expression()?));
            } else {
                let name = p.field_label()?;
                let value = if name.label().is_none()
                    && (p.is_sym(Symbol::Comma) || p.is_sym(Symbol::RBrace))
                {
                    variable(&name)
                } else {
                    p.expect_sym(Symbol::Colon)?;
                    p.expression()?
                };
                entries.push(RecordEntry::Field { name, value });
            }
            if !p.is_sym(Symbol::RBrace) {
                p.expect_sym(Symbol::Comma)?;
            }
        }
        p.expect_sym(Symbol::RBrace)?;
        Ok(Expr { kind: ExprKind::Record(entries), span: p.span_from(start) })
    }

    /// `name` followed by `.field` and same-line `[index]` selectors, then `=`, at the
    /// start of a statement: a place update (§5.3, §5.3.1).
    fn at_field_update(&self) -> bool {
        if !self.is_ident() {
            return false;
        }
        let mut i = 1;
        loop {
            if self.is_sym_at(Symbol::Dot, i) && self.peek_at(i + 1).kind == TokenKind::Ident {
                i += 2;
            } else if self.is_sym_at(Symbol::LBracket, i) && !self.peek_at(i).newline_before {
                // Skip to the matching `]`.
                let mut depth = 0usize;
                loop {
                    match &self.peek_at(i).kind {
                        TokenKind::Eof => return false,
                        TokenKind::Symbol(Symbol::LBracket) => depth += 1,
                        TokenKind::Symbol(Symbol::RBracket) => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                i += 1;
            } else {
                break;
            }
        }
        i > 1 && self.is_sym_at(Symbol::Eq, i)
    }

    #[inline(never)]
    fn field_update(&mut self) -> PResult<Stmt> {
        let start = self.start();
        let root = self.expect_ident()?;
        let mut path = Vec::new();
        loop {
            if self.is_sym(Symbol::Dot) {
                self.next();
                path.push(Selector::Field(self.expect_ident()?));
            } else if self.is_sym(Symbol::LBracket) {
                let (index, open) = self.nested(Self::index_brackets)?;
                path.push(Selector::Index { index, open });
            } else {
                break;
            }
        }
        self.expect_sym(Symbol::Eq)?;
        let value = self.expression()?;
        Ok(Stmt { kind: StmtKind::SetField { root, path, value }, span: self.span_from(start) })
    }

    /// `[ expression ]` of an index (§5.3.1): exactly one expression; line breaks are
    /// allowed inside. Returns the index and the `[`.
    fn index_brackets(&mut self) -> PResult<(Expr, Span)> {
        let open = self.expect_as(Symbol::LBracket, LayoutRole::IndexOpen)?;
        let index = self.with_header(Header::None, Self::expression)?;
        if self.is_sym(Symbol::Comma) {
            return Err(self.error_here(
                "An index takes exactly one expression: write `grid[r][c]`, not `grid[r, c]`",
            ));
        }
        self.expect_sym(Symbol::RBracket)?;
        Ok((index, open))
    }

    /// Two `?` with nothing between them: the `??` operator.
    fn at_coalesce(&self) -> bool {
        let (a, b) = (self.peek(), self.peek_at(1));
        a.kind == TokenKind::Symbol(Symbol::Question)
            && b.kind == TokenKind::Symbol(Symbol::Question)
            && a.span.end == b.span.start
            && !a.newline_before
    }

    /// The two construction operators share a non-associative precedence
    /// between ordinary binary expressions and right-associative fallback.
    fn at_conditional(&self) -> bool {
        self.is_sym(Symbol::Question)
            && !self.peek().newline_before
            && self.prev_end < self.start()
            && !self.at_coalesce()
    }

    fn at_reverse_conditional(&self, offset: usize) -> bool {
        self.is_sym_at(Symbol::Question, offset)
            && self.is_sym_at(Symbol::Gt, offset + 1)
            && self.peek_at(offset).span.end == self.peek_at(offset + 1).span.start
    }

    fn conditional_operator(&mut self) -> PResult<bool> {
        let reverse = self.at_reverse_conditional(0);
        let q = self.next_as(LayoutRole::Infix).span;
        if reverse {
            self.next_as(LayoutRole::Joined);
        } else if self.start() == q.end {
            return Err(syntax_error("Separate both sides of infix `?` with whitespace", q));
        }
        if self.start() == self.prev_end || self.is_eof() {
            return Err(self
                .error_here("Expected whitespace and an operand after the conditional operator"));
        }
        Ok(reverse)
    }

    #[inline(never)]
    fn conditional_tail(&mut self, start: u32, left: Expr) -> PResult<Expr> {
        self.nested(|p| {
            let reverse = p.conditional_operator()?;
            let right = p.binary(0)?;
            if p.at_conditional() {
                return Err(p.error_here("Parenthesize nested `?` or `?>` expressions"));
            }
            let (cond, value) = if reverse { (right, left) } else { (left, right) };
            // Fuse a directly paired fallback into a branch. Both arms then
            // retain tail calls and the enclosing return conversions.
            let otherwise = if p.at_coalesce() {
                p.fallback_operator()?;
                Some(Else::Block(Self::branch(p.selection()?)))
            } else {
                None
            };
            let span = p.span_from(start);
            let branch = If { cond, then: Self::branch(value), otherwise, span };
            Ok(Expr { kind: ExprKind::If(Box::new(branch)), span })
        })
    }

    fn branch(expr: Expr) -> Block {
        let span = expr.span;
        match expr.kind {
            ExprKind::Block(block) => block,
            _ => Block { stmts: vec![Stmt { kind: StmtKind::Expr(expr), span }], span },
        }
    }

    fn fallback_operator(&mut self) -> PResult<Span> {
        let left = self.prev_end;
        let first = self.next_as(LayoutRole::Infix).span;
        let last = self.next_as(LayoutRole::Joined).span;
        let span = Span::new(first.start, last.end);
        if first.start == left || last.end == self.start() {
            return Err(syntax_error("Separate both sides of `??` with whitespace", span));
        }
        Ok(span)
    }

    fn selection(&mut self) -> PResult<Expr> {
        let start = self.start();
        let left = self.binary(0)?;
        if self.at_conditional() {
            self.conditional_tail(start, left)
        } else if self.at_coalesce() {
            self.coalesce_tail(start, left)
        } else {
            Ok(left)
        }
    }

    #[inline(never)]
    fn coalesce_tail(&mut self, start: u32, left: Expr) -> PResult<Expr> {
        self.nested(|p| {
            let op_span = p.fallback_operator()?;
            let fallback = Box::new(p.selection()?);
            let kind = ExprKind::Coalesce { value: Box::new(left), fallback, op_span };
            Ok(Expr { kind, span: p.span_from(start) })
        })
    }

    // --- statements and blocks -----------------------------------------------

    fn block(&mut self) -> PResult<Block> {
        self.enter()?;
        let open = self.expect_as(Symbol::LBrace, LayoutRole::BlockOpen)?;
        let stmts = self.with_header(Header::None, Self::block_body)?;
        self.expect_as(Symbol::RBrace, LayoutRole::BlockClose)?;
        self.depth -= 1;
        Ok(Block { stmts, span: self.span_from(open.start) })
    }

    fn block_body(&mut self) -> PResult<Vec<Stmt>> {
        let mut stmts = Vec::new();
        while !self.is_sym(Symbol::RBrace) {
            if self.is_eof() {
                return Err(self.error_here("Unterminated block"));
            }
            self.statement(&mut stmts)?;
            self.expect_new_line()?;
        }
        Ok(stmts)
    }

    fn statement(&mut self, out: &mut Vec<Stmt>) -> PResult<()> {
        if self.is_kw(Keyword::Let) || self.is_kw(Keyword::Mut) {
            return self.let_statement(out);
        }
        out.push(self.non_binding_statement()?);
        Ok(())
    }

    fn non_binding_statement(&mut self) -> PResult<Stmt> {
        if self.is_ident() && self.is_sym_at(Symbol::Eq, 1) {
            return self.assignment();
        }
        if self.at_field_update() {
            return self.field_update();
        }
        if self.is_ident() && self.compound_operator().is_some() {
            return self.compound_assignment();
        }
        let start = self.start();
        let expr = self.expression()?;
        Ok(Stmt { kind: StmtKind::Expr(expr), span: self.span_from(start) })
    }

    #[inline(never)]
    fn let_statement(&mut self, out: &mut Vec<Stmt>) -> PResult<()> {
        let start = self.start();
        let mutable = self.next().kind == TokenKind::Keyword(Keyword::Mut);
        let pattern = self.binding_pattern()?;
        let ty = if self.is_sym(Symbol::Colon) {
            self.next();
            Some(self.ty()?)
        } else {
            None
        };
        self.expect_sym(Symbol::Eq)?;
        let mut init = self.expression()?;
        let span = self.span_from(start);
        let name = match &pattern.kind {
            PatternKind::Bind(name) => Some(name.clone()),
            PatternKind::Wild if !mutable => Some(Ident { name: "_".into(), span: pattern.span }),
            _ => None,
        };
        if let Some(name) = name {
            out.push(Stmt { kind: StmtKind::Let { name, mutable, ty, init }, span });
            return Ok(());
        }
        // An annotation constrains the whole initializer, before destructuring.
        if ty.is_some() {
            let name = Ident { name: format!("#binding{start}"), span: pattern.span };
            let read = variable(&name);
            out.push(Stmt { kind: StmtKind::Let { name, mutable: false, ty, init }, span });
            init = read;
        }
        let mut cells = Vec::new();
        if mutable {
            let mut names = Vec::new();
            binding_names(&pattern, &mut names);
            if names.is_empty() {
                return Err(syntax_error("mut requires a name", pattern.span));
            }
            // Create an independent cell for each name after the single match.
            for name in names {
                let kind = StmtKind::Let {
                    name: name.clone(),
                    mutable: true,
                    ty: None,
                    init: variable(name),
                };
                cells.push(Stmt { kind, span: name.span });
            }
        }
        out.push(Stmt { kind: StmtKind::LetPattern { pattern, init }, span });
        out.extend(cells);
        Ok(())
    }

    #[inline(never)]
    fn assignment(&mut self) -> PResult<Stmt> {
        let start = self.start();
        let name = self.expect_ident()?;
        self.next();
        let value = self.expression()?;
        Ok(Stmt { kind: StmtKind::Assign { name, value }, span: self.span_from(start) })
    }

    /// The operator of `x op= e`: `op` and `=` written together after a name.
    fn compound_operator(&self) -> Option<BinaryOp> {
        let (op, eq) = (self.peek_at(1), self.peek_at(2));
        if op.newline_before
            || eq.kind != TokenKind::Symbol(Symbol::Eq)
            || op.span.end != eq.span.start
        {
            return None;
        }
        Some(match op.kind {
            TokenKind::Symbol(Symbol::Plus) => BinaryOp::Add,
            TokenKind::Symbol(Symbol::Minus) => BinaryOp::Sub,
            TokenKind::Symbol(Symbol::Star) => BinaryOp::Mul,
            TokenKind::Symbol(Symbol::Slash) => BinaryOp::Div,
            TokenKind::Symbol(Symbol::Percent) => BinaryOp::Rem,
            _ => return None,
        })
    }

    /// `x op= e`, which is `x = x op e`.
    #[inline(never)]
    fn compound_assignment(&mut self) -> PResult<Stmt> {
        let start = self.start();
        let op = self.compound_operator().ok_or_else(|| self.unexpected())?;
        let name = self.expect_ident()?;
        let op_start = self.next().span.start;
        let op_span = Span::new(op_start, self.next_as(LayoutRole::Joined).span.end);
        let right = self.expression()?;
        let left = Expr { kind: ExprKind::Var(name.name.clone()), span: op_span };
        let value = Expr {
            kind: ExprKind::Binary { op, op_span, left: Box::new(left), right: Box::new(right) },
            span: self.span_from(start),
        };
        Ok(Stmt { kind: StmtKind::Assign { name, value }, span: self.span_from(start) })
    }

    // --- expressions ---------------------------------------------------------

    // The functions from `expression` to `primary` recurse once per nesting level,
    // so they keep small frames: the code for operators, postfixes, pipes and
    // errors lives in separate functions that run only when it is needed.

    fn expression(&mut self) -> PResult<Expr> {
        self.enter()?;
        let start = self.start();
        let mut left = self.selection()?;
        if self.pipe_operator().is_some() || self.is_kw(Keyword::Given) {
            left = self.expression_tail(start, left)?;
        }
        self.depth -= 1;
        Ok(left)
    }

    /// The pipes and `given`s after the first operand of an expression.
    #[inline(never)]
    fn expression_tail(&mut self, start: u32, mut left: Expr) -> PResult<Expr> {
        let mut wraps = 0;
        while let Some(op) = self.pipe_operator() {
            self.enter()?;
            wraps += 1;
            let op_span = self.next().span;
            let stage = self.binary(0)?;
            left = self.lower_pipe(op, op_span, left, stage)?;
        }
        if self.is_kw(Keyword::Given) {
            self.enter()?;
            wraps += 1;
            let with_span = self.next().span;
            let braced = self.is_sym(Symbol::LBrace);
            let implementation = if braced { self.provision_list()? } else { self.postfix()? };
            let alias = if !braced && self.is_kw(Keyword::As) {
                self.next();
                Some(self.expect_ident()?)
            } else {
                None
            };
            let with = With { body: left, implementation, alias, with_span, only: None };
            left = Expr { kind: ExprKind::With(Box::new(with)), span: self.span_from(start) };
            if self.is_kw(Keyword::Given) {
                return Err(self.error_here(
                    "Use given { a, b } to combine implementations, or parentheses for nested installations",
                ));
            }
        }
        self.depth -= wraps;
        Ok(left)
    }

    /// The braced form of a single provision, including an empty or trailing-comma list.
    fn provision_list(&mut self) -> PResult<Expr> {
        self.nested(|p| {
            let start = p.expect_sym(Symbol::LBrace)?.start;
            let mut items = Vec::new();
            while !p.is_sym(Symbol::RBrace) {
                if p.is_sym(Symbol::DotDot) {
                    return Err(p.error_here("Reusable provision spreads are not implemented yet"));
                }
                // Each surviving entry can become one nested installation in
                // the elaborated tree. Keep that worst case within the depth limit.
                p.enter()?;
                items.push(p.expression()?);
                if !p.is_sym(Symbol::Comma) {
                    break;
                }
                p.next();
            }
            p.expect_sym(Symbol::RBrace)?;
            p.depth -= items.len() as u32;
            Ok(Expr { kind: ExprKind::Provision(items), span: p.span_from(start) })
        })
    }

    fn pipe_operator(&self) -> Option<Symbol> {
        match self.peek().kind {
            TokenKind::Symbol(
                s @ (Symbol::PipeRight | Symbol::PipeLeft | Symbol::Arrow | Symbol::ArrowLeft),
            ) => Some(s),
            _ => None,
        }
    }

    /// Lower `left op stage` to a call before evaluation (see [`crate::ast`]).
    fn lower_pipe(&self, op: Symbol, at: Span, left: Expr, stage: Expr) -> PResult<Expr> {
        let delayed = matches!(op, Symbol::Arrow | Symbol::ArrowLeft);
        if matches!(op, Symbol::PipeLeft | Symbol::ArrowLeft)
            && self.trailing.contains(&stage.span)
            && !self.grouped.contains(&stage.span)
        {
            return Err(syntax_error(
                "A trailing closure is its call's last argument, so a `<|` or `<-` stage cannot \
                 add one after it: pass the closure inside the parentheses",
                at,
            ));
        }
        let (callee, mut args) = match stage.kind {
            ExprKind::Call { callee, args, .. } if !self.grouped.contains(&stage.span) => {
                (*callee, args)
            }
            kind => (Expr { kind, span: stage.span }, Vec::new()),
        };
        let mut holes = args.iter().enumerate().filter(|(_, a)| matches!(a, Arg::Hole(_)));
        let hole = holes.next().map(|(i, _)| i);
        if hole.is_some() && (delayed || holes.next().is_some()) {
            let message = if delayed {
                "Closure pipe stages cannot have immediate holes"
            } else {
                "A value pipe can fill only one hole"
            };
            return Err(syntax_error(message, at));
        }
        let expr = |kind| Expr { kind, span: at };
        let (input, bound) = if delayed {
            let body =
                Block { stmts: vec![Stmt { kind: StmtKind::Expr(left), span: at }], span: at };
            let lambda = Lambda { params: Vec::new(), ret: None, requires: None, body };
            (expr(ExprKind::Lambda(Box::new(lambda))), None)
        } else {
            (expr(ExprKind::Var(PIPE_INPUT.into())), Some(left))
        };
        match hole {
            Some(i) => args[i] = Arg::Expr(input),
            None if matches!(op, Symbol::PipeRight | Symbol::Arrow) => {
                args.insert(0, Arg::Expr(input));
            }
            None => args.push(Arg::Expr(input)),
        }
        let invoke = expr(ExprKind::Call { callee: Box::new(callee), args, open: at });
        let Some(left) = bound else {
            return Ok(invoke);
        };
        let name = Ident { name: PIPE_INPUT.into(), span: at };
        let bind = StmtKind::Let { name, mutable: false, ty: None, init: left };
        let stmts =
            vec![Stmt { kind: bind, span: at }, Stmt { kind: StmtKind::Expr(invoke), span: at }];
        Ok(expr(ExprKind::Block(Block { stmts, span: at })))
    }

    fn binary_operator(&self) -> Option<BinaryOp> {
        let token = self.peek();
        if token.newline_before {
            return None;
        }
        let TokenKind::Symbol(symbol) = token.kind else { return None };
        Some(match symbol {
            Symbol::OrOr => BinaryOp::Or,
            Symbol::AndAnd => BinaryOp::And,
            Symbol::EqEq => BinaryOp::Eq,
            Symbol::NotEq => BinaryOp::NotEq,
            Symbol::Lt => BinaryOp::Lt,
            Symbol::LtEq => BinaryOp::LtEq,
            Symbol::Gt => BinaryOp::Gt,
            Symbol::GtEq => BinaryOp::GtEq,
            Symbol::Plus => BinaryOp::Add,
            Symbol::Minus => BinaryOp::Sub,
            Symbol::Star => BinaryOp::Mul,
            Symbol::Slash => BinaryOp::Div,
            Symbol::Percent => BinaryOp::Rem,
            Symbol::DotDot => BinaryOp::Range,
            _ => return None,
        })
    }

    fn binary(&mut self, min_precedence: u8) -> PResult<Expr> {
        let start = self.start();
        let left = self.unary()?;
        match self.binary_operator() {
            Some(op) if op.precedence() > min_precedence => {
                self.binary_tail(start, min_precedence, left)
            }
            _ => Ok(left),
        }
    }

    /// The operators after the first operand of [`binary`](Self::binary).
    #[inline(never)]
    fn binary_tail(&mut self, start: u32, min_precedence: u8, mut left: Expr) -> PResult<Expr> {
        let mut wraps = 0;
        while let Some(op) = self.binary_operator() {
            if op.precedence() <= min_precedence {
                break;
            }
            self.enter()?;
            wraps += 1;
            let op_span = self
                .next_as(if op == BinaryOp::Range { LayoutRole::Range } else { LayoutRole::Plain })
                .span;
            // A complete type qualifier was consumed by atom(). Do not
            // reinterpret a malformed path like Effect<c>.Next as comparisons.
            if op == BinaryOp::Gt && self.is_sym(Symbol::Dot) && self.start() == op_span.end {
                return Err(self.error_here("Expected a type qualifier before the dot"));
            }
            let right = self.binary(op.precedence())?;
            let kind =
                ExprKind::Binary { op, op_span, left: Box::new(left), right: Box::new(right) };
            left = Expr { kind, span: self.span_from(start) };
            // `..` does not associate (spec §2.3.7).
            if op == BinaryOp::Range && self.binary_operator() == Some(BinaryOp::Range) {
                return Err(self.error_here("Ranges do not chain: write a..b, not a..b..c"));
            }
        }
        self.depth -= wraps;
        Ok(left)
    }

    /// Prefix `-`s, counted rather than parsed recursively.
    fn unary(&mut self) -> PResult<Expr> {
        if !self.is_sym(Symbol::Minus) {
            return self.postfix();
        }
        self.negation()
    }

    #[inline(never)]
    fn negation(&mut self) -> PResult<Expr> {
        let mut starts = Vec::new();
        while self.is_sym(Symbol::Minus) {
            self.enter()?;
            starts.push(self.next_as(LayoutRole::Prefix).span.start);
        }
        let mut operand = self.postfix()?;
        while let Some(start) = starts.pop() {
            self.depth -= 1;
            operand =
                Expr { kind: ExprKind::Negate(Box::new(operand)), span: self.span_from(start) };
        }
        Ok(operand)
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let start = self.start();
        let expr = self.primary()?;
        if self.peek().newline_before {
            return Ok(expr);
        }
        match self.peek().kind {
            TokenKind::Symbol(
                Symbol::Dot | Symbol::LParen | Symbol::LBracket | Symbol::Bang | Symbol::Question,
            ) => self.postfix_tail(start, expr),
            TokenKind::Symbol(Symbol::LBrace) | TokenKind::Keyword(Keyword::Fn)
                if self.at_trailing_closure() =>
            {
                self.postfix_tail(start, expr)
            }
            TokenKind::Symbol(Symbol::Star) if self.at_forward() => self.postfix_tail(start, expr),
            _ if self.at_catch() => self.removed_catch(&expr),
            _ if self.is_word("caused_by") => self.postfix_tail(start, expr),
            _ => Ok(expr),
        }
    }

    /// Member accesses, calls and `!`s after a primary expression.
    #[inline(never)]
    fn postfix_tail(&mut self, start: u32, mut expr: Expr) -> PResult<Expr> {
        let mut wraps = 0;
        loop {
            let token = self.peek();
            if token.newline_before {
                break;
            }
            if self.at_catch() {
                return self.removed_catch(&expr);
            }
            if self.is_word("caused_by") {
                let keyword = self.next().span;
                self.enter()?;
                let cause = self.postfix()?;
                let kind =
                    ExprKind::CausedBy { error: Box::new(expr), cause: Box::new(cause), keyword };
                wraps += 1;
                expr = Expr { kind, span: self.span_from(start) };
                continue;
            }
            if self.at_trailing_closure() && self.named_callee(&expr) {
                let open = token.span;
                self.enter()?;
                let args = vec![Arg::Expr(self.trailing_closure()?)];
                let span = self.span_from(start);
                self.trailing.insert(span);
                let kind = ExprKind::Call { callee: Box::new(expr), args, open };
                wraps += 1;
                expr = Expr { kind, span };
                continue;
            }
            let TokenKind::Symbol(symbol) = token.kind else { break };
            let span = token.span;
            let kind = match symbol {
                Symbol::Dot => {
                    self.enter()?;
                    self.next();
                    let name = if self.is_sym(Symbol::LBracket) && self.label.is_some() {
                        self.field_label()?
                    } else {
                        self.member_name()?
                    };
                    ExprKind::Member { object: Box::new(expr), name }
                }
                Symbol::LParen => {
                    self.enter()?;
                    let open = self.pos;
                    let named = self.named_callee(&expr);
                    let mut args = self.call_args()?;
                    if self.at_trailing_closure() {
                        // Preserve comments between the delimiters and keep the
                        // second call explicit in expressions like factory()() {}.
                        if named
                            && args.is_empty()
                            && !self.roles.is_empty()
                            && self
                                .source
                                .slice(Span::new(span.end, self.prev_end - 1))
                                .is_some_and(|gap| gap.trim().is_empty())
                        {
                            self.roles[open..self.pos].fill(LayoutRole::ClosureParen);
                        }
                        args.push(Arg::Expr(self.trailing_closure()?));
                        self.trailing.insert(self.span_from(start));
                    }
                    ExprKind::Call { callee: Box::new(expr), args, open: span }
                }
                Symbol::LBracket => {
                    self.enter()?;
                    let (index, open) = self.index_brackets()?;
                    if let ExprKind::Var(n) = &index.kind
                        && self.label.as_ref().is_some_and(|id| id.name == *n)
                    {
                        ExprKind::Member {
                            object: Box::new(expr),
                            name: Ident { name: format!("[{n}]"), span: index.span },
                        }
                    } else {
                        ExprKind::Index { object: Box::new(expr), index: Box::new(index), open }
                    }
                }
                Symbol::Bang => {
                    self.enter()?;
                    self.next();
                    ExprKind::Propagate { operand: Box::new(expr), bang: span }
                }
                Symbol::Star if self.at_forward() => {
                    self.enter()?;
                    self.next_as(LayoutRole::Postfix);
                    ExprKind::Forward { operand: Box::new(expr), star: span }
                }
                Symbol::Question if span.start != self.prev_end => break,
                Symbol::Question => {
                    let next = self.peek_at(1);
                    let adjacent = next.span.start == span.end;
                    let next_kind = next.kind.clone();
                    if adjacent && next_kind == TokenKind::Symbol(Symbol::Question) {
                        break; // `??`
                    }
                    if next_kind == TokenKind::Symbol(Symbol::LBracket) && !next.newline_before {
                        return Err(syntax_error(
                            "There is no optional indexing: write `(xs?)[i]` to propagate \
                             absence, or use `List.get(xs, i)`",
                            next.span,
                        ));
                    }
                    self.enter()?;
                    self.next();
                    if adjacent && next_kind == TokenKind::Symbol(Symbol::Dot) {
                        self.next();
                        let name = self.member_name()?;
                        ExprKind::OptionalMember { object: Box::new(expr), name, question: span }
                    } else {
                        ExprKind::Absent { operand: Box::new(expr), question: span }
                    }
                }
                _ => break,
            };
            wraps += 1;
            expr = Expr { kind, span: self.span_from(start) };
        }
        self.depth -= wraps;
        Ok(expr)
    }

    /// A `*` is postfix generic propagation (spec §5.8.2) unless a right operand can
    /// begin on the same line, which makes it multiplication (the Proposed parsing rule).
    fn at_forward(&self) -> bool {
        if !self.is_sym(Symbol::Star) {
            return false;
        }
        let next = self.peek_at(1);
        if next.newline_before {
            return true;
        }
        match &next.kind {
            TokenKind::Symbol(s) => {
                !matches!(s, Symbol::LParen | Symbol::LBracket | Symbol::LBrace | Symbol::Minus)
            }
            TokenKind::Eof => true,
            _ => false,
        }
    }

    fn named_callee(&self, expr: &Expr) -> bool {
        matches!(expr.kind, ExprKind::Var(_) | ExprKind::Member { .. })
            && expr.span.end == self.prev_end
    }

    /// A `{` on the line of a name, member or call's `)`, outside the header of a `while`,
    /// `for` or `match`: a trailing closure (spec §3.1.1).
    fn at_trailing_closure(&self) -> bool {
        self.header == Header::None
            && (self.is_sym(Symbol::LBrace) || self.is_kw(Keyword::Fn))
            && !self.peek().newline_before
    }

    // Only a top-level arrow starts the body. Arrows inside a match, a
    // record or another closure belong to that nested expression.
    fn has_top_level_arrow(&self) -> bool {
        let mut depth = 0;
        for token in &self.tokens[self.pos + 1..] {
            match token.kind {
                TokenKind::Symbol(Symbol::FatArrow) if depth == 0 => return true,
                TokenKind::Symbol(Symbol::LParen | Symbol::LBrace | Symbol::LBracket) => depth += 1,
                TokenKind::Symbol(Symbol::RParen | Symbol::RBrace | Symbol::RBracket) => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        false
    }

    /// A bare block is shorthand for a zero-argument lambda.
    #[inline(never)]
    fn trailing_closure(&mut self) -> PResult<Expr> {
        let closure = if self.is_kw(Keyword::Fn) {
            self.lambda()?
        } else {
            if self.at_record() {
                return Err(self.error_here(
                    "A block after a call starts a trailing closure, not a record: pass the record inside the parentheses",
                ));
            }
            self.zero_arg_lambda()?
        };
        if self.at_trailing_closure() {
            return Err(self.error_here(
                "A call takes one trailing closure: pass the others inside the parentheses",
            ));
        }
        Ok(closure)
    }

    fn zero_arg_lambda(&mut self) -> PResult<Expr> {
        let body = self.block()?;
        let span = body.span;
        let lambda = Lambda { params: Vec::new(), ret: None, requires: None, body };
        Ok(Expr { kind: ExprKind::Lambda(Box::new(lambda)), span })
    }

    fn member_name(&mut self) -> PResult<Ident> {
        let token = self.peek();
        if !matches!(token.kind, TokenKind::Upper | TokenKind::Ident) {
            let message = format!("Expected a member name but found {}", self.describe(token));
            return Err(syntax_error(message, token.span));
        }
        let name = self.ident_of(token);
        self.next();
        Ok(name)
    }

    fn call_args(&mut self) -> PResult<Vec<Arg>> {
        self.comma_list(|p| {
            if p.is_sym(Symbol::Underscore) {
                Ok(Arg::Hole(p.next().span))
            } else {
                Ok(Arg::Expr(p.expression()?))
            }
        })
    }

    #[inline(never)]
    fn contextual_primary(&mut self) -> PResult<Expr> {
        let start = self.next_as(LayoutRole::ConstructorDot).span.start;
        let name = self.expect_upper()?;
        Ok(Expr { kind: ExprKind::Var(format!(".{}", name.name)), span: self.span_from(start) })
    }

    fn primary(&mut self) -> PResult<Expr> {
        match self.peek().kind {
            TokenKind::Symbol(Symbol::Dot) => self.contextual_primary(),
            TokenKind::Symbol(Symbol::LParen) => self.parenthesized(),
            TokenKind::Symbol(Symbol::LBrace) if self.at_record() => self.record_expr(),
            TokenKind::Symbol(Symbol::LBrace) => self.block_expr(),
            TokenKind::Keyword(Keyword::Match) => self.match_expr(),
            TokenKind::Keyword(Keyword::Fn) => self.lambda(),
            TokenKind::Keyword(Keyword::Impl) => {
                let decl = self.impl_expr()?;
                let span = decl.span;
                Ok(Expr { kind: ExprKind::Impl(Box::new(decl)), span })
            }
            TokenKind::Keyword(
                Keyword::Loop | Keyword::While | Keyword::For | Keyword::Break | Keyword::Return,
            ) => self.control(),
            TokenKind::Symbol(Symbol::LBracket) => self.list(),
            _ => self.atom(),
        }
    }

    /// `loop`, `while`, `for`, `break` and `return`.
    #[inline(never)]
    fn control(&mut self) -> PResult<Expr> {
        self.nested(|p| {
            let token = p.next();
            let start = token.span.start;
            let TokenKind::Keyword(keyword) = token.kind else { return Err(p.unexpected()) };
            let kind = match keyword {
                Keyword::Break | Keyword::Return => {
                    let value = if p.starts_transfer_value() {
                        Some(Box::new(p.expression()?))
                    } else {
                        None
                    };
                    if keyword == Keyword::Break {
                        ExprKind::Break(value)
                    } else {
                        ExprKind::Return(value)
                    }
                }
                Keyword::Loop => {
                    let body = p.block()?;
                    ExprKind::Loop(Box::new(Loop { kind: LoopKind::Loop, body }))
                }
                Keyword::While => {
                    let cond = p.header_expression(Header::Block)?;
                    let body = p.block()?;
                    ExprKind::Loop(Box::new(Loop { kind: LoopKind::While(cond), body }))
                }
                _ => {
                    // N7: the binder is a pattern; the checker requires it to be
                    // irrefutable (spec §2.2).
                    let binder = p.pattern()?;
                    p.expect_kw(Keyword::In)?;
                    let items = p.header_expression(Header::Block)?;
                    let body = p.block()?;
                    let kind = LoopKind::For { binder, items, traversal: None };
                    ExprKind::Loop(Box::new(Loop { kind, body }))
                }
            };
            Ok(Expr { kind, span: p.span_from(start) })
        })
    }

    /// Whether a value follows `break` or `return`: it must start on the keyword's
    /// line (provisional: audit decision P2), and a closing bracket, or a comma ends a bare transfer.
    fn starts_transfer_value(&self) -> bool {
        let token = self.peek();
        !token.newline_before
            && !matches!(
                token.kind,
                TokenKind::Eof
                    | TokenKind::Symbol(
                        Symbol::RBrace | Symbol::RParen | Symbol::RBracket | Symbol::Comma
                    )
            )
    }

    /// `[a, b, ...]`.
    #[inline(never)]
    fn list(&mut self) -> PResult<Expr> {
        self.nested(|p| {
            let start = p.expect_sym(Symbol::LBracket)?.start;
            let mut items = Vec::new();
            while !p.is_sym(Symbol::RBracket) {
                items.push(p.with_header(Header::None, Self::expression)?);
                if !p.is_sym(Symbol::Comma) {
                    break;
                }
                p.next();
            }
            p.expect_sym(Symbol::RBracket)?;
            Ok(Expr { kind: ExprKind::List(items), span: p.span_from(start) })
        })
    }

    /// A literal or a name.
    #[inline(never)]
    fn atom(&mut self) -> PResult<Expr> {
        // Only commit to a type qualifier after seeing the closing > and a dot.
        // In particular, A < B is still a comparison.
        if (self.peek().kind == TokenKind::Upper
            && self.peek_at(1).kind == TokenKind::Symbol(Symbol::Lt))
            || self.at_qualified()
        {
            let saved = (self.pos, self.depth);
            if let Ok(ty) = self.named_type()
                && matches!(&ty.kind, TypeKind::Name {args,..} if !args.is_empty())
                && self.is_sym(Symbol::Dot)
            {
                return Ok(Expr {
                    span: ty.span,
                    kind: ExprKind::TypePath(Box::new(ty), String::new()),
                });
            }
            (self.pos, self.depth) = saved;
        }
        let token = self.peek();
        let span = token.span;
        let kind = match &token.kind {
            TokenKind::Int(value) => ExprKind::Int(value.clone()),
            TokenKind::Float(text) => ExprKind::Float(text.to_string()),
            TokenKind::Str(value) => ExprKind::Str(value.to_string()),
            TokenKind::Interp(pieces) => ExprKind::Interp(interp_parts(pieces)),
            TokenKind::Keyword(Keyword::Continue) => ExprKind::Continue,
            TokenKind::Ident | TokenKind::Upper => ExprKind::Var(self.text(token).to_owned()),
            TokenKind::Keyword(Keyword::True) => ExprKind::Bool(true),
            TokenKind::Keyword(Keyword::False) => ExprKind::Bool(false),
            _ => return Err(self.unexpected()),
        };
        self.next();
        Ok(Expr { kind, span })
    }

    #[cold]
    #[inline(never)]
    fn unexpected(&self) -> Diagnostic {
        self.error_here(format!("Unexpected {}", self.describe(self.peek())))
    }

    fn block_expr(&mut self) -> PResult<Expr> {
        let block = self.block()?;
        let span = block.span;
        Ok(Expr { kind: ExprKind::Block(block), span })
    }

    fn parenthesized(&mut self) -> PResult<Expr> {
        self.with_header(Header::None, Self::parenthesized_inner)
    }

    fn parenthesized_inner(&mut self) -> PResult<Expr> {
        let open = self.expect_sym(Symbol::LParen)?;
        if self.is_sym(Symbol::RParen) {
            self.next();
            return Ok(Expr { kind: ExprKind::Unit, span: self.span_from(open.start) });
        }
        let block = self.is_sym(Symbol::LBrace).then(|| self.start());
        let first = self.expression()?;
        if self.is_sym(Symbol::RParen) {
            if matches!(first.kind, ExprKind::Block(_)) && block == Some(first.span.start) {
                return Ok(self.capture(open, first));
            }
            self.next();
            if matches!(first.kind, ExprKind::Call { .. }) {
                self.grouped.insert(first.span);
            }
            return Ok(first);
        }
        self.tuple_rest(open, first)
    }

    /// `({ ... })`, exactly a block in grouping parentheses, captures its failures
    /// (§8.4). Around any other expression parentheses only group.
    #[inline(never)]
    fn capture(&mut self, open: Span, block: Expr) -> Expr {
        self.next();
        let ExprKind::Block(block) = block.kind else { unreachable!("a parenthesized block") };
        Expr { kind: ExprKind::Capture(block), span: self.span_from(open.start) }
    }

    #[inline(never)]
    fn tuple_rest(&mut self, open: Span, first: Expr) -> PResult<Expr> {
        let mut items = vec![first];
        while self.is_sym(Symbol::Comma) {
            self.next();
            items.push(self.expression()?);
        }
        self.expect_sym(Symbol::RParen)?;
        Ok(Expr { kind: ExprKind::Tuple(items), span: self.span_from(open.start) })
    }

    // Pattern guards must be pure. Predicates may perform effects, so
    // lower them to ordinary if/else branches with the original source spans.
    #[inline(never)]
    fn predicate_match(&mut self, start: u32) -> PResult<Expr> {
        fn branch(expr: Expr) -> Block {
            let span = expr.span;
            Block { stmts: vec![Stmt { kind: StmtKind::Expr(expr), span }], span }
        }

        self.expect_as(Symbol::LBrace, LayoutRole::BlockOpen)?;
        let mut cases = Vec::new();
        let depth = self.depth;
        while !self.is_sym(Symbol::Underscore) {
            if self.is_sym(Symbol::RBrace) || self.is_eof() {
                return Err(self.error_here("A subjectless match needs a final `_ => ...` arm"));
            }
            // Charge the synthetic else-if nodes against the parser depth limit.
            self.enter()?;
            let cond = self.expression()?;
            self.expect_sym(Symbol::FatArrow)?;
            cases.push((cond, branch(self.expression()?)));
            self.expect_new_line()?;
        }
        if cases.is_empty() {
            return Err(self.error_here("Expected a condition before the fallback arm"));
        }
        self.next();
        self.expect_sym(Symbol::FatArrow)?;
        let fallback = branch(self.expression()?);
        if !self.is_sym(Symbol::RBrace) {
            return Err(self.error_here("The fallback arm must be last"));
        }
        self.expect_as(Symbol::RBrace, LayoutRole::BlockClose)?;
        self.depth = depth;
        let mut otherwise = Else::Block(fallback);
        for (cond, then) in cases.into_iter().rev() {
            let span = self.span_from(cond.span.start);
            otherwise = Else::If(Box::new(If { cond, then, otherwise: Some(otherwise), span }));
        }
        let Else::If(mut root) = otherwise else { unreachable!() };
        let span = self.span_from(start);
        root.span = span;
        Ok(Expr { kind: ExprKind::If(root), span })
    }

    /// `match scrutinee { pattern => body ... }`, one arm per line.
    fn match_expr(&mut self) -> PResult<Expr> {
        self.nested(|p| {
            let start = p.expect_kw(Keyword::Match)?.start;
            // A block or record can still be the subject of a pattern match.
            if p.is_sym(Symbol::LBrace) && p.has_top_level_arrow() {
                return p.with_header(Header::None, |p| p.predicate_match(start));
            }
            let scrutinee = p.header_expression(Header::Match)?;
            let arms = p.arms()?;
            let kind = ExprKind::Match(Box::new(Match {
                scrutinee,
                arms,
                selected_row: None,
                impossible_operations: Vec::new(),
            }));
            Ok(Expr { kind, span: p.span_from(start) })
        })
    }

    /// `catch {` on the line of an operand: the recovery form `match` replaced.
    /// `catch` is an ordinary name anywhere else.
    fn at_catch(&self) -> bool {
        self.is_word("catch") && !self.peek().newline_before && self.is_sym_at(Symbol::LBrace, 1)
    }

    /// The diagnostic for `operand catch { ... }`: the equivalent `match` (§8.4).
    #[cold]
    #[inline(never)]
    fn removed_catch(&self, operand: &Expr) -> PResult<Expr> {
        let subject = match &operand.kind {
            ExprKind::Block(_) | ExprKind::Capture(_) => "({ ... })",
            _ => "result",
        };
        Err(self.error_here(format!(
            "catch is not part of Telos: match the result instead, `match {subject} {{ Ok(value) => value, Err(pattern) => ... }}` with one arm per line"
        )))
    }

    /// `{ pattern [?> guard] => body ... }`, one arm per line: the arms of a `match`.
    /// Guards are provisional (audit decision P1).
    fn arms(&mut self) -> PResult<Vec<MatchArm>> {
        self.with_header(Header::None, Self::arm_list)
    }

    // Only an entire match arm may introduce a member label. It is local
    // to this arm, independent of any record label parameters.
    fn member_pattern(&mut self) -> PResult<Pattern> {
        let start = self.next().span.start;
        let mut name = self.expect_ident()?;
        self.expect_sym(Symbol::RBracket)?;
        name.name = format!("[{}]", name.name);
        let mut args = Vec::new();
        if self.at_same_line_paren() {
            self.next_as(LayoutRole::CallOpen);
            let arg = self.expect_ident()?;
            args.push(Pattern { span: arg.span, kind: PatternKind::Bind(arg) });
            self.expect_sym(Symbol::RParen)?;
        }
        let p = Pattern { kind: PatternKind::Ctor { name, args }, span: self.span_from(start) };
        if self.is_kw(Keyword::As) { self.alias_pattern(start, p) } else { Ok(p) }
    }

    fn arm_list(&mut self) -> PResult<Vec<MatchArm>> {
        let open = self.expect_as(Symbol::LBrace, LayoutRole::BlockOpen)?;
        if self.is_sym(Symbol::RBrace) {
            return Err(syntax_error("A match needs at least one arm", open));
        }
        let mut arms = Vec::new();
        while !self.is_sym(Symbol::RBrace) {
            if self.is_eof() {
                return Err(self.error_here("Unterminated match"));
            }
            let arm_start = self.start();
            let pattern = if self.is_sym(Symbol::DotDot) && self.label.is_some() {
                self.next();
                let mut id = self.expect_ident()?;
                id.name.insert_str(0, "..");
                Pattern { span: id.span, kind: PatternKind::Bind(id) }
            } else if self.is_sym(Symbol::LBracket) {
                self.member_pattern()?
            } else {
                self.pattern()?
            };
            let guard = if self.at_conditional() && self.at_reverse_conditional(0) {
                self.conditional_operator()?;
                Some(self.expression()?)
            } else {
                None
            };
            self.expect_sym(Symbol::FatArrow)?;
            let body = self.expression()?;
            arms.push(MatchArm { pattern, guard, body, span: self.span_from(arm_start) });
            self.expect_new_line()?;
        }
        self.expect_as(Symbol::RBrace, LayoutRole::BlockClose)?;
        Ok(arms)
    }

    fn lambda(&mut self) -> PResult<Expr> {
        let start = self.expect_kw(Keyword::Fn)?.start;
        let params = if self.is_sym(Symbol::LParen) {
            if self.is_sym_at(Symbol::RParen, 1) {
                return Err(self.error_here("Expected a parameter pattern"));
            }
            self.binding_params()?
        } else {
            Parameters::default()
        };
        let ret = self.return_type()?;
        let requires = self.requirements()?;
        let mut body = self.block()?;
        let params = params.install(&requires, &mut body.stmts)?;
        Self::bind_requirements(&requires, &params, &mut body.stmts)?;
        let lambda = Lambda { params, ret, requires, body };
        Ok(Expr { kind: ExprKind::Lambda(Box::new(lambda)), span: self.span_from(start) })
    }
}

/// The parts of an interpolated string: each path becomes a variable read and
/// member accesses on it.
fn interp_parts(pieces: &[InterpPiece]) -> Vec<InterpPart> {
    pieces
        .iter()
        .map(|piece| match piece {
            InterpPiece::Text(text) => InterpPart::Text(text.to_string()),
            InterpPiece::Path(names) => {
                let mut names = names.iter();
                let (first, span) = names.next().map_or(("", Span::new(0, 0)), |(n, s)| (&**n, *s));
                let mut expr = Expr { kind: ExprKind::Var(first.to_owned()), span };
                for (name, at) in names {
                    let name = Ident { name: name.to_string(), span: *at };
                    expr = Expr {
                        kind: ExprKind::Member { object: Box::new(expr), name },
                        span: Span::new(span.start, at.end),
                    };
                }
                InterpPart::Expr(expr)
            }
        })
        .collect()
}
