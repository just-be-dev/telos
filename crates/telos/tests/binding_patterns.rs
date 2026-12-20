//! Value bindings and record shorthand the checker rejects. What accepted bindings
//! evaluate to is tested in Telos: test/lang/bindings.telos (`mise run std:test bindings`).

use telos::load;
use telos_core::Source;

#[track_caller]
fn rejected(text: &str, message: &str) {
    let source = Source::new("bindings.telos", text).expect("source");
    let Err(error) = load(&source) else { panic!("loads: {text}") };
    let shown = format!("{error:?}");
    assert!(shown.contains(message), "{message} not in {shown}");
}

#[test]
fn refutable_patterns_report_the_missing_case() {
    for program in [
        "fn f() { let (x, Some(y)) = (1, Some(2)) }",
        "fn f() { mut Some(x) = Some(1) }",
        "fn f(Some(x): Int?) { x }",
        "fn f() { fn(Some(x): Int?) { x } }",
        "fn f() { List.map([Some(1)]) fn(Some(x)) { x } }",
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
