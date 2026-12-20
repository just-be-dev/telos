//! Both conditional spellings through checked loading and execution.
use telos::load;
use telos_core::Source;

fn run(text: &str) -> String {
    let source = Source::new("conditional.telos", text).expect("source");
    load(&source).expect("loads").call("main", &[]).expect("runs").to_string()
}

#[test]
fn preserves_nested_absence_and_evaluates_only_the_selected_branch() {
    assert_eq!(
        run(r#"
fn missing() -> Int? { None }
fn main() {
    mut n = 0
    let a = { n += 10
        1 } ?> { n += 1
        n == 1 } ?? { n += 100
        2 }
    let b = false ? { n += 1000
        3 } ?? 4
    (a, b, n, true ? missing(), missing() ?> false, missing() ?> true ?? Some(42))
}
"#),
        "(1, 4, 11, Some(None), None, None)"
    );
}

#[test]
fn propagation_precedence_and_unit_completion() {
    assert_eq!(
        run(r#"
fn f(x: Int?) -> Int? { x? > 0 ? x? - 1 ?? -1 }
fn ignore() -> Unit { 7 ?> true }
fn callback(body: fn() -> Unit) -> Unit { body() }
fn main() {
    (f(Some(2)), f(None), ignore(), callback(fn() { true ? 1 }), 1 + 2 ?> false || true ?? 4, false ? 1 ?? true ? 2 ?? 3)
}
"#),
        "(Some(1), None, (), (), 3, 2)"
    );
}

#[test]
fn syntax_and_discard_errors() {
    for expr in [
        "match x { n when true => n }",
        "match x { n?> true => n }",
        "match x { n ?>true => n }",
        "match x { n ? > true => n }",
        "(f()) catch { E when true => 1 }",
        "(f()) catch { E?> true => 1 }",
        "(f()) catch { E ?>true => 1 }",
        "true ?1",
        "1 ?>true",
        "true? 1",
        "true ? 1 ?> false",
        "1 ?> true ? 2",
        "true ? false ? 3",
        "if true { 1 } else { 2 }",
        "true ? 1??2",
    ] {
        let text = format!("fn main() {{ {expr} }}");
        let source = Source::new("bad.telos", &text).expect("source");
        assert!(telos_syntax::parse(&source).is_err(), "{expr}");
    }
    for body in ["true ? save()", "save() ?> true\n()", "loop { true ? save() }"] {
        let text =
            format!("error E\nfn save() -> Result<Int, E> {{ 1 }}\nfn main() -> Unit {{ {body} }}");
        let source = Source::new("discard.telos", &text).expect("source");
        let Err(err) = load(&source) else { panic!("accepted {body}") };
        assert!(format!("{err:?}").contains("unused-result"), "{err:?}");
    }
}

#[test]
fn guards_bind_and_fall_through_before_selecting_a_value() {
    assert_eq!(
        run(r#"
error Missing(n: Int)
fn find(n: Int) -> Result<Int, Missing> { Missing(n) }
fn recover(n: Int) -> Int {
    (find(n)) catch {
        Missing(x) ?> x > 0 => x
        Missing(_) => 0
    }
}
fn choose(n: Int) -> Int? {
    match n {
        x ?> x > 0 => x ?> x < 10
        _ => Some(0)
    }
}
fn main() { (recover(3), recover(-1), choose(4), choose(12), choose(-1)) }
"#),
        "(3, 0, Some(4), None, Some(0))"
    );
}
