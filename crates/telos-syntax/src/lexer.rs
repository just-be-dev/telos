//! Tokens and the lexer, a port of `src/lexer.ts`.
//!
//! [`tokenize`] turns a [`Source`] into [`Token`]s, each with a byte [`Span`] and a
//! [`newline_before`](Token::newline_before) flag: the grammar ends statements,
//! declarations and some expressions at line breaks, so the parser needs to know
//! where they were. Whitespace and `//` comments produce no tokens. The last token is
//! always [`TokenKind::Eof`], an empty span at the end of the text.

use std::fmt;

use telos_core::{Diagnostic, Source, Span};

use crate::SYNTAX;

/// A reserved word. `error`, `machine`, `state`, `initial` and `type` are not
/// keywords: the parser recognizes them by position, so scripts may still use them
/// as ordinary names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Keyword {
    Effect,
    Impl,
    For,
    Fn,
    Let,
    Mut,
    Requires,
    As,
    If,
    Else,
    Match,
    With,
    True,
    False,
}

impl Keyword {
    const ALL: [Self; 14] = [
        Self::Effect,
        Self::Impl,
        Self::For,
        Self::Fn,
        Self::Let,
        Self::Mut,
        Self::Requires,
        Self::As,
        Self::If,
        Self::Else,
        Self::Match,
        Self::With,
        Self::True,
        Self::False,
    ];

    /// The keyword's source text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Effect => "effect",
            Self::Impl => "impl",
            Self::For => "for",
            Self::Fn => "fn",
            Self::Let => "let",
            Self::Mut => "mut",
            Self::Requires => "requires",
            Self::As => "as",
            Self::If => "if",
            Self::Else => "else",
            Self::Match => "match",
            Self::With => "with",
            Self::True => "true",
            Self::False => "false",
        }
    }

    /// The keyword spelled `word`, if any.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == word)
    }
}

/// A punctuation token. The lexer takes the longest match, so `->` is one token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Symbol {
    /// `|>`
    PipeRight,
    /// `<|`
    PipeLeft,
    /// `->`
    Arrow,
    /// `<-`
    ArrowLeft,
    /// `=>`
    FatArrow,
    /// `==`
    EqEq,
    /// `!=`
    NotEq,
    /// `<=`
    LtEq,
    /// `>=`
    GtEq,
    /// `&&`
    AndAnd,
    /// `||`
    OrOr,
    /// `..`
    DotDot,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `<`
    Lt,
    /// `>`
    Gt,
    /// `,`
    Comma,
    /// `.`
    Dot,
    /// `:`
    Colon,
    /// `=`
    Eq,
    /// `|`
    Bar,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `%`
    Percent,
    /// `!`
    Bang,
    /// `?`
    Question,
    /// `_`
    Underscore,
}

impl Symbol {
    /// Longest first, so that a prefix never shadows a longer symbol.
    const ALL: [Self; 31] = [
        Self::PipeRight,
        Self::PipeLeft,
        Self::ArrowLeft,
        Self::Arrow,
        Self::FatArrow,
        Self::EqEq,
        Self::NotEq,
        Self::LtEq,
        Self::GtEq,
        Self::AndAnd,
        Self::OrOr,
        Self::DotDot,
        Self::LParen,
        Self::RParen,
        Self::LBrace,
        Self::RBrace,
        Self::Lt,
        Self::Gt,
        Self::Comma,
        Self::Dot,
        Self::Colon,
        Self::Eq,
        Self::Bar,
        Self::Plus,
        Self::Minus,
        Self::Star,
        Self::Slash,
        Self::Percent,
        Self::Bang,
        Self::Question,
        Self::Underscore,
    ];

    /// The symbol's source text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PipeRight => "|>",
            Self::PipeLeft => "<|",
            Self::Arrow => "->",
            Self::ArrowLeft => "<-",
            Self::FatArrow => "=>",
            Self::EqEq => "==",
            Self::NotEq => "!=",
            Self::LtEq => "<=",
            Self::GtEq => ">=",
            Self::AndAnd => "&&",
            Self::OrOr => "||",
            Self::DotDot => "..",
            Self::LParen => "(",
            Self::RParen => ")",
            Self::LBrace => "{",
            Self::RBrace => "}",
            Self::Lt => "<",
            Self::Gt => ">",
            Self::Comma => ",",
            Self::Dot => ".",
            Self::Colon => ":",
            Self::Eq => "=",
            Self::Bar => "|",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Star => "*",
            Self::Slash => "/",
            Self::Percent => "%",
            Self::Bang => "!",
            Self::Question => "?",
            Self::Underscore => "_",
        }
    }
}

/// An integer literal of any size, kept as decimal digits.
///
/// Telos `Int` is unbounded and the Rust workspace has not chosen a bignum yet
/// (`docs/rust-design.md`, open decisions), so the syntax layer stores the digits.
/// They are normalized: no leading zeros, and zero is never negative.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IntLiteral {
    negative: bool,
    digits: Box<str>,
}

