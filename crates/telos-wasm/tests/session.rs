//! The JSON protocol, driven natively through the same `Session` the Wasm module
//! exports.

use telos_wasm::Session;

fn ask(session: &mut Session, op: &str, request: &str) -> String {
    session.handle(op, request.as_bytes())
}

fn approval() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/approval.telos");
    let source = std::fs::read_to_string(path).expect("examples/approval.telos");
    let mut quoted = String::new();
    telos_wasm::json::write_string(&mut quoted, &source);
    quoted
}

#[test]
fn load_call_and_dispose() {
    let mut s = Session::new();
    let loaded = ask(&mut s, "load", &format!(r#"{{"source":{}}}"#, approval()));
    assert!(loaded.starts_with(r#"{"ok":{"program":1,"effects":["#), "{loaded}");
    let main = ask(&mut s, "call", r#"{"program":1,"entry":"main"}"#);
    assert_eq!(
        main,
        r#"{"ok":{"value":{"t":"tuple","items":[{"t":"tuple","items":[{"t":"int","v":"10"},{"t":"int","v":"11"}]},{"t":"tuple","items":[{"t":"int","v":"12"},{"t":"int","v":"13"}]}]}}}"#
    );
    assert_eq!(ask(&mut s, "drop_program", r#"{"program":1}"#), r#"{"ok":{"dropped":true}}"#);
    let gone = ask(&mut s, "call", r#"{"program":1,"entry":"main"}"#);
    assert!(gone.contains(r#""code":"unknown-handle""#), "{gone}");
    assert_eq!(s.counts(), (0, 0));
}

#[test]
fn suspension_answer_and_one_shot_token() {
    let mut s = Session::new();
    ask(&mut s, "load", &format!(r#"{{"source":{}}}"#, approval()));
    let started = ask(
        &mut s,
        "start",
        r#"{"program":1,"entry":"ticket_review","args":[{"t":"string","v":"ship it"}],"capabilities":["Approval"]}"#,
    );
    assert_eq!(started, r#"{"ok":{"execution":1}}"#);
    let step = ask(&mut s, "step", r#"{"execution":1}"#);
    assert_eq!(
        step,
        r#"{"ok":{"status":"suspended","token":"1:0","task":"0","request":{"effect":"Approval","op":"Wait","args":[{"t":"string","v":"ship it"}]}}}"#
    );
    // An ill-typed answer is refused and the run stays suspended.
    let wrong =
        ask(&mut s, "complete", r#"{"execution":1,"token":"1:0","answer":{"t":"int","v":"1"}}"#);
    assert!(wrong.starts_with(r#"{"error":"#), "{wrong}");
    let pending = ask(&mut s, "pending", r#"{"execution":1}"#);
    assert!(pending.contains(r#""token":"1:0""#), "{pending}");
    let ok =
        ask(&mut s, "complete", r#"{"execution":1,"token":"1:0","answer":{"t":"bool","v":true}}"#);
    assert_eq!(ok, r#"{"ok":{}}"#);
    let again =
        ask(&mut s, "complete", r#"{"execution":1,"token":"1:0","answer":{"t":"bool","v":true}}"#);
    assert!(again.starts_with(r#"{"error":"#), "{again}");
    let done = ask(&mut s, "step", r#"{"execution":1}"#);
    assert_eq!(
        done,
        r#"{"ok":{"status":"done","value":{"t":"tuple","items":[{"t":"tuple","items":[{"t":"int","v":"100"},{"t":"int","v":"101"}]},{"t":"bool","v":true}]}}}"#
    );
}

#[test]
fn big_ints_round_trip_exactly() {
    let mut s = Session::new();
    ask(&mut s, "load", r#"{"source":"fn double(n: Int) -> Int { n * 2 }"}"#);
    let out = ask(
        &mut s,
        "call",
        r#"{"program":1,"entry":"double","args":[{"t":"int","v":"-123456789012345678901234567890"}]}"#,
    );
    assert_eq!(out, r#"{"ok":{"value":{"t":"int","v":"-246913578024691357802469135780"}}}"#);
}

#[test]
fn malformed_requests_are_errors_not_panics() {
    let mut s = Session::new();
    for (op, request) in [
        ("load", "\u{0}"),
        ("load", "[]"),
        ("load", "{"),
        ("load", r#"{"source":1}"#),
        ("nope", "{}"),
        ("call", r#"{"program":"x"}"#),
        ("call", r#"{"program":9,"entry":"main"}"#),
        ("complete", r#"{"execution":1,"token":"zz","answer":{"t":"unit"}}"#),
        ("step", r#"{"execution":1,"budget":-1}"#),
    ] {
        let out = ask(&mut s, op, request);
        assert!(out.starts_with(r#"{"error":{"kind":"host""#), "{op} {request}: {out}");
    }
    let bad_utf8 = s.handle("load", b"\xff");
    assert!(bad_utf8.contains("not UTF-8"), "{bad_utf8}");
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(ask(&mut s, "load", &deep).starts_with(r#"{"error":"#));
}

#[test]
fn load_gates_report_diagnostics_with_locations() {
    let mut s = Session::new();
    let syntax = ask(&mut s, "load", r#"{"source":"fn main( {"}"#);
    assert!(syntax.contains(r#""kind":"syntax""#), "{syntax}");
    assert!(syntax.contains(r#""loc":{"line":1"#), "{syntax}");
    let check = ask(&mut s, "check", r#"{"source":"fn main() -> Int { true }"}"#);
    assert!(check.starts_with(r#"{"ok":{"status":"rejected""#), "{check}");
    let rejected = ask(&mut s, "load", r#"{"source":"fn main() -> Int { true }"}"#);
    assert!(rejected.contains(r#""reason":"rejected""#), "{rejected}");
    assert_eq!(s.counts(), (0, 0));
}

#[test]
fn step_budget_pauses_and_cancel_cleans_up() {
    let mut s = Session::new();
    ask(&mut s, "load", &format!(r#"{{"source":{}}}"#, approval()));
    ask(
        &mut s,
        "start",
        r#"{"program":1,"entry":"ticket_review","args":[{"t":"string","v":"x"}],"capabilities":["Approval"]}"#,
    );
    assert_eq!(
        ask(&mut s, "step", r#"{"execution":1,"budget":1}"#),
        r#"{"ok":{"status":"paused"}}"#
    );
    let step = ask(&mut s, "step", r#"{"execution":1}"#);
    assert!(step.contains(r#""status":"suspended""#), "{step}");
    assert_eq!(
        ask(&mut s, "cancel", r#"{"execution":1,"token":"1:0"}"#),
        r#"{"ok":{"cancel":"unwinding"}}"#
    );
    // Cancelling starts the unwinding; stepping runs the cleanup to its end.
    assert_eq!(ask(&mut s, "step", r#"{"execution":1}"#), r#"{"ok":{"status":"cancelled"}}"#);
    let again = ask(&mut s, "cancel", r#"{"execution":1,"token":"1:0"}"#);
    assert!(again.starts_with(r#"{"error":"#), "{again}");
    assert_eq!(
        ask(&mut s, "drop_execution", r#"{"execution":1}"#),
        r#"{"ok":{"dropped":true,"abandoned":false}}"#
    );
    assert_eq!(s.counts(), (1, 0));
}

#[test]
fn dropping_or_abandoning_a_live_execution_says_it_was_abandoned() {
    let mut s = Session::new();
    ask(&mut s, "load", &format!(r#"{{"source":{}}}"#, approval()));
    let start = r#"{"program":1,"entry":"ticket_review","args":[{"t":"string","v":"x"}],"capabilities":["Approval"]}"#;
    ask(&mut s, "start", start);
    ask(&mut s, "step", r#"{"execution":1}"#);
    assert_eq!(ask(&mut s, "abandon", r#"{"execution":1}"#), r#"{"ok":{"abandoned":true}}"#);
    assert_eq!(ask(&mut s, "abandon", r#"{"execution":1}"#), r#"{"ok":{"abandoned":false}}"#);
    let after = ask(&mut s, "step", r#"{"execution":1}"#);
    assert!(after.starts_with(r#"{"error":"#), "{after}");
    ask(&mut s, "start", start);
    ask(&mut s, "step", r#"{"execution":2}"#);
    assert_eq!(
        ask(&mut s, "drop_execution", r#"{"execution":2}"#),
        r#"{"ok":{"dropped":true,"abandoned":true}}"#
    );
    assert_eq!(
        ask(&mut s, "drop_execution", r#"{"execution":1}"#),
        r#"{"ok":{"dropped":true,"abandoned":false}}"#
    );
    assert_eq!(s.counts(), (1, 0));
}

#[test]
fn outline_lists_declarations_without_loading() {
    let mut s = Session::new();
    // `é` is two UTF-8 bytes and one UTF-16 unit: `range` counts UTF-16 units.
    let source = "// é\nfn a() { 1 }\n\neffect Ask =\n    | Name -> String\nfn b() { nope }";
    let mut quoted = String::new();
    telos_wasm::json::write_string(&mut quoted, source);
    let outline = ask(&mut s, "outline", &format!(r#"{{"source":{quoted}}}"#));
    assert_eq!(
        outline,
        concat!(
            r#"{"ok":{"decls":["#,
            r#"{"kind":"fn","name":"a","span":{"start":6,"end":18},"line":2,"col":1,"endLine":2,"range":{"from":5,"to":17}},"#,
            r#"{"kind":"effect","name":"Ask","span":{"start":20,"end":53},"line":4,"col":1,"endLine":5,"range":{"from":19,"to":52}},"#,
            r#"{"kind":"fn","name":"b","span":{"start":54,"end":69},"line":6,"col":1,"endLine":6,"range":{"from":53,"to":68}}"#,
            r#"]}}"#
        )
    );
    // Nothing was loaded: an unknown name is the checker's business, not outline's.
    assert_eq!(s.counts(), (0, 0));
    let bad = ask(&mut s, "outline", r#"{"source":"fn bad() { 1 +\n}"}"#);
    assert!(bad.starts_with(r#"{"error":{"kind":"syntax","reason":"syntax""#), "{bad}");
    assert!(bad.contains(r#""loc":{"line":2,"col":1}"#), "{bad}");
}

// Provisional: audit decisions P6 (List) and P9 (Float).
#[test]
fn floats_and_lists_round_trip() {
    let mut s = Session::new();
    let source = "fn mean(items: List<Float>) -> Float {\n    mut total = 0.0\n    mut count = 0.0\n    for x in items {\n        total = total + x\n        count = count + 1.0\n    }\n    total / count\n}\nfn halves(items: List<Int>) -> List<Int> { List.map(items, fn(n) { n / 2 }) }\nfn same(x: Float) -> Float { x }";
    let mut quoted = String::new();
    telos_wasm::json::write_string(&mut quoted, source);
    let loaded = ask(&mut s, "load", &format!(r#"{{"source":{quoted}}}"#));
    assert!(loaded.starts_with(r#"{"ok":{"program":1"#), "{loaded}");
    let call = |s: &mut Session, entry: &str, arg: &str| {
        ask(s, "call", &format!(r#"{{"program":1,"entry":"{entry}","args":[{arg}]}}"#))
    };
    let floats = r#"{"t":"list","items":[{"t":"float","v":"1"},{"t":"float","v":"2.5e0"},{"t":"float","v":"-0.5"}]}"#;
    assert_eq!(call(&mut s, "mean", floats), r#"{"ok":{"value":{"t":"float","v":"1.0"}}}"#);
    let ints = r#"{"t":"list","items":[{"t":"int","v":"10"},{"t":"int","v":"123456789012345678901234567890"}]}"#;
    assert_eq!(
        call(&mut s, "halves", ints),
        r#"{"ok":{"value":{"t":"list","items":[{"t":"int","v":"5"},{"t":"int","v":"61728394506172839450617283945"}]}}}"#
    );
    assert_eq!(
        call(&mut s, "halves", r#"{"t":"list","items":[]}"#),
        r#"{"ok":{"value":{"t":"list","items":[]}}}"#
    );
    // Shortest round-trip text, the sign of zero and exponents survive.
    for (x, back) in
        [("0", "0.0"), ("-0", "-0.0"), ("1e+16", "1e16"), ("0.1", "0.1"), ("-1.25e-7", "-1.25e-7")]
    {
        let out = call(&mut s, "same", &format!(r#"{{"t":"float","v":"{x}"}}"#));
        assert_eq!(out, format!(r#"{{"ok":{{"value":{{"t":"float","v":"{back}"}}}}}}"#), "{x}");
    }
    // Typed: an Int is not a Float, a List item is checked, non-finite is refused.
    for (entry, bad) in [
        ("same", r#"{"t":"int","v":"1"}"#),
        ("mean", r#"{"t":"list","items":[{"t":"int","v":"1"}]}"#),
        ("mean", r#"{"t":"tuple","items":[{"t":"float","v":"1"},{"t":"float","v":"2"}]}"#),
        ("same", r#"{"t":"float","v":"NaN"}"#),
        ("same", r#"{"t":"float","v":"-Infinity"}"#),
        ("same", r#"{"t":"float","v":"1.5.2"}"#),
        ("same", r#"{"t":"float","v":"inf"}"#),
        ("same", r#"{"t":"float","v":1.5}"#),
    ] {
        let out = call(&mut s, entry, bad);
        assert!(out.starts_with(r#"{"error":"#), "{entry} {bad}: {out}");
    }
}

const DATA: &str = r#"type Shape =
    | Circle(Int)
    | Square(Int)

type Mouse =
    | Click(Int)

type Input =
    | ..Mouse
    | Quit

effect Ask =
    | Pick(prompt: String) -> Shape
    | Who -> { name: String, age: Int }
    | Maybe -> Option<Int>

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

fn nest(u: { name: String, age: Int }) -> (Option<{ who: { name: String, age: Int }, shapes: List<Shape> }>, Int?) {
    (Some({ who: u, shapes: [Circle(1), Square(2)] }), None)
}

fn ask() -> ({ name: String, age: Int }, Shape, Option<Int>) {
    let s = Ask.Pick("shape?")
    let w = Ask.Who
    let m = Ask.Maybe
    (w, grow(s), m)
}"#;

fn load_data(s: &mut Session) {
    let mut quoted = String::new();
    telos_wasm::json::write_string(&mut quoted, DATA);
    let loaded = ask(s, "load", &format!(r#"{{"source":{quoted}}}"#));
    assert!(loaded.starts_with(r#"{"ok":{"program":1"#), "{loaded}");
}

const ADA: &str =
    r#"{"t":"record","fields":{"name":{"t":"string","v":"Ada"},"age":{"t":"int","v":"36"}}}"#;

#[test]
fn records_and_unions_keep_field_names_and_nominal_identity() {
    let mut s = Session::new();
    load_data(&mut s);
    let call = |s: &mut Session, entry: &str, arg: &str| {
        ask(s, "call", &format!(r#"{{"program":1,"entry":"{entry}","args":[{arg}]}}"#))
    };
    assert_eq!(
        call(
            &mut s,
            "grow",
            r#"{"t":"variant","named":"Shape","tag":"Circle","fields":[{"t":"int","v":"2"}]}"#
        ),
        r#"{"ok":{"value":{"t":"variant","named":"Shape","tag":"Circle","fields":[{"t":"int","v":"3"}]}}}"#
    );
    // A spread-in constructor keeps the union that declares it (§2.3.3).
    let click = r#"{"t":"variant","named":"Mouse","tag":"Click","fields":[{"t":"int","v":"7"}]}"#;
    assert_eq!(call(&mut s, "echo", click), format!(r#"{{"ok":{{"value":{click}}}}}"#));
    let quit = r#"{"t":"variant","named":"Input","tag":"Quit","fields":[]}"#;
    assert_eq!(call(&mut s, "echo", quit), format!(r#"{{"ok":{{"value":{quit}}}}}"#));
    // Records come out with their field names, in name order.
    assert_eq!(
        call(&mut s, "rename", ADA),
        r#"{"ok":{"value":{"t":"record","fields":{"age":{"t":"int","v":"36"},"name":{"t":"string","v":"Grace"}}}}}"#
    );
    // Nested: Option of a record holding a record and a list of union values; `T?`.
    assert_eq!(
        call(&mut s, "nest", ADA),
        concat!(
            r#"{"ok":{"value":{"t":"tuple","items":["#,
            r#"{"t":"variant","family":"Option","tag":"Some","fields":[{"t":"record","fields":{"#,
            r#""shapes":{"t":"list","items":["#,
            r#"{"t":"variant","named":"Shape","tag":"Circle","fields":[{"t":"int","v":"1"}]},"#,
            r#"{"t":"variant","named":"Shape","tag":"Square","fields":[{"t":"int","v":"2"}]}]},"#,
            r#""who":{"t":"record","fields":{"age":{"t":"int","v":"36"},"name":{"t":"string","v":"Ada"}}}}}]},"#,
            r#"{"t":"variant","family":"Option","tag":"None","fields":[]}]}}}"#
        )
    );
    // Refused: an undeclared union, a constructor of another union, a missing or an
    // extra field, a repeated field, malformed fields.
    for (entry, bad, why) in [
        (
            "grow",
            r#"{"t":"variant","named":"Door","tag":"Open","fields":[]}"#,
            "No union named Door",
        ),
        (
            "echo",
            r#"{"t":"variant","named":"Input","tag":"Click","fields":[{"t":"int","v":"1"}]}"#,
            "No constructor Click in Input",
        ),
        (
            "grow",
            r#"{"t":"variant","named":"Shape","tag":"Circle","fields":[]}"#,
            "Circle takes 1 field(s), got 0",
        ),
        (
            "rename",
            r#"{"t":"record","fields":{"name":{"t":"string","v":"Ada"}}}"#,
            "Expected field age",
        ),
        (
            "rename",
            r#"{"t":"record","fields":{"name":{"t":"string","v":"Ada"},"age":{"t":"int","v":"1"},"id":{"t":"int","v":"2"}}}"#,
            "Unexpected field id",
        ),
        (
            "rename",
            r#"{"t":"record","fields":{"name":{"t":"string","v":"A"},"name":{"t":"string","v":"B"},"age":{"t":"int","v":"1"}}}"#,
            "repeated",
        ),
        ("rename", r#"{"t":"record","fields":[]}"#, "fields of a record value must be an object"),
    ] {
        let out = call(&mut s, entry, bad);
        assert!(out.starts_with(r#"{"error":"#) && out.contains(why), "{entry} {bad}: {out}");
    }
}

#[test]
fn host_answers_build_records_unions_and_options() {
    let mut s = Session::new();
    load_data(&mut s);
    let started = ask(&mut s, "start", r#"{"program":1,"entry":"ask","capabilities":["Ask"]}"#);
    assert_eq!(started, r#"{"ok":{"execution":1}}"#);
    let step = ask(&mut s, "step", r#"{"execution":1}"#);
    assert!(step.contains(r#""op":"Pick""#), "{step}");
    // A constructor no union of the program declares is refused; the run stays suspended.
    let wrong = ask(
        &mut s,
        "complete",
        r#"{"execution":1,"token":"1:0","answer":{"t":"variant","named":"Shape","tag":"Triangle","fields":[]}}"#,
    );
    assert!(
        wrong.starts_with(r#"{"error":"#) && wrong.contains("No constructor Triangle"),
        "{wrong}"
    );
    let pending = ask(&mut s, "pending", r#"{"execution":1}"#);
    assert!(pending.contains(r#""token":"1:0""#), "{pending}");
    let answers = [
        r#"{"t":"variant","named":"Shape","tag":"Square","fields":[{"t":"int","v":"4"}]}"#,
        ADA,
        r#"{"t":"variant","family":"Option","tag":"Some","fields":[{"t":"int","v":"99999999999999999999"}]}"#,
    ];
    for (i, answer) in answers.iter().enumerate() {
        if i > 0 {
            let step = ask(&mut s, "step", r#"{"execution":1}"#);
            assert!(step.contains(r#""status":"suspended""#), "{step}");
        }
        let ok = ask(
            &mut s,
            "complete",
            &format!(r#"{{"execution":1,"token":"1:{i}","answer":{answer}}}"#),
        );
        assert_eq!(ok, r#"{"ok":{}}"#, "answer {i}");
    }
    assert_eq!(
        ask(&mut s, "step", r#"{"execution":1}"#),
        concat!(
            r#"{"ok":{"status":"done","value":{"t":"tuple","items":["#,
            r#"{"t":"record","fields":{"age":{"t":"int","v":"36"},"name":{"t":"string","v":"Ada"}}},"#,
            r#"{"t":"variant","named":"Shape","tag":"Square","fields":[{"t":"int","v":"5"}]},"#,
            r#"{"t":"variant","family":"Option","tag":"Some","fields":[{"t":"int","v":"99999999999999999999"}]}]}}}"#
        )
    );
}

#[test]
fn outline_lists_type_declarations_and_their_own_constructors() {
    let mut s = Session::new();
    let source = "type Mouse =\n    | Click(Int, Int)\ntype Input =\n    | ..Mouse\n    | Quit\ntype User = { name: String }";
    let mut quoted = String::new();
    telos_wasm::json::write_string(&mut quoted, source);
    let outline = ask(&mut s, "outline", &format!(r#"{{"source":{quoted}}}"#));
    assert!(outline.contains(r#"{"kind":"type","name":"Mouse","#), "{outline}");
    assert!(outline.contains(r#""ctors":[{"name":"Click","arity":2}]}"#), "{outline}");
    // Input declares Quit only: Click belongs to Mouse.
    assert!(outline.contains(r#""ctors":[{"name":"Quit","arity":0}]}"#), "{outline}");
    // An alias has no constructors.
    assert!(outline.contains(r#"{"kind":"type","name":"User","#), "{outline}");
    assert_eq!(outline.matches("ctors").count(), 2, "{outline}");
}

#[test]
fn outline_lists_error_sets_as_written() {
    let mut s = Session::new();
    let source = "error NotFound(id: Int)\nerror Lookup = NotFound | ..Io\nerror Io {\n    Missing(path: String)\n    Denied\n}\nfn f() { 1 }";
    let mut quoted = String::new();
    telos_wasm::json::write_string(&mut quoted, source);
    let outline = ask(&mut s, "outline", &format!(r#"{{"source":{quoted}}}"#));
    // Source order, and the group's member errors are not separate declarations.
    let kinds: Vec<&str> =
        outline.split(r#"{"kind":""#).skip(1).filter_map(|rest| rest.split('"').next()).collect();
    assert_eq!(kinds, ["error", "errorset", "errorset", "fn"], "{outline}");
    assert!(
        outline.contains(concat!(
            r#"{"kind":"errorset","name":"Lookup","#,
            r#""span":{"start":24,"end":54},"line":2,"col":1,"endLine":2,"#,
            r#""range":{"from":24,"to":54},"#,
            r#""members":[{"name":"NotFound","spread":false},{"name":"Io","spread":true}]}"#
        )),
        "{outline}"
    );
    assert!(
        outline.contains(concat!(
            r#"{"kind":"errorset","name":"Io","span":{"start":55,"end":104},"line":3,"col":1,"endLine":6,"#,
            r#""range":{"from":55,"to":104},"#,
            r#""members":[{"name":"Missing","spread":false},{"name":"Denied","spread":false}],"#,
            r#""errors":[{"name":"Missing","arity":1},{"name":"Denied","arity":0}]}"#
        )),
        "{outline}"
    );
}

#[test]
fn catch_caused_by_and_guards_run_through_the_session() {
    let mut s = Session::new();
    let source = "error NotFound(id: Int)\nerror Unavailable\nerror Gone\nerror Lookup = NotFound | Unavailable\n\
fn find(n: Int) -> Result<Int, Lookup> {\n    match n {\n        0 => NotFound(0)\n        1 => Unavailable\n        _ => n\n    }\n}\n\
fn partial(n: Int) -> Result<Int, Unavailable> {\n    (find(n)) catch {\n        NotFound(id) ?> id == 0 => 100\n        NotFound(_) => 200\n    }\n}\n\
fn block(n: Int) -> Result<Int, Gone> {\n    {\n        let x = find(n)!\n        x * 2\n    } catch {\n        NotFound(_) => 0\n        Unavailable as e => Gone caused_by e\n    }\n}";
    let mut quoted = String::new();
    telos_wasm::json::write_string(&mut quoted, source);
    let loaded = ask(&mut s, "load", &format!(r#"{{"source":{quoted}}}"#));
    assert!(loaded.starts_with(r#"{"ok":{"program":1"#), "{loaded}");
    let call = |s: &mut Session, entry: &str, n: i64| {
        let req = format!(r#"{{"program":1,"entry":"{entry}","args":[{{"t":"int","v":"{n}"}}]}}"#);
        ask(s, "call", &req)
    };
    let ok = |v: &str| {
        format!(
            r#"{{"ok":{{"value":{{"t":"variant","family":"Result","tag":"Ok","fields":[{v}]}}}}}}"#
        )
    };
    let err = |name: &str| {
        format!(
            r#"{{"ok":{{"value":{{"t":"variant","family":"Result","tag":"Err","fields":[{{"t":"variant","family":"error","tag":"{name}","fields":[]}}]}}}}}}"#
        )
    };
    let int = |n: i64| format!(r#"{{"t":"int","v":"{n}"}}"#);
    assert_eq!(call(&mut s, "partial", 0), ok(&int(100)));
    assert_eq!(call(&mut s, "partial", 1), err("Unavailable"));
    assert_eq!(call(&mut s, "partial", 7), ok(&int(7)));
    assert_eq!(call(&mut s, "block", 0), ok(&int(0)));
    // caused_by raises only the replacement: the cause is diagnostic only (§8.5).
    assert_eq!(call(&mut s, "block", 1), err("Gone"));
    assert_eq!(call(&mut s, "block", 4), ok(&int(8)));
}

#[test]
fn error_set_misuse_is_located_by_the_checker() {
    let mut s = Session::new();
    for (source, code, loc) in [
        (
            "error A\nerror S = A\nfn f() -> Result<Int, S> {\n    S\n}",
            "error-type-position",
            (4, 5),
        ),
        (
            "error A\nfn f(n: Int) -> Int {\n    match n {\n        x ?> x! => 1\n        _ => 0\n    }\n}",
            "propagate-non-result",
            (4, 15),
        ),
        (
            "error A\nfn f() -> Int {\n    (1) catch {\n        _ => 2\n    }\n}",
            "propagate-non-result",
            (3, 6),
        ),
    ] {
        let mut quoted = String::new();
        telos_wasm::json::write_string(&mut quoted, source);
        let r = ask(&mut s, "load", &format!(r#"{{"source":{quoted}}}"#));
        assert!(r.starts_with(r#"{"error":"#), "{r}");
        assert!(r.contains(&format!(r#""code":"{code}""#)), "{source}: {r}");
        assert!(
            r.contains(&format!(r#""loc":{{"line":{},"col":{}}}"#, loc.0, loc.1)),
            "{source}: {r}"
        );
    }
    let mut quoted = String::new();
    telos_wasm::json::write_string(
        &mut quoted,
        "effect E =\n    | A\nimpl h() for E {\n    A ?> true => ()\n}",
    );
    let r = ask(&mut s, "outline", &format!(r#"{{"source":{quoted}}}"#));
    assert!(r.starts_with(r#"{"error":{"kind":"syntax""#), "{r}");
    assert!(r.contains("Guards are allowed on match and catch arms only"), "{r}");
    assert!(r.contains(r#""loc":{"line":4,"col":7}"#), "{r}");
}

#[test]
fn std_lists_the_bundled_library() {
    let mut s = Session::new();
    let std = ask(&mut s, "std", "{}");
    assert!(std.starts_with(r#"{"ok":{"version":"0.4.0","modules":[{"path":"std/cli","origin":"std/cli.telos","source":"#), "{std}");
    for path in [
        "std/codec",
        "std/display",
        "std/equal",
        "std/int",
        "std/iterate",
        "std/json",
        "std/list",
        "std/module",
        "std/option",
        "std/pair",
        "std/protocol",
        "std/result",
        "std/string",
        "std/test",
    ] {
        assert!(std.contains(&format!(r#""path":"{path}""#)), "{path} in {std}");
    }
    assert_eq!(s.counts(), (0, 0));
}
