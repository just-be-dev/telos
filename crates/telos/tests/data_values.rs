//! Records and tagged-union values cross the host boundary with their field names and
//! nominal tags intact, through a checked load and a real run.

use telos::{Family, HostValue, load};
use telos_core::Source;

const SOURCE: &str = r#"
type Shape =
    | Circle(Int)
    | Square(Int)

type Mouse =
    | Click(Int)

type Input =
    | ..Mouse
    | Quit

fn grow(s: Shape) -> Shape {
    match s {
        Circle(r) => Circle(r + 1)
        Square(w) => Square(w + 1)
    }
}

fn echo(i: Input) -> Input { i }

fn rename(u: { name: String, age: Int }) -> { name: String, age: Int } {
    { ..u, name: "Grace" }
}

fn label(u: { name: String, ..R }) -> String { u.name }

fn first(xs: Option<Int>) -> Int { xs ?? 0 }
"#;

fn program() -> telos::Program {
    let source = Source::new("data.telos", SOURCE).expect("source");
    load(&source).expect("loads")
}

fn named(family: &str, tag: &str, fields: Vec<HostValue>) -> HostValue {
    HostValue::Variant { family: Family::Named(family.into()), tag: tag.into(), fields }
}

fn record(fields: &[(&str, HostValue)]) -> HostValue {
    HostValue::Record(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

#[test]
fn union_values_keep_their_declaring_union() {
    let p = program();
    let out = p.call("grow", &[named("Shape", "Circle", vec![HostValue::int(2)])]).expect("runs");
    assert_eq!(out, named("Shape", "Circle", vec![HostValue::int(3)]));
    // A spread-in constructor belongs to the union that declares it (§2.3.3).
    let click = named("Mouse", "Click", vec![HostValue::int(7)]);
    assert_eq!(p.call("echo", std::slice::from_ref(&click)).expect("runs"), click);
    let quit = named("Input", "Quit", vec![]);
    assert_eq!(p.call("echo", std::slice::from_ref(&quit)).expect("runs"), quit);
}

#[test]
fn record_fields_survive_a_round_trip() {
    let p = program();
    let ada = record(&[("name", HostValue::string("Ada")), ("age", HostValue::int(36))]);
    let out = p.call("rename", &[ada]).expect("runs");
    assert_eq!(out, record(&[("name", HostValue::string("Grace")), ("age", HostValue::int(36))]));
    // An open record parameter accepts extra fields.
    let bo = record(&[("name", HostValue::string("Bo")), ("id", HostValue::int(1))]);
    assert_eq!(p.call("label", &[bo]).expect("runs"), HostValue::string("Bo"));
    assert_eq!(p.call("first", &[HostValue::none()]).expect("runs"), HostValue::int(0));
    assert_eq!(
        p.call("first", &[HostValue::some(HostValue::int(5))]).expect("runs"),
        HostValue::int(5)
    );
}

#[test]
fn ill_shaped_host_values_are_refused() {
    let p = program();
    let refused = |entry: &str, v: HostValue| p.call(entry, &[v]).expect_err("refused").to_string();
    assert!(
        refused("grow", named("Shape", "Triangle", vec![])).contains("No constructor Triangle")
    );
    assert!(refused("grow", named("Door", "Open", vec![])).contains("No union named Door"));
    // `Click` is declared by Mouse, not Input.
    let click = named("Input", "Click", vec![HostValue::int(1)]);
    assert!(refused("echo", click).contains("No constructor Click in Input"));
    let short = record(&[("name", HostValue::string("Ada"))]);
    assert!(refused("rename", short).contains("Expected field age"));
    let extra = record(&[
        ("name", HostValue::string("Ada")),
        ("age", HostValue::int(1)),
        ("id", HostValue::int(2)),
    ]);
    assert!(refused("rename", extra).contains("Unexpected field id"));
    assert!(refused("label", HostValue::int(1)).contains("Expected a record"));
}