impl IntLiteral {
    /// The literal for ASCII decimal `digits`, or `None` if `digits` is empty or has
    /// another character.
    #[must_use]
    pub fn from_digits(negative: bool, digits: &str) -> Option<Self> {
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let trimmed = digits.trim_start_matches('0');
        let digits = if trimmed.is_empty() { "0" } else { trimmed };
        Some(Self { negative: negative && digits != "0", digits: digits.into() })
    }

    /// Whether the value is below zero.
    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.negative
    }

    /// The magnitude's decimal digits, without sign or leading zeros.
    #[must_use]
    pub fn magnitude(&self) -> &str {
        &self.digits
    }

    /// The value negated.
    #[must_use]
    pub fn negated(&self) -> Self {
        Self { negative: !self.negative && &*self.digits != "0", digits: self.digits.clone() }
    }

    /// The value, if it fits an `i64`.
    #[must_use]
    pub fn to_i64(&self) -> Option<i64> {
        let magnitude: u64 = self.digits.parse().ok()?;
        if self.negative {
            0i64.checked_sub_unsigned(magnitude)
        } else {
            i64::try_from(magnitude).ok()
        }
    }
}

impl fmt::Display for IntLiteral {
    /// Decimal, with `-` when negative: the format of JavaScript's `BigInt#toString`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            f.write_str("-")?;
        }
        f.write_str(&self.digits)
    }
}

/// What a [`Token`] is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// A name starting with a lower-case letter or `_` (`x`, `_tmp`, `machine`).
    Ident,
    /// A name starting with an upper-case letter (`Int`, `Ask`).
    Upper,
    /// A reserved word.
    Keyword(Keyword),
    /// Punctuation.
    Symbol(Symbol),
    /// An integer literal.
    Int(IntLiteral),
    /// A string literal, escapes decoded.
    Str(Box<str>),
    /// End of input.
    Eof,
}

/// One token. Identifier text is the source slice of [`span`](Token::span).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// What it is.
    pub kind: TokenKind,
    /// Where it is.
    pub span: Span,
    /// Whether a line break separates it from the previous token (true for the first).
    pub newline_before: bool,
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Split `source` into tokens, ending with [`TokenKind::Eof`].
///
/// # Errors
///
/// The first lexical error, as a [`Phase::Syntax`](telos_core::Phase::Syntax)
/// diagnostic with code [`SYNTAX`] at the offending token: an unterminated string,
/// an unknown escape, string interpolation, a float literal or an unexpected character.
pub fn tokenize(source: &Source) -> Result<Vec<Token>, Diagnostic> {
    let text = source.text();
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut newline = true;
    // Source guarantees the text fits u32.
    let at = |start: usize, end: usize| Span::new(offset(start), offset(end));
    let error = |start: usize, end: usize, message: String| {
        Diagnostic::error(telos_core::Phase::Syntax, SYNTAX, message).with_span(at(start, end))
    };

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            newline = true;
            i += 1;
            continue;
        }
        if matches!(b, b' ' | b'\t' | b'\r') {
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        let kind = if b.is_ascii_digit() {
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                return Err(error(
                    start,
                    i,
                    "Float literals are not supported by this prototype".into(),
                ));
            }
            let literal = IntLiteral::from_digits(false, &text[start..i]);
            TokenKind::Int(literal.ok_or_else(|| error(start, i, "Bad integer".into()))?)
        } else if b.is_ascii_alphabetic()
            || (b == b'_' && bytes.get(i + 1).copied().is_some_and(is_word_byte))
        {
            while i < bytes.len() && is_word_byte(bytes[i]) {
                i += 1;
            }
            let word = &text[start..i];
            match Keyword::from_word(word) {
                Some(keyword) => TokenKind::Keyword(keyword),
                None if b.is_ascii_uppercase() => TokenKind::Upper,
                None => TokenKind::Ident,
            }
        } else if b == b'"' {
            let mut value = String::new();
            let mut chars = text[start + 1..].char_indices();
            let mut closed = false;
            while let Some((k, c)) = chars.next() {
                let here = start + 1 + k;
                match c {
                    '"' => {
                        i = here + 1;
                        closed = true;
                        break;
                    }
                    '\n' => return Err(error(start, here, "Unterminated string literal".into())),
                    // The spec's examples use "{name}" inside strings, but the draft
                    // does not define interpolation. Reject instead of guessing.
                    '{' => {
                        return Err(error(
                            start,
                            here,
                            "String interpolation is not supported by this prototype".into(),
                        ));
                    }
                    '\\' => {
                        let escaped = chars.next().map(|(_, e)| e);
                        let mapped = match escaped {
                            Some('n') => '\n',
                            Some('t') => '\t',
                            Some('"') => '"',
                            Some('\\') => '\\',
                            other => {
                                let shown = other.map(String::from).unwrap_or_default();
                                return Err(error(
                                    start,
                                    here,
                                    format!("Unknown escape \\{shown}"),
                                ));
                            }
                        };
                        value.push(mapped);
                    }
                    c => value.push(c),
                }
            }
            if !closed {
                return Err(error(start, bytes.len(), "Unterminated string literal".into()));
            }
            TokenKind::Str(value.into())
        } else if let Some(symbol) =
            Symbol::ALL.into_iter().find(|s| text[i..].starts_with(s.as_str()))
        {
            i += symbol.as_str().len();
            TokenKind::Symbol(symbol)
        } else {
            let c = text[i..].chars().next().unwrap_or('\u{fffd}');
            return Err(error(i, i + c.len_utf8(), format!("Unexpected character '{c}'")));
        };
        tokens.push(Token { kind, span: at(start, i), newline_before: newline });
        newline = false;
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
        span: at(bytes.len(), bytes.len()),
        newline_before: true,
    });
    Ok(tokens)
}

