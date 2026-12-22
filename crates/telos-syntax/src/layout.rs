//! Lossless token input for source tooling. The parser supplies only syntactic
//! roles that cannot be recovered from token spelling alone; layout decisions
//! (spaces, indentation, line breaks) belong to the formatter.

use telos_core::{Diagnostic, Source};

use crate::{
    lexer::{Symbol, Token, TokenKind},
    parser,
};

/// Syntactic role of a token whose spelling alone is ambiguous.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutRole {
    /// No special role.
    Plain,
    /// An opening type argument or parameter angle bracket.
    GenericOpen,
    /// A closing type argument or parameter angle bracket.
    GenericClose,
    /// Opening brace of a statement/arm/declaration body.
    BlockOpen,
    /// Closing brace of a statement/arm/declaration body.
    BlockClose,
    /// Opening brace of a selective import.
    ImportOpen,
    /// Closing brace of a selective import.
    ImportClose,
    /// A module path separator.
    Tight,
    /// Leading dot selecting a contextual constructor.
    ConstructorDot,
    /// Prefix minus.
    Prefix,
    /// Range operator.
    Range,
    /// Postfix forwarding.
    Postfix,
    /// A conditional operator or the first character of a multi-token infix operator.
    Infix,
    /// Second character of a multi-token operator.
    Joined,
    /// Bar before a later alternative of a type, effect, error set or machine state.
    Variant,
    /// Bar before the first alternative, which may be left out on the line of the `=`.
    VariantFirst,
    /// Bar before the only alternative, without which it would be a type: `type T = | A`.
    VariantOnly,
    /// First token of a first alternative written without its bar.
    VariantName,
    /// Opening parenthesis of arguments or parameters.
    CallOpen,
    /// Redundant delimiter of an empty argument list before a trailing closure.
    ClosureParen,
    /// Opening bracket of an index.
    IndexOpen,
    /// A line comment.
    Comment,
}

impl LayoutRole {
    /// Telos constructor of the corresponding Role, used at the host boundary.
    #[must_use]
    pub const fn constructor(self) -> &'static str {
        match self {
            Self::Plain => "Plain",
            Self::GenericOpen => "GenericOpen",
            Self::GenericClose => "GenericClose",
            Self::BlockOpen => "BlockOpen",
            Self::BlockClose => "BlockClose",
            Self::ImportOpen => "ImportOpen",
            Self::ImportClose => "ImportClose",
            Self::Tight => "PathSeparator",
            Self::ConstructorDot => "ConstructorDot",
            Self::Prefix => "PrefixMinus",
            Self::Range => "RangeOp",
            Self::Postfix => "PostfixForward",
            Self::Infix => "Infix",
            Self::Joined => "Joined",
            Self::Variant => "Variant",
            Self::VariantFirst => "VariantFirst",
            Self::VariantOnly => "VariantOnly",
            Self::VariantName => "VariantName",
            Self::CallOpen => "CallOpen",
            Self::ClosureParen => "ClosureParen",
            Self::IndexOpen => "IndexOpen",
            Self::Comment => "Comment",
        }
    }
}

/// An original source token (including comments), with its preceding trivia.
/// Strings and interpolations are opaque source slices, not decoded literals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutToken<'a> {
    /// Original spelling, including escapes and comments.
    pub text: &'a str,
    /// Parser-assigned syntactic role.
    pub role: LayoutRole,
    /// Number of LF line breaks between this token and the preceding token.
    pub breaks: usize,
    /// Whether there was no whitespace between the tokens.
    pub adjacent: bool,
}

/// Parse a module and recover the exact token and comment spellings in order.
///
/// # Errors
/// A lexical or syntax diagnostic. Imports do not need to resolve for formatting.
pub fn tokens(source: &Source) -> Result<Vec<LayoutToken<'_>>, Diagnostic> {
    let (_, tokens, roles) = parser::parse_layout(source)?;
    Ok(lossless(source, &tokens, roles))
}

fn lossless<'a>(
    source: &'a Source,
    tokens: &[Token],
    roles: Vec<LayoutRole>,
) -> Vec<LayoutToken<'a>> {
    let text = source.text();
    let mut result = Vec::new();
    let mut previous = 0;
    for (token, role) in tokens.iter().zip(roles) {
        let start = token.span.start as usize;
        let end = token.span.end as usize;
        // Lexer trivia consists exclusively of whitespace and // comments.
        let mut scan = previous;
        while let Some(offset) = text[scan..start].find("//") {
            let comment_start = scan + offset;
            let comment_end =
                text[comment_start..start].find('\n').map_or(start, |n| comment_start + n);
            let spelling_end = comment_end - usize::from(text[..comment_end].ends_with('\r'));
            push(&mut result, text, previous, comment_start, spelling_end, LayoutRole::Comment);
            previous = spelling_end;
            scan = comment_end;
        }
        if token.kind != TokenKind::Eof {
            push(&mut result, text, previous, start, end, role);
            previous = end;
        }
    }
    result
}

