//! `match` (spec §2.2–2.3), intrinsic errors and their propagation (§8.1–8.3), and
//! checker-directed completion (§8.3.2) through [`Program::load_elaborated`].

use telos_core::{Source, Span};
use telos_runtime::completion::{Insertion, Target, Wrap};
use telos_runtime::{Limits, Program, Step, Value, value::format_value};

fn parse(text: &str) -> (Source, telos_syntax::ast::Program) {
    let source = Source::new("test", text).expect("small");
    let ast = telos_syntax::parse(&source).expect("parses");
    (source, ast)
}

fn program(text: &str) -> Program {
    telos_check::prepare(&parse(text).1).and_then(|c| Program::load_checked(&c)).expect("loads")
}

fn run(text: &str) -> String {
    show(program(text).call("main", vec![]))
}

fn show(result: Result<Value, telos_core::Diagnostic>) -> String {
    match result {
        Ok(v) => format_value(&v),
        Err(d) => format!("{}: {}", d.code, d.message),
    }
}

/// The load error of `text`: code, `line:column` and message.
fn load_error(text: &str) -> String {
    let (source, ast) = parse(text);
    let d = telos_check::prepare(&ast)
        .and_then(|c| Program::load_checked(&c))
        .expect_err("rejected at load");
    let (line, col) = d.js_location(&source).expect("located");
    format!("{} {line}:{col} {}", d.code, d.message)
}

// --- matching ------------------------------------------------------------------------

#[test]
fn arms_are_tried_in_order_and_bind_in_their_own_scope() {
    let text = "error NotFound(id: Int)\n\
        fn classify(v) {\n\
            match v {\n\
                (0, _) => \"zero\"\n\
                ((n, true) | (n, false)) as pair => describe(n, pair)\n\
            }\n\
        }\n\
        fn describe(n, pair) { n > 9 ? { \"big\" } ?? { \"small\" } }\n\
        fn result(r) {\n\
            match r {\n\
                Ok(Ok(x) as inner) => (x, inner)\n\
                Ok(Err(NotFound(id))) => (id, 0)\n\
                Ok(Err(_)) => (-1, 0)\n\
                Err(e) => (0, 0)\n\
            }\n\
        }\n\
        fn main() {\n\
            let x = 1\n\
            let shadow = match 5 { x => x }\n\
            (classify((0, true)), classify((10, false)), classify((3, true)), shadow, x)\n\
        }";
    let p = program(text);
    assert_eq!(show(p.call("main", vec![])), "(\"zero\", \"big\", \"small\", 5, 1)");
    let nested = Value::ok(Value::ok(Value::int(7)));
    assert_eq!(show(p.call("result", vec![nested])), "(7, Ok(7))");
    let not_found = Value::ok(Value::err(Value::error("NotFound", vec![Value::int(4)])));
    assert_eq!(show(p.call("result", vec![not_found])), "(4, 0)");
}

#[test]
fn literals_strings_bools_unit_and_the_option_prelude() {
    let text = "fn name(s) {\n\
            match s {\n\
                \"a\" => 1\n\
                \"b\" | \"c\" => 2\n\
                _ => 3\n\
            }\n\
        }\n\
        fn flag(b) { match b { true => \"yes\"\n false => \"no\" } }\n\
        fn opt(o) { match o { Some(n) => n\n None => 0 } }\n\
        fn main() {\n\
            (name(\"a\"), name(\"c\"), name(\"z\"), flag(false), match () { () => 9 }, opt(Some(4)), opt(None))\n\
        }";
    assert_eq!(run(text), "(1, 2, 3, \"no\", 9, 4, 0)");
}

#[test]
fn a_value_no_arm_covers_is_a_defect() {
    // Open error sets count as covered by the cases written (§2.3.4); other errors
    // reach run time.
    let text = "error NotFound\nerror Denied\n\
        fn main() {\n  match Err(Denied) {\n    Err(NotFound) => 1\n    Ok(x) => x\n  }\n}";
    assert_eq!(run(text), "non-exhaustive: Defect: no match arm covers Err(Denied)");
}

