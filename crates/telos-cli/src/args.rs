//! Host values as text: each command-line `ARG`, and each line the host answers a
//! request with, is one Telos literal, read with the Telos lexer and converted to a
//! [`HostValue`] exactly (an `Int` is unbounded, a `Float` bit-exact). Nothing is
//! evaluated: the literal is data, and the checked façade decides whether it fits
//! ([`telos::Program::start`], [`telos::Execution::complete`]).
//!
//! ```text
//! value  = ["-"] INT [ ".." ["-"] INT ] | ["-"] FLOAT | "true" | "false" | STRING | "(" ")"
//!        | "(" value ")" | "(" value ("," value)+ [","] ")"
//!        | "[" [ value ("," value)* [","] ] "]"
//!        | "{" [ field ("," field)* [","] ] "}"
//!        | [ UPPER "." ] UPPER [ "(" [ value ("," value)* [","] ] ")" ]
//! field  = IDENT ":" value
//! ```
//!
//! A `FLOAT` (`1.5`) is read as the nearest binary64 value and must be finite; a
//! `[...]` is a `List` (provisional: P6, P9); `{ x: 1 }` is a record; `-5..3` is a
//! `Range` (spec §2.3.7), its bounds integer literals as in a range pattern.
//! A string with an interpolation (`"{x}"`) is not a literal; `\{` is a brace.
//! `Ok`, `Err` and `Some` take one value and `None` none; any other constructor is
//! resolved against the program's declarations by [`telos::Program::constructor`]:
//! an `error` (`NotFound("x")`) or a tagged union's constructor (`Circle(1.0)`,
//! `DoorState.Open` when the short name is ambiguous).
//!
//! [`render`] writes a value back in this grammar, so what `run` prints (results and
//! requests) reads back as the same value.

use std::collections::BTreeMap;

use telos::embed::Program;
use telos::{Family, HostValue, Int};
use telos_core::Source;
use telos_syntax::lexer::{Keyword, Symbol, Token, TokenKind, tokenize};

/// How deeply an argument may nest, so a hostile argument cannot overflow the stack.
const MAX_DEPTH: usize = 64;

/// Parse `text`, the `index`th (1-based) entry argument.
///
/// # Errors
///
/// A one-line message naming the argument.
pub(crate) fn parse(program: &Program, index: usize, text: &str) -> Result<HostValue, String> {
    literal(program, &format!("argument {index}"), text)
}

/// Parse `text`, one line the host answered a request with.
///
/// # Errors
///
/// A one-line message quoting the answer.
pub(crate) fn parse_answer(program: &Program, text: &str) -> Result<HostValue, String> {
    literal(program, "answer", text)
}

fn literal(program: &Program, what: &str, text: &str) -> Result<HostValue, String> {
    let fail = |message: &str| format!("{what} `{text}`: {message}");
    let source = Source::new(what, text).map_err(|e| fail(&e.to_string()))?;
    let tokens = tokenize(&source).map_err(|d| fail(&d.message))?;
    let mut parser = Parser { program, source: &source, tokens: &tokens, pos: 0 };
    let value = parser.value(0).map_err(|m| fail(&m))?;
    match parser.peek() {
        TokenKind::Eof => Ok(value),
        _ => Err(fail(&format!("unexpected `{}` after the value", parser.text()))),
    }
}

struct Parser<'a> {
    program: &'a Program,
    source: &'a Source,
    tokens: &'a [Token],
    pos: usize,
}

