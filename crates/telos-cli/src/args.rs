//! Entry arguments: each command-line `ARG` is one Telos literal, read with the Telos
//! lexer and converted to a [`HostValue`] exactly (an `Int` is unbounded).
//!
//! ```text
//! value  = ["-"] INT | ["-"] FLOAT | "true" | "false" | STRING | "(" ")"
//!        | "(" value ")" | "(" value ("," value)+ [","] ")"
//!        | "[" [ value ("," value)* [","] ] "]"
//!        | UPPER [ "(" [ value ("," value)* [","] ] ")" ]
//! ```
//!
//! A `FLOAT` (`1.5`) is read as the nearest binary64 value and must be finite; a
//! `[...]` is a `List` (provisional: audit decisions P6, P9). A string with an
//! interpolation (`"{x}"`) is not a literal.
//! `Ok`, `Err` and `Some` take one value and `None` none; any other upper-case name
//! is an `error` value (`NotFound("x")`), which the façade checks against the
//! program's declarations. Whether the value fits the parameter is the façade's
//! decision too ([`telos::Program::start`]).

use telos::{HostValue, Int};
use telos_core::Source;
use telos_syntax::lexer::{Keyword, Symbol, Token, TokenKind, tokenize};

/// How deeply an argument may nest, so a hostile argument cannot overflow the stack.
const MAX_DEPTH: usize = 64;

/// Parse `text`, the `index`th (1-based) entry argument.
///
/// # Errors
///
/// A one-line message naming the argument.
pub(crate) fn parse(index: usize, text: &str) -> Result<HostValue, String> {
    literal(&format!("argument {index}"), text)
}

/// Parse `text`, one line the host answered a request with.
///
/// # Errors
///
/// A one-line message quoting the answer.
pub(crate) fn parse_answer(text: &str) -> Result<HostValue, String> {
    literal("answer", text)
}

fn literal(what: &str, text: &str) -> Result<HostValue, String> {
    let fail = |message: &str| format!("{what} `{text}`: {message}");
    let source = Source::new(what, text).map_err(|e| fail(&e.to_string()))?;
    let tokens = tokenize(&source).map_err(|d| fail(&d.message))?;
    let mut parser = Parser { source: &source, tokens: &tokens, pos: 0 };
    let value = parser.value(0).map_err(|m| fail(&m))?;
    match parser.peek() {
        TokenKind::Eof => Ok(value),
        _ => Err(fail(&format!("unexpected `{}` after the value", parser.text()))),
    }
}

struct Parser<'a> {
    source: &'a Source,
    tokens: &'a [Token],
    pos: usize,
}

const EXPECTED: &str = "expected a Telos literal: an Int, a Float, true, false, a \"string\", (), \
                        a tuple, a [list] or a constructor such as Some(1)";

/// The finite binary64 value of float literal `text` (`1_000.5`).
fn float(text: &str) -> Result<f64, String> {
    match text.replace('_', "").parse::<f64>() {
        Ok(x) if x.is_finite() => Ok(x),
        _ => Err(format!("the Float {text} is out of range")),
    }
}

