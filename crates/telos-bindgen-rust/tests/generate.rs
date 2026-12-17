//! The `rust` target on the fixtures: the generated modules are recorded in
//! `tests/fixtures/*.rs` (compiled and run by `tests/run.rs`). Re-record them with
//! `TELOS_BLESS=1 cargo test -p telos-bindgen-rust --test generate`.

use std::path::PathBuf;

use telos_bindgen::model::Contract;
use telos_bindgen::{GenerateError, Input, Options, Program, SourceFile, generate};
use telos_bindgen_rust::Rust;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The contract `telos bind` would bind for the program: every supported entry.
fn contract(module: &str, sources: &[(&str, &str)]) -> Contract {
    let parse = |json: String| Contract::parse(&json).expect("a valid contract");
    let all = parse(telos_host::contract(module, sources, None).expect("loads"));
    if all.entries.iter().all(|e| e.is_supported()) {
        return all;
    }
    let keep: Vec<&str> =
        all.entries.iter().filter(|e| e.is_supported()).map(|e| e.name.as_str()).collect();
    parse(telos_host::contract(module, sources, Some(&keep)).expect("loads"))
}

fn bind(contract: &Contract, options: &[(&str, &str)]) -> Result<(String, String), GenerateError> {
    let program = Program {
        entry: contract.module.clone(),
        sources: vec![SourceFile { name: contract.module.clone(), text: String::new() }],
    };
    let options = Options::new(options.iter().copied());
    let input = Input { contract, program: &program, options: &options };
    let bindings = generate(&Rust, &input)?;
    let files = bindings.files();
    assert_eq!(files.len(), 1, "one module");
    Ok((files[0].path.as_str().to_owned(), files[0].contents.clone()))
}

fn golden(name: &str, module: &str, sources: &[(&str, &str)]) {
    let (path, text) = bind(&contract(module, sources), &[]).expect("generates");
    assert_eq!(path, "bindings.rs");
    let golden = root().join(format!("crates/telos-bindgen-rust/tests/fixtures/{name}.rs"));
    if std::env::var_os("TELOS_BLESS").is_some() {
        std::fs::write(&golden, &text).expect("write the golden file");
        return;
    }
    let recorded = std::fs::read_to_string(&golden).unwrap_or_default();
    assert!(
        recorded == text,
        "tests/fixtures/{name}.rs is stale; re-record with \
         TELOS_BLESS=1 cargo test -p telos-bindgen-rust --test generate"
    );
}

#[test]
fn inventory_bindings_are_recorded() {
    let main = read("crates/telos-cli/tests/fixtures/inventory/main.telos");
    let ledger = read("crates/telos-cli/tests/fixtures/inventory/ledger.telos");
    golden("inventory", "main", &[("main", &main), ("ledger", &ledger)]);
}

#[test]
fn checkers_bindings_are_recorded() {
    let checkers = read("examples/checkers/checkers.telos");
    golden("checkers", "checkers", &[("checkers", &checkers)]);
}

#[test]
fn session_bindings_are_recorded() {
    let session = read("crates/telos-bindgen-rust/tests/fixtures/session.telos");
    golden("session", "session", &[("session", &session)]);
}

#[test]
fn recorded_checkers_contract_binds_like_the_live_one() {
    // The CLI's recorded contract of the same example gives the same bindings.
    let recorded = Contract::parse(&read("crates/telos-cli/tests/fixtures/checkers.contract.json"))
        .expect("the recorded contract");
    let checkers = read("examples/checkers/checkers.telos");
    let live = contract("checkers", &[("checkers", &checkers)]);
    assert_eq!(recorded.fingerprint(), live.fingerprint());
    assert_eq!(bind(&recorded, &[]).ok(), bind(&live, &[]).ok());
}

#[test]
fn the_module_option_names_the_file() {
    let checkers = read("examples/checkers/checkers.telos");
    let c = contract("checkers", &[("checkers", &checkers)]);
    let (path, _) = bind(&c, &[("module", "checkers_host")]).expect("generates");
    assert_eq!(path, "checkers_host.rs");
    for bad in ["", "Checkers", "type", "a-b"] {
        assert!(
            matches!(bind(&c, &[("module", bad)]), Err(GenerateError::InvalidOption { .. })),
            "{bad:?} is refused"
        );
    }
}

#[test]
fn a_type_without_a_rust_form_is_refused_not_stubbed() {
    let src = "effect E = Go -> Int\n\
               fn open_record(r: { a: Int, ..R }) -> Int requires E { r.a + E.Go }\n";
    let json = telos_host::contract("open", &[("open", src)], None).expect("loads");
    let c = Contract::parse(&json).expect("a contract");
    match bind(&c, &[]) {
        Err(GenerateError::Unsupported { entry: Some(e), reason }) => {
            assert_eq!(e, "open_record");
            assert!(reason.contains("open record"), "{reason}");
        }
        other => panic!("expected Unsupported, got {other:?}"),
    }
}
