//! Conditional spellings the parser and checker reject. What accepted conditionals
//! evaluate to is tested in Telos: test/lang/conditionals.telos
//! (`mise run std:test conditionals`).
use telos::load;
use telos_core::Source;

#[test]
fn syntax_and_discard_errors() {
    for expr in [
        "match x { n when true => n }",
        "match x { n?> true => n }",
        "match x { n ?>true => n }",
        "match x { n ? > true => n }",
        "match f() { Err(E) when true => 1 }",
        "match f() { Err(E)?> true => 1 }",
        "match f() { Err(E) ?>true => 1 }",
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
