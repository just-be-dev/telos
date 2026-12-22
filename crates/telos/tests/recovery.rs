//! Matching results and capturing blocks (spec §8.4) that the checker rejects. What
//! accepted ones evaluate to is tested in Telos: test/lang/capture.telos
//! (`mise run std:test capture`).
use telos::load;
use telos_core::Source;

const PRELUDE: &str = "error A
error B(n: Int)
error C
fn f(n: Int) -> Result<Int, A | B | C> {
    match n {
        0 => A
        1 => B(1)
        2 => C
        _ => n
    }
}
";

fn outcome(text: &str) -> Result<(), String> {
    let source = Source::new("recovery.telos", format!("{PRELUDE}{text}")).expect("source");
    load(&source).map(|_| ()).map_err(|e| format!("{e:?}"))
}

fn arms(result: &str, arms: &str) -> Result<(), String> {
    outcome(&format!("fn g(n: Int) -> {result} {{\n    match f(n) {{\n{arms}\n    }}\n}}"))
}

fn rejects(got: Result<(), String>, expected: &str) {
    let error = got.expect_err(expected);
    assert!(error.contains(expected), "{expected}: {error}");
}

#[test]
fn a_binding_has_the_errors_left() {
    for (result, text) in [
        ("Result<Int, B | C>", "Ok(v) => v\nErr(A) => 0\nErr(e) => e"),
        ("Result<Int, C>", "Ok(v) => v\nErr(A | B(_)) => 0\nErr(e) => e"),
        ("Result<Int, C>", "Err(A) => 0\nErr(B(_)) => 0\nErr(_ as e) => Err(e)\nOk(v) => v"),
        (
            "Result<Int, C>",
            "Ok(v) => v\nErr(A) => 0\nErr(B(n)) => n\nErr(e) ?> n > 1 => e\nErr(_) => 1",
        ),
    ] {
        arms(result, text).unwrap_or_else(|e| panic!("{text}: {e}"));
    }
    for (result, text, left) in [
        ("Result<Int, C>", "Ok(v) => v\nErr(A) => 0\nErr(e) => e", "B is not in"),
        // A guard, a payload pattern and a later arm leave the error in.
        ("Result<Int, B | C>", "Ok(v) => v\nErr(A) ?> n > 0 => 0\nErr(e) => e", "A is not in"),
        ("Result<Int, A | C>", "Ok(v) => v\nErr(B(1)) => 0\nErr(e) => e", "B is not in"),
        (
            "Result<Int, B | C>",
            "Ok(v) => v\nErr(e) ?> n > 0 => e\nErr(A) => 0\nErr(_) => 0",
            "A is not in",
        ),
    ] {
        rejects(arms(result, text), left);
    }
}

#[test]
fn cases_with_values_need_an_arm() {
    rejects(arms("Int", "Ok(v) => v"), "does not cover Err");
    rejects(arms("Int", "Err(_) => 0"), "does not cover Ok");
    rejects(
        outcome("fn g() -> Int { match ({ f(1)! }) {\n Ok(v) => v\n } }"),
        "does not cover Err",
    );
    // Only the empty case may be left out, at any depth and any success type.
    outcome("fn s() -> Result<List<Int>, Never> { [1] }\nfn g() -> List<Int> { match s() {\n Ok(v) => v\n } }")
        .expect("a list");
    rejects(
        outcome(
            "fn s() -> Result<Result<Int, A>, Never> { Ok(Ok(1)) }\nfn g() -> Int { match s() {\n Ok(Ok(v)) => v\n } }",
        ),
        "does not cover",
    );
}

#[test]
fn only_a_block_that_fills_the_parentheses_captures() {
    // The failure leaves each of these, so `g` has to declare it.
    for body in ["h({ f(1)! })", "let _ = ({ f(1)! }, 1)\n 1", "{ f(1)! }", "(f(1)!)"] {
        rejects(
            outcome(&format!("fn h(n: Int) -> Int {{ n }}\nfn g() -> Int {{ {body} }}")),
            "no-error-layer",
        );
    }
    outcome("fn g() -> Int { let _ = ({ f(1)! })\n 1 }").expect("captured");
    // A captured result is a value: dropping it is an error, using it as an Int too.
    rejects(outcome("fn g() -> Int { ({ f(1)! })\n 1 }"), "is discarded");
    rejects(outcome("fn g() -> Int { ({ 1 }) + 1 }"), "Int");
}