impl Parser<'_> {
    fn peek(&self) -> &TokenKind {
        // `tokenize` ends every list with `Eof`, and `pos` never passes it.
        self.tokens.get(self.pos).map_or(&TokenKind::Eof, |t| &t.kind)
    }

    fn text(&self) -> &str {
        self.tokens.get(self.pos).and_then(|t| self.source.slice(t.span)).unwrap_or("")
    }

    fn advance(&mut self) {
        if !matches!(self.peek(), TokenKind::Eof) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, symbol: Symbol) -> bool {
        let found = matches!(self.peek(), TokenKind::Symbol(s) if *s == symbol);
        if found {
            self.advance();
        }
        found
    }

    fn value(&mut self, depth: usize) -> Result<HostValue, String> {
        if depth > MAX_DEPTH {
            return Err(format!("nested more than {MAX_DEPTH} levels deep"));
        }
        match self.peek().clone() {
            TokenKind::Int(literal) => {
                self.advance();
                Ok(HostValue::Int(Int::from_literal(&literal)))
            }
            TokenKind::Symbol(Symbol::Minus) => {
                self.advance();
                match self.peek().clone() {
                    TokenKind::Int(literal) => {
                        self.advance();
                        Ok(HostValue::Int(Int::from_literal(&literal).neg()))
                    }
                    TokenKind::Float(literal) => {
                        self.advance();
                        Ok(HostValue::Float(-float(&literal)?))
                    }
                    _ => Err("expected a number after `-`".into()),
                }
            }
            TokenKind::Float(literal) => {
                self.advance();
                Ok(HostValue::Float(float(&literal)?))
            }
            TokenKind::Symbol(Symbol::LBracket) => {
                self.advance();
                self.list(depth).map(HostValue::List)
            }
            TokenKind::Interp(_) => {
                Err("a string with an interpolation is not a literal; write \\{ for a brace".into())
            }
            TokenKind::Keyword(Keyword::True) => {
                self.advance();
                Ok(HostValue::Bool(true))
            }
            TokenKind::Keyword(Keyword::False) => {
                self.advance();
                Ok(HostValue::Bool(false))
            }
            TokenKind::Str(s) => {
                self.advance();
                Ok(HostValue::String(s.into()))
            }
            TokenKind::Symbol(Symbol::LParen) => {
                self.advance();
                let mut items = self.items(depth)?;
                Ok(match items.len() {
                    0 => HostValue::Unit,
                    1 => items.swap_remove(0),
                    _ => HostValue::Tuple(items),
                })
            }
            TokenKind::Upper => self.constructor(depth),
            TokenKind::Eof => Err(EXPECTED.into()),
            TokenKind::Ident | TokenKind::Keyword(_) => Err(format!(
                "`{}` is not a literal; write a String in double quotes, e.g. '\"{}\"'",
                self.text(),
                self.text()
            )),
            TokenKind::Symbol(_) => Err(format!("unexpected `{}`: {EXPECTED}", self.text())),
        }
    }

    /// Whether the `)` just eaten followed a `,`: `(1,)` would be a 1-tuple, which
    /// Telos does not have.
    fn trailing_comma(&self) -> bool {
        self.pos >= 2
            && matches!(
                self.tokens.get(self.pos - 2).map(|t| &t.kind),
                Some(TokenKind::Symbol(Symbol::Comma))
            )
    }

    /// Comma-separated values after `(`, through `)`.
    fn items(&mut self, depth: usize) -> Result<Vec<HostValue>, String> {
        let mut items = Vec::new();
        loop {
            if self.eat(Symbol::RParen) {
                if items.len() == 1 && self.trailing_comma() {
                    return Err("a tuple needs at least two items".into());
                }
                return Ok(items);
            }
            items.push(self.value(depth + 1)?);
            if !self.eat(Symbol::Comma) && !matches!(self.peek(), TokenKind::Symbol(Symbol::RParen))
            {
                return Err(match self.peek() {
                    TokenKind::Eof => "missing `)`".into(),
                    _ => format!("expected `,` or `)`, found `{}`", self.text()),
                });
            }
        }
    }

    /// Comma-separated values after `[`, through `]`.
    fn list(&mut self, depth: usize) -> Result<Vec<HostValue>, String> {
        let mut items = Vec::new();
        loop {
            if self.eat(Symbol::RBracket) {
                return Ok(items);
            }
            items.push(self.value(depth + 1)?);
            if !self.eat(Symbol::Comma)
                && !matches!(self.peek(), TokenKind::Symbol(Symbol::RBracket))
            {
                return Err(match self.peek() {
                    TokenKind::Eof => "missing `]`".into(),
                    _ => format!("expected `,` or `]`, found `{}`", self.text()),
                });
            }
        }
    }

    fn constructor(&mut self, depth: usize) -> Result<HostValue, String> {
        let name = self.text().to_owned();
        self.advance();
        let fields = if self.eat(Symbol::LParen) { self.items(depth)? } else { Vec::new() };
        let one = |fields: Vec<HostValue>| -> Result<HostValue, String> {
            let count = fields.len();
            let mut fields = fields.into_iter();
            match (fields.next(), count) {
                (Some(value), 1) => Ok(value),
                _ => Err(format!("{name} takes one value, got {count}")),
            }
        };
        match name.as_str() {
            "Ok" => one(fields).map(HostValue::ok),
            "Err" => one(fields).map(HostValue::err),
            "Some" => one(fields).map(HostValue::some),
            "None" if fields.is_empty() => Ok(HostValue::none()),
            "None" => Err("None takes no value".into()),
            _ => Ok(HostValue::error(name, fields)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(text: &str) -> HostValue {
        parse(1, text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn integers_are_exact() {
        let big = "123456789012345678901234567890";
        assert_eq!(ok(big), HostValue::Int(Int::parse(big).expect("int")));
        assert_eq!(ok(&format!("-{big}")).to_string(), format!("-{big}"));
        assert_eq!(ok("-7"), HostValue::int(-7));
        assert_eq!(ok("0"), HostValue::int(0));
    }

    #[test]
    fn scalars_and_compounds() {
        assert_eq!(ok("true"), HostValue::Bool(true));
        assert_eq!(ok("false"), HostValue::Bool(false));
        assert_eq!(ok(r#""a\n\"b\"""#), HostValue::string("a\n\"b\""));
        assert_eq!(ok("()"), HostValue::Unit);
        assert_eq!(ok("(5)"), HostValue::int(5));
        assert_eq!(
            ok(r#"(1, "a", true,)"#),
            HostValue::Tuple(vec![
                HostValue::int(1),
                HostValue::string("a"),
                HostValue::Bool(true)
            ])
        );
        assert_eq!(ok("Some(-1)"), HostValue::some(HostValue::int(-1)));
        assert_eq!(ok("None"), HostValue::none());
        assert_eq!(
            ok(r#"Err(NotFound("x"))"#),
            HostValue::err(HostValue::error("NotFound", vec![HostValue::string("x")]))
        );
        assert_eq!(ok("Ok(Empty)"), HostValue::ok(HostValue::error("Empty", Vec::new())));
    }

    #[test]
    fn floats_and_lists() {
        assert_eq!(ok("1.5"), HostValue::Float(1.5));
        assert_eq!(ok("-0.25"), HostValue::Float(-0.25));
        assert_eq!(ok("[]"), HostValue::List(Vec::new()));
        assert_eq!(
            ok("[1, -2, [3.0],]"),
            HostValue::List(vec![
                HostValue::int(1),
                HostValue::int(-2),
                HostValue::List(vec![HostValue::Float(3.0)])
            ])
        );
        assert_eq!(ok("[1.5, 2.0]").to_string(), "[1.5, 2.0]");
        let huge = format!("1{}.0", "0".repeat(400));
        assert!(parse(1, &huge).expect_err("huge").contains("out of range"));
    }

    #[test]
    fn malformed_arguments_are_named() {
        for (text, expected) in [
            ("hello", "argument 1 `hello`: `hello` is not a literal"),
            ("", "argument 1 ``: expected a Telos literal"),
            ("1 2", "unexpected `2` after the value"),
            ("(1, 2", "missing `)`"),
            ("(1,)", "a tuple needs at least two items"),
            ("Some", "Some takes one value, got 0"),
            ("Ok(1, 2)", "Ok takes one value, got 2"),
            ("None(1)", "None takes no value"),
            ("-true", "expected a number after `-`"),
            ("[1, 2", "missing `]`"),
            ("[1 2]", "expected `,` or `]`, found `2`"),
            (r#""a{b}""#, "interpolation is not a literal"),
            (r#""unterminated"#, "argument 1 `\"unterminated`: "),
        ] {
            let error = parse(1, text).expect_err(text);
            assert!(error.contains(expected), "{text}: {error}");
        }
    }

    #[test]
    fn nesting_is_bounded() {
        let deep = format!("{}1{}", "(".repeat(MAX_DEPTH + 2), ")".repeat(MAX_DEPTH + 2));
        assert!(parse(1, &deep).expect_err("too deep").contains("levels deep"));
        let fine = format!("{}1{}", "Some(".repeat(MAX_DEPTH - 1), ")".repeat(MAX_DEPTH - 1));
        assert!(parse(1, &fine).is_ok());
    }
}
