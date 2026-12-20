//! Typing and coverage of inclusive integer ranges (spec §2.3.7).

use telos_check::{CheckReport, Status, check};
use telos_core::Source;

fn report(text: &str) -> (Source, CheckReport) {
    let s = Source::new("test.telos", text).expect("small");
    let program = telos_syntax::parse(&s).expect("parses");
    let r = check(&program);
    (s, r)
}

#[track_caller]
fn verified(text: &str) -> CheckReport {
    let (s, r) = report(text);
    let rendered: Vec<String> = r.diagnostics.iter().map(|d| d.render(&s)).collect();
    assert_eq!(r.status, Status::Verified, "{}", rendered.join("\n"));
    r
}

/// `code@line:column message` for each diagnostic of a rejected program.
#[track_caller]
fn rejected(text: &str) -> Vec<String> {
    let (s, r) = report(text);
    assert_eq!(r.status, Status::Rejected, "{text}");
    r.diagnostics
        .iter()
        .map(|d| {
            let at = d.span.map_or_else(
                || "?".to_owned(),
                |sp| {
                    let p = s.position(sp.start);
                    format!("{}:{}", p.line, p.utf8_column)
                },
            );
            format!("{}@{at} {}", d.code, d.message)
        })
        .collect()
}

#[test]
fn ranges_have_type_range_and_iterate_ints() {
    let r = verified(
        "
fn span(lo: Int, hi: Int) { lo..hi }
fn sum(r: Range) -> Int {
    mut total = 0
    for i in r { total = total + i }
    total
}
fn evens(n) {
    mut count = 0
    for i in 0..n - 1 {
        i % 2 == 0 ? { count = count + 1 }
    }
    count
}
fn same(a: Range) { a == 1..3 }
fn main() { (sum(span(1, 4)), evens(10), same(1..3), [0..1, 2..3]) }
",
    );
    assert_eq!(r.types["span"], "fn(Int, Int) -> Range");
    assert_eq!(r.types["sum"], "fn(Range) -> Int");
    assert_eq!(r.types["evens"], "fn(Int) -> Int");
    assert_eq!(r.types["same"], "fn(Range) -> Bool");
    assert_eq!(r.types["main"], "fn() -> (Int, Int, Bool, List<Range>)");
}

#[test]
fn bounds_and_operands_are_checked() {
    assert_eq!(
        rejected("fn f() { 1.5..\"a\" }"),
        [
            "type-mismatch@1:10 .. bound: expected Int, found Float",
            "type-mismatch@1:15 .. bound: expected Int, found String",
        ]
    );
    assert_eq!(
        rejected("fn f() { (1..2)..3 }"),
        ["type-mismatch@1:12 .. bound: expected Int, found Range"]
    );
    assert_eq!(
        rejected("fn f() { (1..2) < 3 }"),
        ["type-mismatch@1:12 < operand: expected Int, found Range"]
    );
    assert_eq!(
        rejected("fn f() { for x in 3 { x } }"),
        [
            "type-mismatch@1:19 for expects a source with an Iterate implementation, found Int: no implementation of Iterate<Int, _, _> is in scope (spec §2.2)"
        ]
    );
    // §2.3.8: a String has no default traversal; the hint names String.scalars.
    assert_eq!(
        rejected("fn f(s: String) { for c in s { c } }"),
        [
            "type-mismatch@1:28 for cannot traverse a String: it could mean bytes, Unicode scalar values or grapheme clusters. Write String.scalars(text) for its scalar values"
        ]
    );
    // A range is not a list.
    assert_eq!(
        rejected("fn f(xs: List<Int>) { xs }\nfn g() { f(1..3) }"),
        ["type-mismatch@2:13 Argument 1 of f: expected List<Int>, found Range"]
    );
}

#[test]
fn range_patterns_match_ints() {
    let r = verified(
        "
fn describe(n: Int) -> String {
    match n {
        n when n < 0 => \"negative\"
        0 => \"zero\"
        1..9 => \"digit\"
        (10..99 | 100..999) as small => \"small\"
        _ => \"large\"
    }
}
fn pair(p: (Int, Bool)) -> Int {
    match p {
        (0..9, true) => 0
        (5..20, _) => 1
        (3..12, false) => 2
        _ => 3
    }
}
",
    );
    assert_eq!(r.types["describe"], "fn(Int) -> String");
    assert_eq!(
        rejected("fn f(s: String) {\n match s {\n 1..3 => 0\n _ => 1\n }\n}"),
        ["pattern@3:2 Pattern 1..3 cannot match: expected Int, found String"]
    );
    assert_eq!(
        rejected("fn f(n: Int) {\n match n {\n 9..1 => 0\n _ => 1\n }\n}"),
        ["pattern@3:2 The range pattern 9..1 matches nothing: its start is above its end"]
    );
}

#[test]
fn int_matches_still_need_a_catch_all() {
    assert_eq!(
        rejected("fn f(n: Int) {\n match n {\n -100..100 => 0\n 101 => 1\n }\n}"),
        ["non-exhaustive@2:2 This match does not cover _; add an arm for it or a catch-all _"]
    );
}

#[test]
fn arms_covered_by_earlier_ranges_are_unreachable() {
    let unreachable = |arms: &str, line: usize, arm: &str| {
        let text = format!("fn f(n: Int) {{\n match n {{\n{arms}\n _ => 0\n }}\n}}");
        assert_eq!(
            rejected(&text),
            [format!(
                "unreachable@{line}:1 This match arm {arm} is unreachable; earlier arms match first"
            )],
            "{arms}"
        );
    };
    // By one earlier range, by a union of several, and across negative bounds.
    unreachable("1..9 => 1\n5 => 2", 4, "5");
    unreachable("1..9 => 1\n3..4 => 2", 4, "3..4");
    unreachable("1..5 => 1\n6..9 => 2\n3..7 => 3", 5, "3..7");
    unreachable("-5..-1 => 1\n0 => 2\n1..5 => 3\n-3..3 => 4", 6, "-3..3");
    unreachable("1 | 2 | 3 => 1\n1..3 => 2", 4, "1..3");
    // Ranges compose with tuples: (3..12, true) is covered by the first two rows.
    let text = "fn f(p: (Int, Bool)) {\n match p {\n(0..9, true) => 0\n(5..20, _) => 1\n(3..12, true) => 2\n _ => 3\n }\n}";
    assert_eq!(
        rejected(text),
        ["unreachable@5:1 This match arm (3..12, true) is unreachable; earlier arms match first"]
    );
    // A partly covered arm is reachable.
    verified("fn f(n: Int) {\n match n {\n1..5 => 1\n7..9 => 2\n3..8 => 3\n _ => 0\n }\n}");
}

#[test]
fn operation_clauses_use_ranges_as_literal_sets() {
    let r = verified(
        "
effect Pick =
    | Choose(Int) -> Int
impl picker() for Pick {
    Choose(1..5) => 1
    Choose(6..9) => 2
}
fn main() { Pick.Choose(1) given picker() }
",
    );
    let warnings: Vec<&str> = r.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(
        warnings,
        [
            "impl picker does not handle Pick.Choose(_); literal patterns leave values to fail at dispatch"
        ]
    );
    let text = "
effect Pick =
    | Choose(Int) -> Int
impl picker() for Pick {
    Choose(1..9) => 1
    Choose(4) => 2
    Choose(_) => 3
}
fn main() { Pick.Choose(1) given picker() }
";
    let (_, r) = report(text);
    assert!(r.diagnostics.iter().any(|d| d.message.contains("unreachable")), "{:?}", r.diagnostics);
}
