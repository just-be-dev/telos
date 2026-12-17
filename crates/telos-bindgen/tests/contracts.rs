//! The model over recorded contracts: the inventory fixture (generic and included
//! effects, an imported opaque type, aliases, errors) and the checkers example, both
//! recorded by `telos-cli`'s tests from `telos inspect`.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use serde_json::{Value, json};
use telos_bindgen::model::{Row, Start, Type, TypeBody, Visibility};
use telos_bindgen::names::{Case, DeclarationNames, RUST_RESERVED, Scope};
use telos_bindgen::{Contract, ContractError};

fn fixture(name: &str) -> String {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../telos-cli/tests/fixtures").join(name);
    std::fs::read_to_string(&path).unwrap()
}

fn inventory() -> Contract {
    Contract::parse(&fixture("inventory/contract.json")).unwrap()
}

fn edited(edit: impl FnOnce(&mut Value)) -> Result<Contract, ContractError> {
    let mut v: Value = serde_json::from_str(&fixture("inventory/contract.json")).unwrap();
    edit(&mut v);
    Contract::parse(&v.to_string())
}

#[test]
fn the_inventory_contract_reads_back() {
    let c = inventory();
    assert_eq!((c.module.as_str(), c.version), ("main", 1));
    let names: Vec<&str> = c.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["account", "charge", "lines", "peek", "restock", "twice"]);

    let restock = c.entry("restock").unwrap();
    assert_eq!(
        (restock.visibility, restock.row, restock.start),
        (Visibility::Public, Row::Declared, Start::Start)
    );
    assert_eq!(restock.requires, ["Store", "Log"]);
    assert_eq!(restock.instances[0].args, [Type::String, Type::Int]);
    assert_eq!(restock.result.as_ref().unwrap().to_string(), "Result<Int, Missing>");
    assert_eq!(restock.params[0].written_alias(&c), Some("Sku"));
    assert_eq!(restock.params[1].written_alias(&c), None);
    assert!(restock.is_supported());
    assert!(!c.entry("twice").unwrap().is_supported());

    // Included operations come after the effect's own and name their interface.
    let store = &c.effects["Store"];
    let ops: Vec<&str> = store.operations.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(ops, ["Put", "Get"]);
    assert_eq!(c.operation_owner("Store", "Get"), Some("Reader"));
    assert_eq!(c.operation_owner("Store", "Put"), Some("Store"));
    assert_eq!(c.operation_owner("Store", "Nope"), None);

    // The imported opaque type has no constructors.
    let account = &c.types["Account@ledger"];
    assert_eq!((account.name.as_str(), account.module.as_str()), ("Account", "ledger"));
    assert!(matches!(account.body, TypeBody::Union { alternatives: None, .. }));
    let line = c.entry("lines").unwrap();
    assert_eq!(line.params[0].ty.to_string(), "List<Line<String>>");
}

#[test]
fn every_checkers_entry_and_declaration_reads_back() {
    let c = Contract::parse(&fixture("checkers.contract.json")).unwrap();
    assert_eq!(c.module, "checkers");
    let play = c.entry("play").unwrap();
    assert_eq!(
        (play.requires.as_slice(), play.start),
        (&["Terminal".to_owned()][..], Start::Start)
    );
    assert!(c.entries.iter().all(|e| e.is_supported()));
    let terminal = &c.effects["Terminal"];
    assert_eq!(terminal.operations[0].answer.to_string(), "List<String>?");
    // Positional constructor fields have no name; aliases are expanded but named.
    let command = &c.types["Command"];
    let TypeBody::Union { alternatives: Some(alts), .. } = &command.body else { panic!() };
    assert!(alts.iter().flat_map(|a| &a.fields).any(|f| f.name.is_none()));
    let moved = &c.effects["Game"].operations[0];
    assert_eq!(moved.params[0].ty.to_string(), "{ col: Int, row: Int }");
    assert_eq!(moved.params[0].written_alias(&c), Some("Square"));
}

#[test]
fn the_fingerprint_is_the_interface_not_the_formatting_or_producer() {
    let c = inventory();
    let compact = Contract::parse(
        &serde_json::from_str::<Value>(&fixture("inventory/contract.json")).unwrap().to_string(),
    )
    .unwrap();
    assert_eq!(c.fingerprint(), compact.fingerprint());
    assert!(c.fingerprint().starts_with("fnv1a64:") && c.fingerprint().len() == 24);
    let other_producer =
        edited(|v| v["compatibility"]["implementation"] = json!("telos-rust 9.9.9")).unwrap();
    assert_eq!(other_producer.fingerprint(), c.fingerprint());
    assert_ne!(other_producer.canonical(), c.canonical());
    let renamed = edited(|v| v["entries"][4]["params"][0]["name"] = json!("item")).unwrap();
    assert_ne!(renamed.fingerprint(), c.fingerprint());
}

#[test]
fn unknown_fields_are_ignored_and_other_documents_refused() {
    assert!(edited(|v| v["entries"][0]["future"] = json!({ "x": 1 })).is_ok());
    assert_eq!(edited(|v| v["version"] = json!(2)).unwrap_err(), ContractError::Version(2));
    assert!(matches!(
        edited(|v| v["contract"] = json!("other")),
        Err(ContractError::NotAContract(_))
    ));
    assert!(matches!(Contract::parse("{"), Err(ContractError::Malformed(_))));
    // A kind this reader does not know is refused, not guessed.
    let kind = edited(|v| v["entries"][0]["params"][0]["type"] = json!({ "kind": "map" }));
    assert!(matches!(kind, Err(ContractError::Malformed(_))), "{kind:?}");
    // So is a reference to a declaration the document does not hold.
    let dangling = edited(|v| {
        v["types"].as_object_mut().unwrap().remove("Line");
    });
    assert_eq!(
        dangling.unwrap_err().to_string(),
        "malformed host contract: entries[lines].params[0] names type Line, which it does not hold"
    );
    let missing_effect = edited(|v| {
        v["effects"].as_object_mut().unwrap().remove("Log");
    });
    assert!(matches!(missing_effect, Err(ContractError::Dangling { .. })));
}

#[test]
fn declarations_of_other_modules_are_qualified_only_when_names_meet() {
    let c = inventory();
    let names = DeclarationNames::new(&c);
    assert_eq!(names.identifier("Account@ledger", Case::Pascal, &[]), "Account");
    assert_eq!(names.identifier("Overdrawn@ledger", Case::Snake, &[]), "overdrawn");
    // An entry-module `Overdrawn` beside the imported one: the import is qualified.
    let both = edited(|v| {
        let mut local = v["errors"]["Overdrawn@ledger"].clone();
        local["module"] = json!("main");
        v["errors"]["Overdrawn"] = local;
    })
    .unwrap();
    let names = DeclarationNames::new(&both);
    assert_eq!(names.identifier("Overdrawn", Case::Pascal, &[]), "Overdrawn");
    assert_eq!(names.identifier("Overdrawn@ledger", Case::Pascal, &[]), "LedgerOverdrawn");
    // Escapes and scopes finish the job.
    assert_eq!(names.identifier("Sku", Case::Snake, RUST_RESERVED), "sku");
    let mut scope = Scope::new();
    assert_eq!(scope.claim("Line"), "Line");
    assert_eq!(scope.claim("Line"), "Line_2");
}