fn push<'a>(
    out: &mut Vec<LayoutToken<'a>>,
    text: &'a str,
    previous: usize,
    start: usize,
    end: usize,
    role: LayoutRole,
) {
    out.push(LayoutToken {
        text: &text[start..end],
        role,
        breaks: text[previous..start].bytes().filter(|b| *b == b'\n').count(),
        adjacent: previous == start,
    });
}

/// Verify a rewrite of whitespace, optional closure parentheses and the optional
/// bar before a first alternative.
/// All other lexemes and comments must survive
/// verbatim, including adjacency at the grammar's multi-token operators.
/// Reparse with the candidate's newline flags and the original spans, then
/// compare the *entire* AST (including imports, visibility and desugarings).
/// This avoids dropping AST fields to compare trees or comparing source offsets.
///
/// Returns false on an invalid source or candidate, changed syntax, or a lost
/// or changed comment.
#[must_use]
pub fn preserves(original: &Source, candidate: &Source) -> bool {
    let Ok((module, mut before, roles)) = parser::parse_layout(original) else {
        return false;
    };
    let Ok((_, after, new_roles)) = parser::parse_layout(candidate) else {
        return false;
    };
    // Normalize only parser-designated empty argument lists. Reparse the
    // shortened text so call anchors and all following offsets match before
    // applying the ordinary full-tree and trivia checks.
    if roles != new_roles && roles.contains(&LayoutRole::ClosureParen) {
        let mut text = String::with_capacity(original.text().len());
        let mut start = 0;
        for (pair, marks) in before.windows(2).zip(roles.windows(2)) {
            if marks == [LayoutRole::ClosureParen; 2] {
                text.push_str(&original.text()[start..pair[0].span.start as usize]);
                start = pair[1].span.end as usize;
            }
        }
        text.push_str(&original.text()[start..]);
        return Source::new(original.name(), text).is_ok_and(|short| preserves(&short, candidate));
    }
    // Give the original's first alternatives the bars the candidate's have. Where
    // dropping or adding one changes the meaning, the edited text no longer parses
    // or its tree differs.
    if let Some(text) = with_bars_of(original, (&before, &roles), &new_roles) {
        return Source::new(original.name(), text).is_ok_and(|same| preserves(&same, candidate));
    }
    // Compare roles with the real whitespace before replaying the original
    // spans. In particular, `x?>0` and `x? > 0` both compare after propagation,
    // whereas `x ?> 0` is a reversed conditional.
    if roles != new_roles {
        return false;
    }
    let original_pieces = lossless(original, &before, roles);
    let candidate_pieces = lossless(candidate, &after, new_roles);
    if !original_pieces.iter().map(|t| t.text).eq(candidate_pieces.iter().map(|t| t.text))
        || before.len() != after.len()
    {
        return false;
    }
    // Optional access and propagation followed by a field read have the
    // same layout roles. Preserve adjacency for that pair explicitly.
    for (a, b) in before.windows(2).zip(after.windows(2)) {
        if matches!(a[0].kind, TokenKind::Symbol(Symbol::Question))
            && matches!(a[1].kind, TokenKind::Symbol(Symbol::Dot))
            && (a[0].span.end == a[1].span.start) != (b[0].span.end == b[1].span.start)
        {
            return false;
        }
    }
    // Check tokens separately from trivia so a comment cannot be substituted
    // for a token or vice versa, even if their spelling matched.
    for (a, b) in before.iter_mut().zip(&after) {
        if original.slice(a.span) != candidate.slice(b.span) {
            return false;
        }
        a.newline_before = b.newline_before;
    }
    parser::reparse(original, before).is_ok_and(|tree| tree == module)
}

