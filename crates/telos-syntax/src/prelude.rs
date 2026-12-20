//! Provisional prelude declarations the checker and the runtime add when a program
//! does not declare the name itself; defined in [`telos_ir::prelude`] so that the
//! runtime needs no parser, and re-exported here.

pub use telos_ir::prelude::{PERFORM_SLOT, WAIT, WAIT_COMBINATORS, wait};

#[cfg(test)]
mod tests {
    use telos_core::Source;

    use crate::ast::Decl;

    #[test]
    fn the_built_wait_declaration_is_what_its_source_parses_to() {
        let source = Source::new("prelude", super::WAIT).expect("small");
        let program = crate::parse(&source).expect("the prelude parses");
        let Some(Decl::Effect(parsed)) = program.decls.into_iter().next() else {
            panic!("the prelude declares Wait")
        };
        assert_eq!(&parsed, super::wait());
    }
}
