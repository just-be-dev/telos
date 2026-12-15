//! Generic effects, callable type annotations, requirement row variables and full
//! computation rows (spec §5.6, §5.8), through a checked load and a real run.

use telos::load;
use telos_core::Source;

#[track_caller]
fn run(text: &str) -> String {
    let source = Source::new("generics.telos", text).expect("source");
    let program = load(&source).unwrap_or_else(|e| panic!("loads: {e:?}"));
    program.call("main", &[]).expect("runs").to_string()
}

#[track_caller]
fn rejected(text: &str, message: &str) {
    let source = Source::new("generics.telos", text).expect("source");
    let Err(error) = load(&source) else { panic!("loads: {text}") };
    let shown = format!("{error:?}");
    assert!(shown.contains(message), "{message} not in {shown}");
}

const GENERIC_EFFECT: &str = r#"
effect Display<T> =
    | Show(value: T) -> String

impl hexadecimal() for Display<Int> {
    Show(value) => "hex"
}

impl quoted() for Display<String> {
    Show(value) => "'{value}'"
}

fn render<T>(value: T) -> String requires Display<T> {
    Display.Show(value)
}

fn main() {
    (render(42) with hexadecimal, render("a") with quoted)
}
"#;

const GENERIC_IMPL: &str = r#"
effect Display<T> =
    | Show(value: T) -> String

impl optional<T>() for Display<T?> {
    Show(value) => match value {
        Some(v) => "some"
        None => "none"
    }
}

fn none_int() -> Int? {
    None
}

fn main() {
    (Display.Show(Some(1)), Display.Show(none_int())) with optional
}
"#;

const FULL_ROWS: &str = r#"
error Zero

fn check(n: Int) -> Result<Int, Zero> {
    if n == 0 { Zero } else { n }
}

fn half(n: Int) -> Int? {
    if n == 1 { None } else { Some(n / 2) }
}

fn call_through<A, R>(work: fn() -> A ..R) -> A ..R {
    work()*
}

fn twice_through<A, R>(work: fn() -> A ..R) -> A ..R {
    let first = call_through(work)*
    call_through(work)*
}

fn traverse<A, B, R>(items: List<A>, f: fn(A) -> B ..R) -> List<B> ..R {
    mut results = []
    for item in items {
        let value = f(item)*
        results = [value]
    }
    results
}

fn main() {
    (
        twice_through(fn() { check(3) }),
        twice_through(fn() { half(1) }),
        traverse([1, 2, 3], fn(n) { check(n) }),
        traverse([1, 0, 3], fn(n) { check(n) }),
        traverse([4, 2], half),
        traverse([4, 1], half),
        traverse([4, 1], fn(n) { n + 1 })
    )
}
"#;

const ROW_VARIABLES: &str = r#"
effect Logger =
    | Info(message: String) -> Unit

effect Counter =
    | Next -> Int

impl quiet() for Logger {
    Info(message) => ()
}

impl counting_from(start: Int) for Counter {
    mut current = start
    Next => {
        let value = current
        current = current + 1
        value
    }
}

error Zero

fn check(n: Int) -> Result<Int, Zero> {
    if n == 0 { Zero } else { n }
}

fn logged<A, R>(work: fn() -> A ..R, message: String) -> A ..R requires Logger {
    Logger.Info(message)
    work()*
}

fn with_log<R>(f: fn() -> Int requires Logger | ..R) -> Int requires R {
    f() with quiet
}

fn main() {
    let a = logged(fn() { check(0) }, "x") with quiet
    let b = with_log(fn() { Logger.Info("hi")
        Counter.Next }) with counting_from(4)
    (a, b)
}
"#;

#[test]
fn a_generic_effect_is_instantiated_per_declaration() {
    assert_eq!(run(GENERIC_EFFECT), r#"("hex", "'a'")"#);
    assert_eq!(run(GENERIC_IMPL), r#"("some", "none")"#);
}

#[test]
fn effect_arguments_constrain_requests_and_clauses() {
    rejected(
        "effect Display<T> =\n    | Show(value: T) -> String\n\
         fn bad(value: String) -> String requires Display<Int> { Display.Show(value) }",
        "Argument 1 of operation Show: expected Int, found String",
    );
    rejected(
        "effect Display<T> =\n    | Show(value: T) -> String\n\
         impl wrong() for Display<Int> { Show(value) => value }",
        "expected String, found Int",
    );
    rejected(
        "effect Display<T> =\n    | Show(value: T) -> String\n\
         fn bad(value: Int) -> String requires Display { Display.Show(value) }",
        "Display takes 1 type argument(s), got 0",
    );
}

#[test]
fn star_consumes_exactly_the_callers_projection() {
    assert_eq!(run(FULL_ROWS), "(Ok(3), None, Ok([3]), Err(Zero), Some([1]), None, [2])");
    assert_eq!(run(ROW_VARIABLES), "(Err(Zero), 4)");
}

#[test]
fn star_needs_a_symbolic_full_row() {
    rejected(
        "error Zero\nfn check(n: Int) -> Result<Int, Zero> { if n == 0 { Zero } else { n } }\n\
         fn concrete() -> Int { check(1)* }",
        "use !, ? or !?",
    );
    rejected(
        "fn wrong<A, R, S>(work: fn() -> A ..R) -> A ..S { work()* }",
        "* forwards the row R, but the enclosing function's return spreads S",
    );
    rejected(
        "fn through<A, R>(work: fn() -> A ..R) -> A ..R { work()* }\n\
         fn main() { let f = through\n 1 }",
        "cannot be used as a value",
    );
}

const CANONICAL: &str = r#"
effect Display<T> =
    | Show(value: T) -> String

impl Display<Int> {
    Show(value) => "int"
}

impl<T> Display<T?> requires Display<T> {
    Show(value) => match value {
        Some(v) => Display.Show(v)
        None => "none"
    }
}

impl hexadecimal() for Display<Int> {
    Show(value) => "hex"
}
"#;

#[test]
fn an_inferred_generic_requirement_is_resolved_at_each_call() {
    // `show` declares nothing: its `Display<T>` is exported and each call resolves it.
    let text = format!(
        "{CANONICAL}
fn show<T>(value: T) -> String {{
    Display.Show(value)
}}

fn main() {{
    (show(1), show(1) with hexadecimal, show(Some(1)), show(Some(1)) with hexadecimal)
}}
"
    );
    assert_eq!(run(&text), r#"("int", "hex", "int", "hex")"#);
}

#[test]
fn a_canonical_choice_in_a_callee_stays_fixed() {
    let text = format!(
        "{CANONICAL}
fn fixed() -> String {{
    Display.Show(7)
}}

fn main() {{
    fixed() with hexadecimal
}}
"
    );
    assert_eq!(run(&text), r#""int""#);
}

#[test]
fn overlapping_and_ambiguous_canonical_heads_are_rejected() {
    rejected(
        r#"
effect Display<T> =
    | Show(value: T) -> String

impl<T> Display<T> {
    Show(value) => "any"
}

impl Display<Int> {
    Show(value) => "int"
}
"#,
        "overlaps an earlier one",
    );
}

#[test]
fn a_cyclic_prerequisite_chain_is_rejected() {
    rejected(
        r#"
effect Display<T> =
    | Show(value: T) -> String

impl<T> Display<T?> requires Display<T??> {
    Show(value) => "loop"
}

fn main() {
    Display.Show(Some(1))
}
"#,
        "does not terminate",
    );
}