/// The original with a bar before exactly those first alternatives that have one in
/// the candidate, or `None` when they already agree (or cannot be paired up).
fn with_bars_of(
    original: &Source,
    (tokens, roles): (&[Token], &[LayoutRole]),
    candidate: &[LayoutRole],
) -> Option<String> {
    let first = |role: &LayoutRole| {
        matches!(role, LayoutRole::VariantFirst | LayoutRole::VariantName).then_some(*role)
    };
    let wanted: Vec<_> = candidate.iter().filter_map(first).collect();
    let found: Vec<_> =
        tokens.iter().zip(roles).filter_map(|(t, role)| Some((t.span, first(role)?))).collect();
    if found.len() != wanted.len() || found.iter().map(|(_, role)| role).eq(&wanted) {
        return None;
    }
    let mut text = String::with_capacity(original.text().len() + 2 * wanted.len());
    let mut copied = 0;
    for ((span, role), wanted) in found.iter().zip(&wanted) {
        if role == wanted {
            continue;
        }
        text.push_str(&original.text()[copied..span.start as usize]);
        if *wanted == LayoutRole::VariantFirst {
            text.push_str("| ");
            copied = span.start as usize;
        } else {
            copied = span.end as usize;
        }
    }
    text.push_str(&original.text()[copied..]);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(text: &str) -> Source {
        Source::new("test.telos", text).expect("source fits")
    }

    #[test]
    fn lossless_trivia_and_parser_roles() {
        let src = source(
            r#"// 한글
import std/iterate.{first}
fn f<T>(x:List<T>) { // after brace
    let s = "// a \{literal} {x}"
    let y = A < B
    let z = Protocol<T>.request
    mut n = - 3
    n += 2
    x ?? y
}
// end"#,
        );
        let tokens = tokens(&src).expect("parsed");
        let marked: Vec<_> = tokens
            .iter()
            .filter(|t| t.role != LayoutRole::Plain)
            .map(|t| (t.text, t.role))
            .collect();
        use LayoutRole::*;
        assert_eq!(
            marked,
            [
                ("// 한글", Comment),
                ("/", Tight),
                ("{", ImportOpen),
                ("}", ImportClose),
                ("<", GenericOpen),
                (">", GenericClose),
                ("(", CallOpen),
                ("<", GenericOpen),
                (">", GenericClose),
                ("{", BlockOpen),
                ("// after brace", Comment),
                ("<", GenericOpen),
                (">", GenericClose),
                ("-", Prefix),
                ("=", Joined),
                ("?", Infix),
                ("?", Joined),
                ("}", BlockClose),
                ("// end", Comment),
            ]
        );
        assert!(tokens.iter().any(|t| t.text == r#""// a \{literal} {x}""#));
    }

    #[test]
    fn replay_detects_tree_changes_even_when_lexemes_are_identical() {
        assert!(preserves(&source("fn f(){1+2}"), &source("fn f() {\n    1 + 2\n}\n")));
        assert!(preserves(&source("fn f(){ g() {} }"), &source("fn f(){ g {} }")));
        assert!(!preserves(&source("fn f(){ g() {} }"), &source("fn f(){ g\n{} }")));
        assert!(!preserves(&source("fn f(){ while g() {} }"), &source("fn f(){ while g {} }")));
        assert!(!preserves(&source("fn f(){ g()() {} }"), &source("fn f(){ g() {} }")));
        assert!(!preserves(&source("fn f(){ x\n(1) }"), &source("fn f(){ x(1) }")));
        assert!(!preserves(&source("fn f(){ x? .y }"), &source("fn f(){ x?.y }")));
        assert!(!preserves(&source("fn f(){ x ?? y }"), &source("fn f(){ x? ?y }")));
        assert!(preserves(&source("fn f(){ x?>0 }"), &source("fn f(){ x? > 0 }")));
        assert!(!preserves(&source("fn f(){ x? > 0 }"), &source("fn f(){ x ?> 0 }")));
        assert!(!preserves(&source("fn f(){ x ? -1 }"), &source("fn f(){ x? - 1 }")));
        assert!(!preserves(&source("fn f(){ //keep\n1 }"), &source("fn f(){ 1 }")));
        assert!(!preserves(&source("fn f(){ 01 }"), &source("fn f(){ 1 }")));
        assert!(preserves(&source("type T = | A | B"), &source("type T = A | B")));
        assert!(preserves(&source("type T = A | B"), &source("type T =\n| A\n| B")));
        assert!(preserves(&source("type T = | A(Int)"), &source("type T = A(Int)")));
        assert!(!preserves(&source("type T = | A"), &source("type T = A")));
        assert!(!preserves(&source("type T = A"), &source("type T = | A")));
        assert!(!preserves(&source("type T = | A | B"), &source("type T = A | C")));
        assert!(!preserves(&source("type T = | // c\nA | B"), &source("type T = A | B")));
        assert!(preserves(
            &source("// café\r\nfn f(){ 1 }"),
            &source("// café\nfn f() {\n    1\n}\n")
        ));
    }
}
