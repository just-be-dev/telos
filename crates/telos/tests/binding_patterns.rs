//! Value bindings and record shorthand through a checked load and a real run.

use telos::load;
use telos_core::Source;

#[track_caller]
fn run(text: &str) -> String {
    let source = Source::new("bindings.telos", text).expect("source");
    let program = load(&source).unwrap_or_else(|e| panic!("loads: {e:?}"));
    program.call("main", &[]).expect("runs").to_string()
}

#[track_caller]
fn rejected(text: &str, message: &str) {
    let source = Source::new("bindings.telos", text).expect("source");
    let Err(error) = load(&source) else { panic!("loads: {text}") };
    let shown = format!("{error:?}");
    assert!(shown.contains(message), "{message} not in {shown}");
}

#[test]
fn nested_patterns_and_record_expressions() {
    assert_eq!(
        run(r#"
fn plus((a, b): (Int, Int)) { a + b }
fn main() {
    let (a, { b }) = (1, { b: 2 })
    mut (c, d): (Int, Int) = (a, b)
    c += d
    let pairs = List.map([(a, b)]) { (x, y) => x + y }
    let records = List.map([{ a, b }]) { { a, b } => a + b }
    let f = fn((x, y)) { x + y }
    ({ a, b, c, d }, { a, }, { a }, pairs, records, plus((a, b)), f((c, d)))
}
"#),
        "({ a: 1, b: 2, c: 3, d: 2 }, { a: 1 }, 1, [3], [3], 3, 5)"
    );
}

#[test]
fn installer_parameters_and_constructor_patterns() {
    assert_eq!(
        run(r#"
type Box = | Box(Int)
effect Count = | get -> Int
impl count((x, y): (Int, Int)) for Count {
    let Box(n) = Box(x)
    get => n + y
}
machine counter({ x, y }: { x: Int, y: Int }) for Count {
    state = | At(value: Int)
    initial At(x + y)
    At(n), get => (At(n), n)
}
fn main() {
    let Box(x) = Box(5)
    let (y, _) as pair = (3, 4)
    let inc = impl((a, b): (Int, Int)) for Count { get => a + b }
    (Count.get given count(pair), Count.get given counter({ x, y }), Count.get given inc(pair))
}
"#),
        "(7, 8, 7)"
    );
}

#[test]
fn mutable_patterns_evaluate_once_and_capture_distinct_cells() {
    assert_eq!(
        run(r#"
fn main() {
    mut calls = 0
    mut (x, { y, ..rest }) = {
        calls += 1
        (2, { y: 3, z: 4 })
    }
    let add = fn() { x += y }
    y += 1
    add()
    (calls, { ..rest, x, y })
}
"#),
        "(1, { x: 6, y: 4, z: 4 })"
    );
}

#[test]
fn exhaustive_alternatives_and_wildcards() {
    assert_eq!(
        run(r#"
fn pick(_, _, (x, _)) { x }
fn main() {
    let true | false = true
    let () = ()
    pick(0, 1, (2, 3))
}
"#),
        "2"
    );
}

#[test]
fn refutable_patterns_report_the_missing_case() {
    for program in [
        "fn f() { let (x, Some(y)) = (1, Some(2)) }",
        "fn f() { mut Some(x) = Some(1) }",
        "fn f(Some(x): Int?) { x }",
        "fn f() { fn(Some(x): Int?) { x } }",
        "fn f() { List.map([Some(1)]) { Some(x) => x } }",
        "fn f() { for Some(x) in [Some(1)] { x } }",
        "effect E = | read -> Int\nimpl e(Some(x): Int?) for E { read => x }",
    ] {
        rejected(program, "does not match");
        rejected(program, "None");
    }
}

#[test]
fn binding_errors_and_field_errors() {
    rejected("fn f({ x }) requires x: E { x }", "Requirement binding duplicates a parameter");
    rejected("fn f(x, x) { x }", "bound twice");
    rejected("fn f((x, y), x) { x }", "bound twice");
    rejected("fn f() { let (x, x) = (1, 1) }", "bound twice");
    rejected("fn f() { let (x, y): (Int, String) = (1, 2) }", "The annotated pattern");
    rejected("fn f(x) { { x, x: 2 } }", "Field x is written twice");
    rejected("fn f() { { missing, } }", "Unknown name missing");
}
