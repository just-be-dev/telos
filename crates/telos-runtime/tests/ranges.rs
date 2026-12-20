//! Inclusive integer ranges at run time (spec §2.3.7): values, evaluation order,
//! iteration without materializing, and range patterns.

use telos_runtime::{Limits, Program, Step, Value, value::format_value};

fn program(text: &str) -> Program {
    let source = telos_core::Source::new("test", text).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    telos_check::prepare(&ast).and_then(|c| Program::load_checked(&c)).expect("loads")
}

fn call(p: &Program, name: &str, args: Vec<Value>) -> String {
    match p.call(name, args) {
        Ok(v) => format_value(&v),
        Err(d) => format!("{}: {}", d.code, d.message),
    }
}

fn run(text: &str) -> String {
    call(&program(text), "main", vec![])
}

#[test]
fn ranges_are_values_that_render_and_compare_by_bounds() {
    assert_eq!(
        run("fn main() { (1..3, -3..-1, 0 - 1..1 + 1, 5..1, [0..0]) }"),
        "(1..3, -3..-1, -1..2, 5..1, [0..0])"
    );
    assert_eq!(
        run("fn main() { (1..3 == 1..3, 1..3 == 1..4, 1..0 == 2..0) }"),
        "(true, false, false)"
    );
    assert_eq!(
        run("fn main() { 99999999999999999999..100000000000000000001 }"),
        "99999999999999999999..100000000000000000001"
    );
}

#[test]
fn bounds_are_evaluated_left_to_right_once() {
    let text = "
fn main() {
    mut trace = 0
    let lo = fn() {
        trace = trace * 10 + 1
        1
    }
    let hi = fn() {
        trace = trace * 10 + 2
        3
    }
    let r = lo()..hi()
    mut seen = 0
    let end = fn() {
        seen = seen + 1
        4
    }
    for i in 0..end() { () }
    (r, trace, seen)
}";
    assert_eq!(run(text), "(1..3, 12, 1)");
}

#[test]
fn for_iterates_every_int_in_order() {
    let p = program(
        "
fn sum(r) {
    mut total = 0
    for i in r { total = total + i }
    total
}
fn digits(lo, hi) {
    mut out = 0
    for d in lo..hi { out = out * 10 + d }
    out
}
fn skip_and_stop() {
    mut out = 0
    for i in 1..100 {
        if i % 2 == 0 { continue }
        if i > 7 { break }
        out = out * 10 + i
    }
    out
}
",
    );
    assert_eq!(call(&p, "digits", vec![Value::int(1), Value::int(5)]), "12345");
    assert_eq!(call(&p, "digits", vec![Value::int(3), Value::int(3)]), "3");
    assert_eq!(call(&p, "digits", vec![Value::int(4), Value::int(3)]), "0");
    assert_eq!(call(&p, "skip_and_stop", vec![]), "1357");
    let r = |a: i64, b: i64| {
        let p = program("fn main(a, b) { a..b }");
        p.call("main", vec![Value::int(a), Value::int(b)]).expect("a range")
    };
    assert_eq!(call(&p, "sum", vec![r(-3, 3)]), "0");
    assert_eq!(call(&p, "sum", vec![r(1, 100)]), "5050");
    // Exact past 64 bits: the counter steps across 2^63.
    let big = program(
        "fn main() {
            mut n = 0
            mut last = 0
            for i in 9223372036854775806..9223372036854775809 { n = n + 1\n last = i }
            (n, last)
        }",
    );
    assert_eq!(call(&big, "main", vec![]), "(4, 9223372036854775809)");
}

#[test]
fn iterating_a_huge_range_holds_no_list() {
    // A list of even 100 items would hit the limit; the range never builds one.
    let p = program(
        "fn main() {
            mut n = 0
            for i in 0..1000000000000 { if i == 200000 { break }\n n = n + 1 }
            n
        }",
    );
    let limits = Limits { max_list_items: 100, ..Limits::default() };
    let mut run = p.start_with("main", vec![], limits).expect("starts");
    // A small step budget also pauses and resumes the loop mid-range.
    let mut pauses = 0;
    let done = loop {
        match run.step(10_000) {
            Step::Paused => pauses += 1,
            other => break other,
        }
    };
    let Step::Done(v) = done else { panic!("{done:?}") };
    assert_eq!(format_value(&v), "200000");
    assert!(pauses > 10, "{pauses}");
}

#[test]
fn range_patterns_match_inclusive_bounds() {
    let p = program(
        "
fn describe(n) {
    match n {
        -9..-1 => \"negative digit\"
        0 => \"zero\"
        1..9 => \"digit\"
        (10..99 | 1000..1000) as k => \"small\"
        _ => \"other\"
    }
}
fn both(p) {
    match p {
        (0..9, true) => 0
        (5..20, _) => 1
        _ => 2
    }
}
",
    );
    let shown: Vec<String> = [-10, -9, -1, 0, 1, 9, 10, 99, 100, 1000, 1001]
        .into_iter()
        .map(|n| call(&p, "describe", vec![Value::int(n)]))
        .collect();
    assert_eq!(
        shown,
        [
            "\"other\"",
            "\"negative digit\"",
            "\"negative digit\"",
            "\"zero\"",
            "\"digit\"",
            "\"digit\"",
            "\"small\"",
            "\"small\"",
            "\"other\"",
            "\"small\"",
            "\"other\""
        ]
    );
    let pair = |n: i64, b: bool| Value::tuple(vec![Value::int(n), Value::Bool(b)]);
    let both: Vec<String> = [pair(7, true), pair(7, false), pair(21, true), pair(-1, true)]
        .into_iter()
        .map(|v| call(&p, "both", vec![v]))
        .collect();
    assert_eq!(both, ["0", "1", "2", "2"]);
}
