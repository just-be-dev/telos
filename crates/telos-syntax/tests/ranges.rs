//! Inclusive integer ranges (spec §2.3.7): `..` in expressions and patterns, and the
//! integer interval arithmetic coverage uses.

use telos_core::Source;
use telos_syntax::ast::{IntInterval, IntLiteral, split_intervals};
use telos_syntax::{dump::dump, parse};

fn source(text: &str) -> Source {
    Source::new("test.telos", text).expect("small")
}

/// The dump of the body of `fn main(n, r) { <body> }`'s one expression.
fn expr(body: &str) -> String {
    let source = source(&format!("fn main(n, r) {{ {body} }}"));
    let program = parse(&source).unwrap_or_else(|e| panic!("{}", e.render(&source)));
    let text = dump(&program, &source);
    let start = text.find("(expr ").expect("an expression statement");
    text[start..].to_owned()
}

/// The dump of `fn main(n) { match n { <arms> } }`.
fn arms(arms: &str) -> String {
    let source = source(&format!("fn main(n) {{\n match n {{\n{arms}\n }}\n}}"));
    let program = parse(&source).unwrap_or_else(|e| panic!("{}", e.render(&source)));
    dump(&program, &source)
}

/// The rendered syntax error of `text`.
fn rejected(text: &str) -> String {
    let source = source(text);
    parse(&source).expect_err("should not parse").render(&source)
}

#[test]
fn range_binds_between_arithmetic_and_comparison() {
    let e = expr("0..n - 1 == r");
    assert!(e.contains("(binary == @1:26 (binary .. @1:18 (int 0 @1:17) (binary - @1:22"), "{e}");
    let e = expr("1 + 2..3 * n");
    assert!(e.contains("(binary .. @1:22 (binary + "), "{e}");
    assert!(e.contains("(binary * "), "{e}");
    let e = expr("-3..-1");
    assert!(e.contains("(binary .. @1:19 (neg @1:17"), "{e}");
    let e = expr("n..r && true");
    assert!(e.contains("(binary && @1:22 (binary .. "), "{e}");
}

#[test]
fn ranges_do_not_chain_or_continue_lines() {
    assert!(
        rejected("fn main() { 1..2..3 }").contains("Ranges do not chain: write a..b, not a..b..c"),
    );
    // Like every binary operator, `..` at the start of a line does not continue the
    // expression before it.
    assert!(rejected("fn main() {\n  let r = 1\n    ..3\n  r\n}").contains("Unexpected '..'"));
    // Parentheses build a range from a range, which the checker then rejects.
    assert!(expr("(1..2)..3").contains("(binary .. "));
}

#[test]
fn range_patterns_take_integer_literal_bounds() {
    let d = arms("-3..-1 => 0\n1..2 | 5 as x => 1\n(0..9, 10..10) => 2\n_ => 3");
    assert!(d.contains("(range -3 -1)"), "{d}");
    assert!(d.contains("(range 1 2)"), "{d}");
    assert!(d.contains("(range 0 9)"), "{d}");
    assert!(d.contains("(range 10 10)"), "{d}");
    let huge = "123456789012345678901234567890";
    assert!(arms(&format!("-{huge}..{huge} => 0")).contains(&format!("(range -{huge} {huge})")));
    for (bad, message) in [
        ("fn f(n) {\n match n {\n x..3 => 0\n }\n}", "bounds must be integer literals"),
        ("fn f(n) {\n match n {\n 1..x => 0\n }\n}", "but found 'x'"),
        ("fn f(n) {\n match n {\n 1..2.5 => 0\n }\n}", "but found"),
        ("fn f(n) {\n match n {\n \"a\"..\"b\" => 0\n }\n}", "bounds must be integer literals"),
        ("fn f(n) {\n match n {\n 1..2..3 => 0\n }\n}", "Range patterns do not chain"),
    ] {
        let r = rejected(bad);
        assert!(r.contains(message), "{bad}: {r}");
    }
}

fn int(n: i64) -> IntLiteral {
    let digits = n.unsigned_abs().to_string();
    IntLiteral::from_digits(n < 0, &digits).expect("digits")
}

fn interval(a: i64, b: i64) -> IntInterval {
    (int(a), int(b))
}

#[test]
fn integer_literals_order_and_step_exactly() {
    let mut xs: Vec<IntLiteral> = [10, -1, 0, 9, -10, 1, -9].into_iter().map(int).collect();
    xs.sort();
    let shown: Vec<String> = xs.iter().map(ToString::to_string).collect();
    assert_eq!(shown, ["-10", "-9", "-1", "0", "1", "9", "10"]);
    for n in [-1001, -100, -10, -9, -1, 0, 1, 9, 10, 99, 100, 999] {
        assert_eq!(int(n).succ(), int(n + 1), "{n} + 1");
        assert_eq!(int(n).pred(), int(n - 1), "{n} - 1");
    }
    let huge = IntLiteral::from_digits(false, "99999999999999999999999999999").expect("digits");
    assert_eq!(huge.succ().to_string(), "100000000000000000000000000000");
    assert_eq!(huge.negated().pred().to_string(), "-100000000000000000000000000000");
}

#[test]
fn intervals_split_at_every_boundary() {
    // The pieces of a union: disjoint, ascending, each wholly inside some cut.
    let cuts = [interval(1, 5), interval(3, 9), interval(12, 12)];
    assert_eq!(
        split_intervals(None, &cuts),
        [interval(1, 2), interval(3, 5), interval(6, 9), interval(12, 12)]
    );
    // Within a case: every integer of it, split where a cut starts or ends inside it.
    assert_eq!(
        split_intervals(Some(&interval(0, 10)), &cuts),
        [interval(0, 0), interval(1, 2), interval(3, 5), interval(6, 9), interval(10, 10)]
    );
    assert_eq!(split_intervals(Some(&interval(6, 8)), &cuts), [interval(6, 8)]);
    // Empty cuts are ignored; an empty case has no pieces.
    assert_eq!(split_intervals(None, &[interval(3, 1)]), []);
    assert_eq!(split_intervals(Some(&interval(3, 1)), &cuts), []);
}
