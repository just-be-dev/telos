//! The bundled examples check as verified.

use telos_check::{LoadPolicy, Status, load};
use telos_core::Source;

fn verify(path: &str) {
    let full = format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&full).expect("example exists");
    let source = Source::new(path, text).expect("small");
    match load(&source, LoadPolicy::RequireVerified) {
        Ok(loaded) => {
            let report = loaded.report();
            assert_eq!(report.status, Status::Verified);
            if std::env::var_os("TELOS_PRINT_TYPES").is_some() {
                for (name, ty) in &report.types {
                    println!("{path}: {name} : {ty}");
                }
                for i in &loaded.elaboration().insertions {
                    println!("{path}: insert {:?} at {:?}", i.wrap, source.slice(i.span));
                }
            }
        }
        Err(e) => panic!("{path} did not verify:\n{}", e.render(&source)),
    }
}

#[test]
fn approval() {
    verify("examples/approval.telos");
}

#[test]
fn atm() {
    verify("examples/atm.telos");
}

#[test]
fn checkers() {
    verify("examples/checkers/checkers.telos");
}
