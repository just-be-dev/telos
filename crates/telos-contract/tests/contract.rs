//! Host contracts of single-source programs: the shape of each part, and what a
//! contract refuses. The module-graph case is `telos inspect`'s recorded contract
//! (`crates/telos-cli/tests/fixtures/inventory`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use telos_check::{LoadPolicy, Status};
use telos_contract::{ContractError, Json, Origins, contract};
use telos_core::Source;

fn report(text: &str) -> telos_check::CheckReport {
    let source = Source::new("test.telos", text).unwrap();
    telos_check::load(&source, LoadPolicy::AllowIncomplete).unwrap().into_parts().1
}

fn of(text: &str, entries: Option<&[String]>) -> Json {
    contract(&report(text), &Origins::single("main"), entries).unwrap()
}

fn path<'a>(j: &'a Json, keys: &[&str]) -> &'a Json {
    keys.iter().fold(j, |j, k| match (j, k.parse::<usize>()) {
        (Json::Array(items), Ok(i)) => &items[i],
        _ => j.get(k).unwrap_or_else(|| panic!("no {k} in {}", j.encode())),
    })
}

#[test]
fn header_and_entry() {
    let c = of("fn add(a: Int, b: Int) -> Int { a + b }\n", None);
    assert_eq!(path(&c, &["contract"]), &Json::str("telos.host-contract"));
    assert_eq!(path(&c, &["version"]), &Json::Uint(1));
    assert_eq!(path(&c, &["module"]), &Json::str("main"));
    let add = path(&c, &["entries", "0"]);
    assert_eq!(
        add.encode(),
        r#"{"name":"add","module":"main","visibility":"public","type":"fn(Int, Int) -> Int","type_params":[],"params":[{"name":"a","type":{"kind":"int"},"written":"Int"},{"name":"b","type":{"kind":"int"},"written":"Int"}],"result":{"kind":"int"},"written_result":"Int","requires":[],"row":"inferred","instances":[],"callback_params":[],"start":"call","unsupported":[]}"#
    );
}

#[test]
fn generic_entries_share_variable_names_with_their_instances() {
    let c = of(
        "effect Cell<K, V> = | Read(key: K) -> V\n\
         fn read(k) { Cell.Read(k) }\n",
        None,
    );
    let read = path(&c, &["entries", "0"]);
    assert_eq!(path(read, &["type"]), &Json::str("fn('a) -> 'b"));
    assert_eq!(path(read, &["type_params"]).encode(), r#"["'a","'b"]"#);
    assert_eq!(
        path(read, &["instances"]).encode(),
        r#"[{"effect":"Cell","args":[{"kind":"var","name":"'a"},{"kind":"var","name":"'b"}]}]"#
    );
    let cell = path(&c, &["effects", "Cell"]);
    assert_eq!(path(cell, &["type_params"]).encode(), r#"["K","V"]"#);
    assert_eq!(path(cell, &["operations", "0", "answer"]).encode(), r#"{"kind":"var","name":"V"}"#);
}

#[test]
fn builtin_effects_come_from_the_implementation() {
    let c = of("fn pause() { Wait.Sleep(1) }\n", None);
    let wait = path(&c, &["effects", "Wait"]);
    assert_eq!(path(wait, &["module"]), &Json::str("telos"));
    assert_eq!(path(&c, &["entries", "0", "requires"]).encode(), r#"["Wait"]"#);
}

#[test]
fn reachability_follows_payloads_and_answers() {
    let c = of(
        "type Shape = | Circle(r: Int) | Box(inner: Inner)\n\
         type Inner = | Inner(Int)\n\
         type Unused = | Unused\n\
         error Bad(shape: Shape)\n\
         effect Draw = | Paint(shape: Shape) -> Result<Int, Bad>\n\
         fn draw() { Draw.Paint(Circle(1)) }\n",
        None,
    );
    let names = |key: &str| match path(&c, &[key]) {
        Json::Object(fields) => fields.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert_eq!(names("types"), ["Inner", "Shape"]);
    assert_eq!(names("errors"), ["Bad"]);
    assert_eq!(names("effects"), ["Draw"]);
}

#[test]
fn refusals() {
    let source = Source::new("test.telos", "fn main() -> Int { missing }\n").unwrap();
    let r = telos_check::check(&telos_syntax::parse(&source).unwrap());
    assert_eq!(
        contract(&r, &Origins::single("main"), None),
        Err(ContractError::NotVerified(Status::Rejected))
    );
    let r = report("fn main() -> Int { 1 }\n");
    assert_eq!(
        contract(&r, &Origins::single("main"), Some(&["other".to_owned()])),
        Err(ContractError::UnknownEntry("other".to_owned()))
    );
}