#[test]
fn matches_run_with_the_collector_and_bounded_scopes() {
    let text = "fn walk(n, acc) {\n\
            match (n, acc) {\n\
                (0, a) => a\n\
                (m, a) as pair => walk(m - 1, Some((pair, a)))\n\
            }\n\
        }\n\
        fn depth(t) { match t { Some((_, rest)) => 1 + depth(rest)\n None => 0 } }\n\
        fn main() { depth(walk(20000, None)) }";
    let p = program(text);
    let limits = Limits { max_scopes: 2_000, ..Limits::default() };
    // The tree walker gives each arm a scope; the register VM binds arms in
    // registers, so it needs none.
    for (p, collects) in [(p.reference(), true), (p, false)] {
        let mut r = p.start_with("main", vec![], limits).expect("starts");
        let Step::Done(v) = r.step(u64::MAX) else { panic!("finishes") };
        assert_eq!(format_value(&v), "20000");
        if collects {
            assert!(r.machine().heap().collections() > 5);
        }
    }
}

// --- load-time checks ----------------------------------------------------------------

#[test]
fn patterns_are_checked_when_the_program_loads() {
    let cases = [
        (
            "fn main() {\n  match 1 {\n    Nope(x) => x\n    _ => 0\n  }\n}",
            "pattern 3:5 Unknown constructor Nope in a pattern",
        ),
        (
            "error E(a: Int)\nfn main() { match 1 { E(x, y) => x\n _ => 0 } }",
            "pattern 2:23 E has 1 field(s) but the pattern gives 2",
        ),
        (
            "fn main() {\n  match (1, 2) {\n    (x, x) => x\n  }\n}",
            "pattern 3:5 x is bound twice in one pattern; use a different name",
        ),
        (
            "fn main() {\n  match Ok(1) {\n    Ok(x) | Err(_) => 0\n  }\n}",
            "pattern 3:5 The alternatives of a pattern must bind the same names: {x} vs {}",
        ),
        (
            "fn main() {\n  match 1 {\n    _ => 0\n    1 => 1\n  }\n}",
            "unreachable 4:5 This match arm 1 is unreachable; earlier arms match first",
        ),
        (
            "fn main() {\n  match Ok(1) {\n    Ok(_) => 0\n  }\n}",
            "non-exhaustive 2:3 This match does not cover Err(_); add an arm for it or a catch-all _",
        ),
        (
            "fn main() {\n  match 1 {\n    1 => 0\n  }\n}",
            "non-exhaustive 2:3 This match does not cover _; add an arm for it or a catch-all _",
        ),
        (
            "fn main() {\n  match 1 {\n    1 => 0\n    \"a\" => 1\n    _ => 2\n  }\n}",
            "pattern 2:3 Patterns of different kinds in one position: 1 and \"a\"",
        ),
        (
            // The outer match is checked before the one nested in its arm.
            "fn main() {\n  match 1 {\n    _ => match 2 { Nope => 0 }\n    2 => 0\n  }\n}",
            "unreachable 4:5 This match arm 2 is unreachable; earlier arms match first",
        ),
        (
            // Inside a lambda too.
            "fn main() {\n  let f = fn(o) { match o { Some(_) => 1 } }\n  f\n}",
            "non-exhaustive 2:19 This match does not cover None; add an arm for it or a catch-all _",
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(load_error(text), expected, "{text}");
    }
}

#[test]
fn a_pattern_may_name_an_error_declared_later() {
    let text = "fn main() { match Err(Late) { Err(Late) => 1\n Ok(_) => 0 } }\nerror Late";
    assert_eq!(run(text), "1");
}

// --- intrinsic errors and propagation (§8) ---------------------------------------------

#[test]
fn failures_propagate_left_to_right_to_the_nearest_function() {
    let text = "error First\nerror Second\n\
        fn first() { First }\n\
        fn second() { Second }\n\
        fn both() { (first()!, second()!) }\n\
        fn scrutinee() { match first()! { _ => 1 } }\n\
        fn in_arm(v) { match v { 0 => Second\n n => n } }\n\
        fn handled() { match both() { Err(First) => \"first\"\n Err(_) => \"other\"\n Ok(_) => \"ok\" } }\n\
        fn main() { (both(), scrutinee(), in_arm(0), in_arm(3), handled()) }";
    assert_eq!(run(text), "(Err(First), Err(First), Err(Second), Ok(3), \"first\")");
}

#[test]
fn an_error_value_in_a_match_arm_fails_even_where_it_could_be_captured() {
    // Arm bodies are tails: `Err(match ...)` does not capture the arm's error value.
    let text = "error Oops\nfn f() { Err(match 1 { _ => Oops }) }\nfn main() { f() }";
    assert_eq!(run(text), "Err(Oops)");
}

// --- completion (§8.3.2) ---------------------------------------------------------------

/// The span of the `nth` occurrence of `needle` in `text`.
fn at(text: &str, needle: &str, nth: usize) -> Span {
    let start = text.match_indices(needle).nth(nth).expect("occurs").0;
    let start = u32::try_from(start).expect("small");
    Span { start, end: start + u32::try_from(needle.len()).expect("small") }
}

fn elaborated(text: &str, insertions: &[(Span, Wrap, Target)]) -> Program {
    let (_, ast) = parse(text);
    let insertions =
        insertions.iter().map(|&(span, wrap, target)| Insertion { span, wrap, target });
    Program::load_elaborated(&ast, insertions).expect("loads")
}

#[test]
fn the_checker_decides_every_wrap() {
    let text = "error Missing\n\
        fn find(k) { k == 1 ? { 10 } ?? k == 2 ? { Missing } ?? { 30 } }\n\
        fn opt(k) { match k { 0 => 100\n _ => 500 } }\n\
        fn both(k) { 77 }\n\
        fn unwrapped(k) { find(k)!\n 1 }\n\
        fn ends_in_let() { let a = 1 }\n\
        fn empty() {}\n\
        fn main() { (find(1), find(2), find(3), opt(0), opt(1), both(0), unwrapped(1), unwrapped(2), ends_in_let(), empty()) }";
    let p = elaborated(
        text,
        &[
            (at(text, "10", 0), Wrap::Ok, Target::Value),
            (at(text, "30", 0), Wrap::Ok, Target::Value),
            (at(text, "100", 0), Wrap::Some, Target::Value),
            (at(text, "500", 0), Wrap::Some, Target::Value),
            (at(text, "77", 0), Wrap::OkSome, Target::Value),
            (at(text, "let a = 1", 0), Wrap::Ok, Target::Value),
            (at(text, "{}", 0), Wrap::Some, Target::Value),
        ],
    );
    // `unwrapped` has no insertion: the reference would wrap its `1` because of `!`,
    // an elaborated program does exactly what the checker recorded. A failure still
    // completes as `Err` (§8.3.1).
    assert_eq!(
        show(p.call("main", vec![])),
        "(Ok(10), Err(Missing), Ok(30), Some(100), Some(500), Ok(Some(77)), 1, Err(Missing), Ok(()), Some(()))"
    );
    let inferred = program(text);
    assert_eq!(
        show(inferred.call("unwrapped", vec![Value::int(1)])),
        "Ok(1)",
        "the reference's run-time rule"
    );
}

#[test]
fn an_unpaired_conditional_in_tail_position_is_one_tail() {
    let text = "fn f(a, b) { a ? { 1 } ?? b ? { () } }\nfn main() { (f(true, false), f(false, true), f(false, false)) }";
    let inner = at(text, "b ? { () }", 0);
    let p = elaborated(
        text,
        &[(at(text, "1", 0), Wrap::Some, Target::Value), (inner, Wrap::Ok, Target::Value)],
    );
    assert_eq!(show(p.call("main", vec![])), "(Some(1), Ok(Some(())), Ok(None))");
}

#[test]
fn reply_insertions_apply_only_to_transitions() {
    // A function body is a `Target::Value` destination: an insertion recorded for a
    // machine reply at the same span does not apply to it.
    let text = "fn step(s) { (s + 1, s) }";
    let p = elaborated(text, &[(at(text, "(s + 1, s)", 0), Wrap::Ok, Target::Reply)]);
    assert_eq!(show(p.call("step", vec![Value::int(4)])), "(5, 4)");
}
