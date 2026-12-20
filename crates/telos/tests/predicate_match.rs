//! Subjectless match arms the checker rejects. What accepted subjectless matches
//! evaluate to is tested in Telos: test/lang/conditionals.telos
//! (`mise run std:test conditionals`).
use telos::load;
use telos_core::Source;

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
