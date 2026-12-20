//! Direct provision lists the checker rejects. Configuration order, last-wins
//! replacement and setup are tested in Telos: test/lang/provisions.telos
//! (`mise run std:test provisions`).
use telos::load;
use telos_core::Source;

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