/// A byte offset into a [`Source`], which is at most `u32::MAX` bytes long.
fn offset(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<TokenKind> {
        let source = Source::new("t", text).expect("small");
        tokenize(&source).expect("lexes").into_iter().map(|t| t.kind).collect()
    }

    fn lex_error(text: &str) -> (String, (u32, u32)) {
        let source = Source::new("t", text).expect("small");
        let d = tokenize(&source).expect_err("fails");
        let loc = d.js_location(&source).expect("has a span");
        (d.message, loc)
    }

    #[test]
    fn longest_symbol_wins() {
        use Symbol::*;
        let got = kinds("|> <| <- -> => == != <= >= && || .. - < > | = _");
        let want = [
            PipeRight, PipeLeft, ArrowLeft, Arrow, FatArrow, EqEq, NotEq, LtEq, GtEq, AndAnd, OrOr,
            DotDot, Minus, Lt, Gt, Bar, Eq, Underscore,
        ];
        let mut expected: Vec<_> = want.into_iter().map(TokenKind::Symbol).collect();
        expected.push(TokenKind::Eof);
        assert_eq!(got, expected);
    }

    #[test]
    fn words_keywords_and_contextual_names() {
        let got = kinds("effect machine Int _x _ error");
        assert_eq!(
            got,
            vec![
                TokenKind::Keyword(Keyword::Effect),
                TokenKind::Ident,
                TokenKind::Upper,
                TokenKind::Ident,
                TokenKind::Symbol(Symbol::Underscore),
                TokenKind::Ident,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn integers_are_normalized_and_unbounded() {
        let got = kinds("007 123456789012345678901234567890");
        let TokenKind::Int(a) = &got[0] else { panic!("int") };
        let TokenKind::Int(b) = &got[1] else { panic!("int") };
        assert_eq!(a.to_string(), "7");
        assert_eq!(a.to_i64(), Some(7));
        assert_eq!(b.to_string(), "123456789012345678901234567890");
        assert_eq!(b.to_i64(), None);
        assert_eq!(b.negated().to_string(), "-123456789012345678901234567890");
        let zero = IntLiteral::from_digits(true, "000").expect("digits");
        assert!(!zero.is_negative());
        let min = IntLiteral::from_digits(true, "9223372036854775808").expect("digits");
        assert_eq!(min.to_i64(), Some(i64::MIN));
    }

    #[test]
    fn strings_decode_escapes() {
        assert_eq!(kinds(r#""a\n\t\"\\é""#)[0], TokenKind::Str("a\n\t\"\\é".into()));
    }

    #[test]
    fn newline_flags_and_comments() {
        let source = Source::new("t", "a // c\n  b c\n").expect("small");
        let flags: Vec<bool> =
            tokenize(&source).expect("lexes").iter().map(|t| t.newline_before).collect();
        assert_eq!(flags, vec![true, true, false, true]);
    }

    #[test]
    fn errors_point_at_the_token() {
        assert_eq!(
            lex_error("x = 1.5"),
            ("Float literals are not supported by this prototype".into(), (1, 5))
        );
        assert_eq!(lex_error("  \"abc\n\""), ("Unterminated string literal".into(), (1, 3)));
        assert_eq!(lex_error("\"abc"), ("Unterminated string literal".into(), (1, 1)));
        assert_eq!(lex_error("é \"{x}\""), ("Unexpected character 'é'".into(), (1, 1)));
        assert_eq!(
            lex_error("x \"{x}\""),
            ("String interpolation is not supported by this prototype".into(), (1, 3))
        );
        assert_eq!(lex_error("\"\\q\""), ("Unknown escape \\q".into(), (1, 1)));
        assert_eq!(lex_error("\"\\"), ("Unknown escape \\".into(), (1, 1)));
        assert_eq!(lex_error("\"中\" #"), ("Unexpected character '#'".into(), (1, 5)));
    }
}
