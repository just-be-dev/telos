//! Direct provision lists: configuration order, last-wins replacement and setup.
use telos::load;
use telos_core::Source;

fn run(text: &str) -> String {
    let source = Source::new("provisions.telos", text).expect("source");
    let program = load(&source).unwrap_or_else(|e| panic!("{e:?}"));
    program.call("main", &[]).expect("runs").to_string()
}

#[test]
fn installs_dependencies_before_consumers() {
    assert_eq!(
        run(r#"
effect A = | Get -> Int
effect B = | Get -> Int
impl first() for A {
    let value = B.Get
    Get => value + B.Get
}
impl second() for B {
    mut n = 0
    Get => { n += 1
        n }
}
fn main() { A.Get given { first(), second(), } }
"#),
        "3"
    );
}

#[test]
fn configures_in_source_order_but_does_not_install_replaced_entries() {
    assert_eq!(
        run(r#"
effect A = | Get -> Int
effect Log = | Next -> Int
effect Missing = | Get -> Int
impl unused(n: Int) for A {
    let value = Missing.Get
    Get => n + value
}
impl actual(n: Int) for A { Get => n }
impl ticks() for Log {
    mut n = 0
    Next => { n += 1
        n }
}
fn main() {
    {
        let value = A.Get given { unused(Log.Next), actual(Log.Next) }
        (value, Log.Next)
    } given ticks()
}
"#),
        "(2, 3)"
    );
}

#[test]
fn scopes_and_empty_provisions() {
    assert_eq!(
        run(r#"
effect A = | Get -> Int
impl value(n: Int) for A { Get => n }
fn main() {
    (A.Get given { value(1), value(8) }, (A.Get given value(1)) given value(8), 10 given {})
}
"#),
        "(8, 1, 10)"
    );
}

#[test]
fn cycles_are_rejected() {
    let source = Source::new(
        "cycle.telos",
        r#"
effect A = | Get -> Int
effect B = | Get -> Int
impl a() for A { Get => B.Get }
impl b() for B { Get => A.Get }
fn main() { A.Get given { a(), b() } }
"#,
    )
    .expect("source");
    let Err(error) = load(&source) else { panic!("cycle accepted") };
    assert!(format!("{error:?}").contains("Cyclic implementation dependencies"));
}

#[test]
fn keeps_completion_wrapping_and_parenthesized_body_spans() {
    assert_eq!(
        run(r#"
effect A = | Get -> Int
impl a() for A { Get => 3 }
fn first() -> Int? { (A.Get) given { a() } }
fn second() -> Int? { (4) given {} }
fn main() { (first(), second()) }
"#),
        "(Some(3), Some(4))"
    );
}

#[test]
fn exact_generic_instantiation_can_be_replaced() {
    assert_eq!(
        run(r#"
effect A<T> = | Get(value: T) -> Int
impl a() for A<Int> { Get(v) => v }
impl b() for A<Int> { Get(v) => v + 1 }
fn main() { A.Get(3) given { a(), b() } }
"#),
        "4"
    );
}

#[test]
fn a_configuration_can_read_only_the_outer_scope() {
    assert_eq!(
        run(r#"
effect A = | Get -> Int
effect B = | Get -> Int
impl a(n: Int) for A { Get => n }
impl b(n: Int) for B { Get => n }
fn main() {
    ((A.Get, B.Get) given { a(7), b(A.Get) }) given a(2)
}
"#),
        "(7, 2)"
    );
}

#[test]
fn failing_configuration_skips_the_body_and_other_installations() {
    assert_eq!(
        run(r#"
error Stop
effect A = | Get -> Int
effect B = | Get -> Int
impl a() for A { Get => 1 }
impl b() for B { Get => 2 }
fn fail() -> Result<Int, Stop> { 7 given { a(), Stop, b() } }
fn main() { fail() }
"#),
        "Err(Stop)"
    );
}
