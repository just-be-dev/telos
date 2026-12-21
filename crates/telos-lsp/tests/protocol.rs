//! Drive the binary with framed messages, including non-ASCII source and string IDs.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const URI: &str = "file:///work%20tree/main.telos";

fn session(messages: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_telos-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start server");
    let mut input = child.stdin.take().expect("stdin");
    for message in messages {
        let mut message = message.clone();
        message["jsonrpc"] = json!("2.0");
        let body = message.to_string();
        write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).expect("write");
    }
    drop(input);
    let output = child.wait_with_output().expect("wait");
    assert!(output.status.success());
    let mut bytes = std::str::from_utf8(&output.stdout).expect("UTF-8");
    let mut replies = Vec::new();
    while !bytes.is_empty() {
        let (header, rest) = bytes.split_once("\r\n\r\n").expect("header");
        let size =
            header.strip_prefix("Content-Length: ").expect("length").parse().expect("number");
        let (body, tail) = rest.split_at(size);
        let reply: Value = serde_json::from_str(body).expect("JSON");
        assert_eq!(reply["jsonrpc"], "2.0");
        replies.push(reply);
        bytes = tail;
    }
    replies
}

fn run(messages: &[Value]) -> Vec<Value> {
    let mut input = vec![
        json!({"id":0,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
    ];
    input.extend_from_slice(messages);
    input.push(json!({"id":"end","method":"shutdown"}));
    input.push(json!({"method":"exit"}));
    let mut replies = session(&input);
    assert_eq!(replies.remove(0)["result"]["capabilities"]["textDocumentSync"]["change"], 1);
    assert_eq!(replies.pop(), Some(json!({"jsonrpc":"2.0","id":"end","result":null})));
    replies
}

fn open(uri: &str, text: &str) -> Value {
    json!({"method":"textDocument/didOpen","params":{"textDocument":{
        "uri":uri,"languageId":"telos","version":1,"text":text
    }}})
}

fn change(uri: &str, version: i32, text: &str) -> Value {
    json!({"method":"textDocument/didChange","params":{
        "textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]
    }})
}

fn close(uri: &str) -> Value {
    json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":uri}}})
}

fn query(method: &str, line: u32, character: u32) -> Value {
    json!({"id":method,"method":format!("textDocument/{method}"),"params":{
        "textDocument":{"uri":URI},"position":{"line":line,"character":character}
    }})
}

#[test]
fn diagnostics_are_versioned_utf16_and_cleared_on_repair_and_close() {
    let out = run(&[
        open(URI, "// comment\r\nfn main() { \"😀\" + missing }"),
        change(URI, 3, "fn main() {"),
        change(URI, 2, "fn main() { old }"),
        change(URI, 4, "fn main() { 42 }"),
        close(URI),
        query("hover", 0, 3),
    ]);
    assert_eq!(out.len(), 5);
    assert_eq!(out[0]["method"], "textDocument/publishDiagnostics");
    let findings = &out[0]["params"]["diagnostics"];
    assert_eq!(findings[0]["code"], "type-mismatch");
    assert_eq!(findings[1]["severity"], 1);
    assert_eq!(findings[1]["code"], "unknown-name");
    assert_eq!(
        findings[1]["range"],
        json!({"start":{"line":1,"character":19},"end":{"line":1,"character":26}})
    );
    assert_eq!(out[1]["params"]["version"], 3);
    assert_eq!(out[1]["params"]["diagnostics"][0]["code"], "syntax");
    assert_eq!(out[2]["params"], json!({"uri":URI,"version":4,"diagnostics":[]}));
    assert_eq!(out[3]["params"], json!({"uri":URI,"diagnostics":[]}));
    assert_eq!(out[4]["result"], Value::Null);
}

#[test]
fn warnings_and_incomplete_checks_are_distinct() {
    let out = run(&[
        open(
            URI,
            "effect Ask = | Get(n: Int) -> Int\nimpl x() for Ask { Get(1) => 1\n Get(2) => 2\n}",
        ),
        change(
            URI,
            2,
            "effect A = | Get -> Int\neffect B = | Get -> Int\nfn f(x) { let n = x.Get\n g(x) }\nfn g(y: A) -> Int { f(y) }",
        ),
    ]);
    assert_eq!(out[0]["params"]["diagnostics"][0]["severity"], 2);
    assert_eq!(out[1]["params"]["diagnostics"][0]["severity"], 3);
}

#[test]
fn inferred_signature_and_definition_respect_scopes_and_edits() {
    let out = run(&[
        open(
            URI,
            "effect Die = | Roll -> Int\nfn roll() { Die.Roll }\nfn main() { roll() }\nfn local(roll: Int) { roll }\n// roll",
        ),
        query("hover", 2, 13),
        query("definition", 2, 13),
        query("definition", 1, 12),
        query("hover", 3, 22),
        query("definition", 4, 3),
        change(URI, 2, "fn main() {"),
        query("hover", 2, 13),
    ]);
    assert_eq!(out[1]["result"]["contents"]["value"], "roll: fn() -> Int requires { Die }");
    assert_eq!(out[2]["result"]["range"]["start"], json!({"line":1,"character":3}));
    assert_eq!(out[3]["result"]["range"]["start"], json!({"line":0,"character":7}));
    for i in [4, 5, 7] {
        assert_eq!(out[i]["result"], Value::Null);
    }
}

#[test]
fn std_and_open_imports_recheck_dependents() {
    let math = "file:///work%20tree/math.telos";
    let out = run(&[
        open(URI, "import std/int\nfn main() { int.abs(-2) }"),
        query("hover", 1, 17),
        change(URI, 2, "import math\nfn main() { math.add(1) }"),
        open(math, "pub fn add(n: Int) { n + 1 }"),
        query("definition", 1, 17),
        change(math, 2, "pub fn add(n: String) { n }"),
        close(math),
    ]);
    assert_eq!(out[1]["result"]["contents"]["value"], "abs: fn(Int) -> Int");
    assert_eq!(out[2]["params"]["diagnostics"][0]["code"], "unresolved-module");
    assert_eq!(out[3]["params"], json!({"uri":URI,"version":2,"diagnostics":[]}));
    assert_eq!(out[5]["result"]["uri"], math);
    assert_eq!(out[5]["result"]["range"]["start"], json!({"line":0,"character":7}));
    assert_eq!(out[6]["params"]["diagnostics"][0]["code"], "type-mismatch");
    assert_eq!(out[9]["params"]["diagnostics"][0]["code"], "unresolved-module");
}

#[test]
fn invalid_requests_receive_protocol_errors() {
    let out = session(&[
        query("hover", 1, 2),
        json!({"id":0,"method":"initialize","params":{"capabilities":{}}}),
        json!({"method":"initialized","params":{}}),
        json!({"id":1,"method":"textDocument/hover","params":{}}),
        json!({"id":2,"method":"unknown"}),
        json!({"id":3,"method":"shutdown"}),
        query("definition", 1, 2),
        json!({"method":"exit"}),
    ]);
    assert_eq!(out[0]["error"]["code"], -32002);
    assert_eq!(out[2]["error"]["code"], -32602);
    assert_eq!(out[3]["error"]["code"], -32601);
    assert_eq!(out[5]["error"]["code"], -32600);
}
