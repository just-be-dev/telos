//! Subjectless matches through parsing, checked loading and execution.
use telos::load;
use telos_core::Source;

fn run(text: &str) -> String {
    let source = Source::new("predicate.telos", text).expect("source");
    load(&source).expect("loads").call("main", &[]).expect("runs").to_string()
}

#[test]
fn stops_at_first_success_and_runs_only_its_body() {
    assert_eq!(
        run(r#"
effect Counter =
    | Next -> Int

impl counting() for Counter {
    mut n = 0
    Next => {
        n += 1
        n
    }
}

fn choose() requires Counter {
    let result = match {
        Counter.Next == 0 => Counter.Next
        Counter.Next == 2 => 42
        Counter.Next == 3 => 99
        _ => Counter.Next
    }
    (result, Counter.Next)
}

fn main() { choose() given counting() }
"#),
        "(42, 3)"
    );
}

#[test]
fn tail_positions_and_nested_matches() {
    assert_eq!(
        run(r#"
fn down(n: Int) -> Int? {
    match {
        n < 0 => None
        n > 0 => down(n - 1)
        _ => match { x: 7 } { { x } => x }
    }
}
fn main() {
    match { down(10000) } {
        Some(x) => x
        None => 0
    }
}
"#),
        "7"
    );
}

#[test]
fn rejects_invalid_arms() {
    for (arms, expected) in [
        ("true => 1", "final"),
        ("_ => 1\ntrue => 2", "condition"),
        ("true => 1\n_ => 2\nfalse => 3", "last"),
        ("1 => 2\n_ => 3", "Bool"),
        ("true => 1\n_ => false", "Int"),
    ] {
        let text = format!("fn main() {{ match {{ {arms} }} }}");
        let source = Source::new("bad.telos", &text).expect("source");
        let Err(error) = load(&source) else { panic!("accepted {arms}") };
        assert!(format!("{error:?}").contains(expected), "{error:?}");
    }
}