const EXPECTED: &str = "expected a Telos literal: an Int, a Float, true, false, a \"string\", (), \
                        a tuple, a [list], a { record } or a constructor such as Some(1)";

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
                self.maybe_range(Int::from_literal(&literal))
            }
            TokenKind::Symbol(Symbol::Minus) => {
                self.advance();
                match self.peek().clone() {
                    TokenKind::Int(literal) => {
                        self.advance();
                        self.maybe_range(Int::from_literal(&literal).neg())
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
            TokenKind::Symbol(Symbol::LBrace) => {
                self.advance();
                self.record(depth).map(HostValue::Record)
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

    /// `first`, or the range `first..last` when `..` follows (spec §2.3.7): both
    /// bounds are integer literals, each optionally negated, as in a range pattern.
    fn maybe_range(&mut self, first: Int) -> Result<HostValue, String> {
        if !self.eat(Symbol::DotDot) {
            return Ok(HostValue::Int(first));
        }
        let negative = self.eat(Symbol::Minus);
        let TokenKind::Int(literal) = self.peek().clone() else {
            return Err("expected an Int literal after `..`".into());
        };
        self.advance();
        let last = Int::from_literal(&literal);
        Ok(HostValue::Range { first, last: if negative { last.neg() } else { last } })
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

    /// `name: value` entries after `{`, through `}`.
    fn record(&mut self, depth: usize) -> Result<BTreeMap<String, HostValue>, String> {
        let mut fields = BTreeMap::new();
        loop {
            if self.eat(Symbol::RBrace) {
                return Ok(fields);
            }
            if !matches!(self.peek(), TokenKind::Ident) {
                return Err(match self.peek() {
                    TokenKind::Eof => "missing `}`".into(),
                    _ => format!("expected a field name, found `{}`", self.text()),
                });
            }
            let name = self.text().to_owned();
            self.advance();
            if !self.eat(Symbol::Colon) {
                return Err(format!("expected `:` after field {name}"));
            }
            let value = self.value(depth + 1)?;
            if fields.insert(name.clone(), value).is_some() {
                return Err(format!("field {name} is written twice"));
            }
            if !self.eat(Symbol::Comma) && !matches!(self.peek(), TokenKind::Symbol(Symbol::RBrace))
            {
                return Err(match self.peek() {
                    TokenKind::Eof => "missing `}`".into(),
                    _ => format!("expected `,` or `}}`, found `{}`", self.text()),
                });
            }
        }
    }

    fn constructor(&mut self, depth: usize) -> Result<HostValue, String> {
        let mut union = None;
        let mut name = self.text().to_owned();
        self.advance();
        if self.eat(Symbol::Dot) {
            if !matches!(self.peek(), TokenKind::Upper) {
                return Err(format!("expected a constructor after `{name}.`"));
            }
            union = Some(std::mem::replace(&mut name, self.text().to_owned()));
            self.advance();
        }
        let family = self
            .program
            .constructor(union.as_deref(), &name)
            .map_err(|e| e.diagnostic().message.clone())?;
        let fields = if self.eat(Symbol::LParen) { self.items(depth)? } else { Vec::new() };
        let arity = match family {
            Family::Result | Family::Option if name == "None" => Some(0),
            Family::Result | Family::Option => Some(1),
            Family::Error | Family::Named(_) => None,
        };
        match arity {
            Some(0) if !fields.is_empty() => Err(format!("{name} takes no value")),
            Some(n) if n != fields.len() => {
                Err(format!("{name} takes one value, got {}", fields.len()))
            }
            // The façade checks a declared constructor's field count and types.
            _ => Ok(HostValue::Variant { family, tag: name, fields }),
        }
    }
}

/// `value` as a literal [`parse`] reads back: strings escaped (`\"`, `\\`, `\n`,
/// `\t`, `\{`), a `Float` with the shortest digits that round-trip and never an
/// exponent, records with their field names, and a union constructor qualified by
/// its union (`DoorState.Open`) when its short name would not resolve to it.
/// Values a host cannot write back (functions) show as the runtime renders them.
pub(crate) fn render(program: &Program, value: &HostValue) -> String {
    enum Piece<'a> {
        Value(&'a HostValue),
        Text(&'static str),
        Label(String),
    }
    fn items<'a>(work: &mut Vec<Piece<'a>>, items: &'a [HostValue], close: &'static str) {
        work.push(Piece::Text(close));
        for (i, item) in items.iter().enumerate().rev() {
            work.push(Piece::Value(item));
            if i > 0 {
                work.push(Piece::Text(", "));
            }
        }
    }
    let mut out = String::new();
    let mut work = vec![Piece::Value(value)];
    while let Some(piece) = work.pop() {
        let v = match piece {
            Piece::Text(text) => {
                out.push_str(text);
                continue;
            }
            Piece::Label(text) => {
                out.push_str(&text);
                continue;
            }
            Piece::Value(v) => v,
        };
        match v {
            HostValue::Unit => out.push_str("()"),
            HostValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            HostValue::Int(n) => out.push_str(&n.to_string()),
            HostValue::Range { first, last } => {
                out.push_str(&format!("{first}..{last}"));
            }
            HostValue::Float(x) => out.push_str(&float_literal(*x)),
            HostValue::String(s) => string_literal(&mut out, s),
            HostValue::Opaque(text) => out.push_str(text),
            HostValue::List(xs) => {
                out.push('[');
                items(&mut work, xs, "]");
            }
            HostValue::Tuple(xs) => {
                out.push('(');
                items(&mut work, xs, ")");
            }
            HostValue::Record(fields) if fields.is_empty() => out.push_str("{}"),
            HostValue::Record(fields) => {
                out.push_str("{ ");
                work.push(Piece::Text(" }"));
                for (i, (name, field)) in fields.iter().enumerate().rev() {
                    work.push(Piece::Value(field));
                    work.push(Piece::Label(format!("{name}: ")));
                    if i > 0 {
                        work.push(Piece::Text(", "));
                    }
                }
            }
            HostValue::Variant { family, tag, fields } => {
                // Linked names (`NotFound@util`, spec §11.5) print as their module
                // wrote them, as the runtime prints values.
                let written =
                    |name: &'_ str| name.split_once('@').map_or(name, |(w, _)| w).to_owned();
                if let Family::Named(union) = family
                    && program.constructor(None, tag).ok().as_ref() != Some(family)
                {
                    out.push_str(&written(union));
                    out.push('.');
                }
                out.push_str(&written(tag));
                if !fields.is_empty() {
                    out.push('(');
                    items(&mut work, fields, ")");
                }
            }
        }
    }
    out
}

/// A finite `Float` as a literal: the shortest decimal digits that round-trip
/// (Rust's `Display` for `f64`, which never uses an exponent), with a `.0` added
/// when there is no point, so `1e23` reads back as the same binary64 value.
fn float_literal(x: f64) -> String {
    if !x.is_finite() {
        return format!("{x:?}");
    }
    let mut text = x.to_string();
    if !text.contains('.') {
        text.push_str(".0");
    }
    text
}

/// `s` as a Telos string literal. Telos has the escapes `\n`, `\t`, `\"`, `\\` and
/// `\{`; other characters, including other control characters, are written as is.
fn string_literal(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '{' => out.push_str("\\{"),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    const DECLS: &str = "error NotFound(key: String)\nerror Empty\n\
                         type Door = | Open | Closed\ntype Conn = | Open | Shut\n\
                         type Shape = | Circle(Float) | Dot\ntype More = | ..Shape | Star\n\
                         fn main() -> Int { 1 }\n";

    fn program() -> Program {
        let source = Source::new("t", DECLS).expect("source");
        telos::load(&source).unwrap_or_else(|e| panic!("{e:?}")).into_runtime()
    }

    fn parse(index: usize, text: &str) -> Result<HostValue, String> {
        super::parse(&program(), index, text)
    }

    fn ok(text: &str) -> HostValue {
        parse(1, text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    fn named(union: &str, tag: &str, fields: Vec<HostValue>) -> HostValue {
        HostValue::Variant { family: Family::Named(union.into()), tag: tag.into(), fields }
    }

    #[test]
    fn records_and_declared_constructors() {
        let point = ok("{ y: -2, x: 1, }");
        let fields =
            BTreeMap::from([("x".into(), HostValue::int(1)), ("y".into(), HostValue::int(-2))]);
        assert_eq!(point, HostValue::Record(fields));
        assert_eq!(ok("{}"), HostValue::Record(BTreeMap::new()));
        assert_eq!(ok("Circle(1.5)"), named("Shape", "Circle", vec![HostValue::Float(1.5)]));
        // A spread names the constructors it brings in; the value keeps its declaring union.
        assert_eq!(ok("More.Dot"), named("Shape", "Dot", Vec::new()));
        assert_eq!(ok("Star"), named("More", "Star", Vec::new()));
        assert_eq!(ok("Door.Open"), named("Door", "Open", Vec::new()));
        assert_eq!(
            ok("Some({ door: Conn.Open })"),
            HostValue::some(HostValue::Record(BTreeMap::from([(
                "door".into(),
                named("Conn", "Open", Vec::new())
            )])))
        );
        assert_eq!(ok("Option.None"), HostValue::none());
        for (text, expected) in [
            ("Open", "Open is ambiguous: write Conn.Open or Door.Open"),
            ("Nope(1)", "No constructor or error named Nope"),
            ("Door.Shut", "No constructor Shut in Door"),
            ("Room.Open", "No union named Room"),
            ("Door.", "expected a constructor after `Door.`"),
            ("{ x: 1, x: 2 }", "field x is written twice"),
            ("{ x 1 }", "expected `:` after field x"),
            ("{ 1: 2 }", "expected a field name, found `1`"),
            ("{ x: 1", "missing `}`"),
            ("{ x: 1 y: 2 }", "expected `,` or `}`, found `y`"),
        ] {
            let error = parse(1, text).expect_err(text);
            assert!(error.contains(expected), "{text}: {error}");
        }
    }

    #[test]
    fn rendering_reads_back() {
        let p = program();
        for text in [
            r#""a\"b\n\t\\ \{x} é""#,
            "100000000000000000000000.0",
            "0.30000000000000004",
            "-0.0",
            "123456789012345678901234567890",
            "[1, (2, \"x\"), { a: [], b: Some(None) }]",
            "Door.Open",
            "Closed",
            "Circle(-1.5)",
            "Err(NotFound(\"k\"))",
            "Ok(Empty)",
            "{}",
            "()",
        ] {
            let value = ok(text);
            assert_eq!(render(&p, &value), text, "renders as written");
            assert_eq!(ok(&render(&p, &value)), value, "reads back");
        }
        let tiny = HostValue::Float(f64::from_bits(1));
        assert_eq!(ok(&render(&p, &tiny)), tiny, "the least subnormal is exact");
        assert_eq!(ok(&render(&p, &HostValue::Float(1e300))), HostValue::Float(1e300));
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
    fn ranges_read_and_render_as_their_bounds() {
        let p = program();
        let range = |first: i64, last: i64| HostValue::Range {
            first: Int::from(first),
            last: Int::from(last),
        };
        assert_eq!(ok("1..3"), range(1, 3));
        assert_eq!(ok("-5..-1"), range(-5, -1));
        assert_eq!(ok("3..1"), range(3, 1), "an empty range keeps its bounds");
        assert_eq!(ok("[0..0, (1..2)]"), HostValue::List(vec![range(0, 0), range(1, 2)]));
        for text in ["-5..3", "7..7", "123456789012345678901234567890..-1"] {
            assert_eq!(render(&p, &ok(text)), text, "renders as written");
        }
        for (text, expected) in [
            ("1..", "expected an Int literal after `..`"),
            ("1..x", "expected an Int literal after `..`"),
            ("1..2.5", "expected an Int literal after `..`"),
            ("1.5..2", "unexpected `..` after the value"),
            ("1..2..3", "unexpected `..` after the value"),
            ("..3", "unexpected `..`"),
        ] {
            let error = parse(1, text).expect_err(text);
            assert!(error.contains(expected), "{text}: {error}");
        }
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
