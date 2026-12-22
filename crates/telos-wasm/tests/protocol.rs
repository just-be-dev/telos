//! The protocol transcript: every request a set of host scenarios sends, with the
//! response the native build gives, in `tests/fixtures/protocol.jsonl`.
//!
//! `test/wasm.test.ts` replays each request against the Wasm build and requires the
//! same bytes back, so the module and the native crates are checked to agree on the
//! whole corpus, the examples (approval, ATM, a checkers game driven by a host), the
//! load gates, the step budget, one-shot tokens, cancellation, limits and malformed
//! input. After a deliberate change, re-record with
//! `mise run wasm:bless`.
//!
//! One line per exchange: `{"op":...,"request":"<JSON text>","response":"<JSON text>"}`.
//! Requests are text, so malformed ones are recorded byte for byte (as long as they
//! are UTF-8; the non-UTF-8 case is a test of its own on both sides).

use std::path::Path;

use telos_wasm::Session;
use telos_wasm::json::{self, Json};

const FIXTURE: &str = "tests/fixtures/protocol.jsonl";

struct Recorder {
    session: Session,
    lines: String,
}

impl Recorder {
    fn ask(&mut self, op: &str, request: &str) -> Json {
        let response = self.session.handle(op, request.as_bytes());
        let line = Json::object([
            ("op", Json::str(op)),
            ("request", Json::str(request)),
            ("response", Json::str(response.clone())),
        ]);
        self.lines.push_str(&line.encode());
        self.lines.push('\n');
        json::parse(&response).expect("responses are JSON")
    }

    fn ok(&mut self, op: &str, request: &str) -> Json {
        let response = self.ask(op, request);
        response.get("ok").cloned().unwrap_or_else(|| panic!("{op} {request}: {response:?}"))
    }
}

fn quote(text: &str) -> String {
    let mut out = String::new();
    json::write_string(&mut out, text);
    out
}

fn example(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../").join(path);
    std::fs::read_to_string(path).expect("example source")
}

fn int(n: i64) -> String {
    format!(r#"{{"t":"int","v":"{n}"}}"#)
}

fn number(json: &Json, key: &str) -> u64 {
    match json.get(key) {
        Some(Json::Number(n)) => n.parse().expect("handle"),
        other => panic!("{key}: {other:?}"),
    }
}

fn text(json: &Json, key: &str) -> String {
    match json.get(key) {
        Some(Json::String(s)) => s.clone(),
        other => panic!("{key}: {other:?}"),
    }
}

/// Every corpus program: load it, call `main` when it loads, free it.
fn corpus(r: &mut Recorder) {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../telos-runtime/tests/fixtures/eval.txt");
    let fixture = std::fs::read_to_string(path).expect("corpus");
    let mut name = String::new();
    for line in fixture.lines() {
        if let Some(n) = line.strip_prefix("case ") {
            name = n.to_owned();
        } else if let Some(source) = line.strip_prefix("source ") {
            let request = format!(r#"{{"source":{source},"name":{}}}"#, quote(&name));
            let loaded = r.ask("load", &request);
            if let Some(ok) = loaded.get("ok") {
                let program = number(ok, "program");
                if let Some(Json::Array(functions)) = ok.get("functions")
                    && functions.contains(&Json::str("main"))
                {
                    r.ask("call", &format!(r#"{{"program":{program},"entry":"main"}}"#));
                }
                r.ask("drop_program", &format!(r#"{{"program":{program}}}"#));
            }
            r.ask("check", &request);
        }
    }
}

fn approval(r: &mut Recorder) {
    let source = quote(&example("examples/approval.telos"));
    let p = number(
        &r.ok("load", &format!(r#"{{"source":{source},"name":"approval.telos"}}"#)),
        "program",
    );
    r.ask("call", &format!(r#"{{"program":{p},"entry":"main"}}"#));
    r.ask("signature", &format!(r#"{{"program":{p},"entry":"ticket_review"}}"#));
    r.ask("signature", &format!(r#"{{"program":{p},"entry":"nope"}}"#));
    // The host contract: one entry, then an unknown one and a malformed request.
    r.ask("contract", &format!(r#"{{"program":{p},"entries":["ticket_review"]}}"#));
    r.ask("contract", &format!(r#"{{"program":{p},"entries":["nope"]}}"#));
    r.ask("contract", &format!(r#"{{"program":{p},"entries":"main"}}"#));
    // Needs the host: refused as an eager call, and without the capability.
    r.ask(
        "call",
        &format!(r#"{{"program":{p},"entry":"ticket_review","args":[{{"t":"string","v":"x"}}]}}"#),
    );
    r.ask(
        "start",
        &format!(r#"{{"program":{p},"entry":"ticket_review","args":[{{"t":"string","v":"x"}}]}}"#),
    );
    r.ask("start", &format!(r#"{{"program":{p},"entry":"ticket_review","args":[{{"t":"string","v":"x"}}],"capabilities":["Nope"]}}"#));
    r.ask(
        "start",
        &format!(
            r#"{{"program":{p},"entry":"ticket_review","args":[{}],"capabilities":["Approval"]}}"#,
            int(1)
        ),
    );
    r.ask(
        "start",
        &format!(
            r#"{{"program":{p},"entry":"ticket_review","args":[],"capabilities":["Approval"]}}"#
        ),
    );
    let e = number(
        &r.ok("start", &format!(r#"{{"program":{p},"entry":"ticket_review","args":[{{"t":"string","v":"ship it"}}],"capabilities":["Approval"]}}"#)),
        "execution",
    );
    r.ask("pending", &format!(r#"{{"execution":{e}}}"#));
    r.ask("step", &format!(r#"{{"execution":{e},"budget":0}}"#));
    r.ask("step", &format!(r#"{{"execution":{e},"budget":"3"}}"#));
    let s = r.ok("step", &format!(r#"{{"execution":{e}}}"#));
    let token = text(&s, "token");
    r.ask("step", &format!(r#"{{"execution":{e}}}"#)); // the same suspension again
    r.ask("pending", &format!(r#"{{"execution":{e}}}"#));
    for bad in
        [int(1), r#"{"t":"unit"}"#.to_owned(), r#"{"t":"opaque","text":"<fn f>"}"#.to_owned()]
    {
        r.ask("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{bad}}}"#));
    }
    r.ask(
        "complete",
        &format!(r#"{{"execution":{e},"token":"{e}:7","answer":{{"t":"bool","v":true}}}}"#),
    );
    r.ask(
        "complete",
        &format!(r#"{{"execution":{e},"token":"{token}","answer":{{"t":"bool","v":true}}}}"#),
    );
    r.ask(
        "complete",
        &format!(r#"{{"execution":{e},"token":"{token}","answer":{{"t":"bool","v":true}}}}"#),
    );
    r.ask("cancel", &format!(r#"{{"execution":{e},"token":"{token}"}}"#));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));

    // Cancel: the run ends; its token is spent and a token of it is foreign elsewhere.
    let start = format!(
        r#"{{"program":{p},"entry":"ticket_review","args":[{{"t":"string","v":"no"}}],"capabilities":["Approval"]}}"#
    );
    let a = number(&r.ok("start", &start), "execution");
    let b = number(&r.ok("start", &start), "execution");
    let ta = text(&r.ok("step", &format!(r#"{{"execution":{a}}}"#)), "token");
    r.ask("step", &format!(r#"{{"execution":{b}}}"#));
    r.ask(
        "complete",
        &format!(r#"{{"execution":{b},"token":"{ta}","answer":{{"t":"bool","v":false}}}}"#),
    );
    r.ask("cancel", &format!(r#"{{"execution":{a},"token":"{ta}"}}"#));
    r.ask("cancel", &format!(r#"{{"execution":{a},"token":"{ta}"}}"#));
    r.ask(
        "complete",
        &format!(r#"{{"execution":{a},"token":"{ta}","answer":{{"t":"bool","v":false}}}}"#),
    );
    r.ask("step", &format!(r#"{{"execution":{a}}}"#));
    r.ask("step", &format!(r#"{{"execution":{a}}}"#));
    // Programs and executions are independent: drop the program, finish b.
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
    let tb = text(
        &r.ok("pending", &format!(r#"{{"execution":{b}}}"#))
            .get("suspension")
            .cloned()
            .expect("pending"),
        "token",
    );
    r.ask(
        "complete",
        &format!(r#"{{"execution":{b},"token":"{tb}","answer":{{"t":"bool","v":false}}}}"#),
    );
    r.ask("step", &format!(r#"{{"execution":{b}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{a}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{b}}}"#));
    r.ask("stats", "{}");
}

fn atm(r: &mut Recorder) {
    let source = quote(&example("examples/atm.telos"));
    let p =
        number(&r.ok("load", &format!(r#"{{"source":{source},"name":"atm.telos"}}"#)), "program");
    r.ask("call", &format!(r#"{{"program":{p},"entry":"offline"}}"#));
    r.ask("signature", &format!(r#"{{"program":{p},"entry":"main"}}"#));
    let e = number(
        &r.ok("start", &format!(r#"{{"program":{p},"entry":"main","capabilities":["Bank"]}}"#)),
        "execution",
    );
    let ok = |inner: &str| {
        format!(r#"{{"t":"variant","family":"Result","tag":"Ok","fields":[{inner}]}}"#)
    };
    for answer in [ok(&int(7)), ok(&format!(r#"{{"t":"tuple","items":[{},{}]}}"#, int(7), int(50)))]
    {
        let token = text(&r.ok("step", &format!(r#"{{"execution":{e}}}"#)), "token");
        r.ok("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{answer}}}"#));
    }
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    // An answer is checked against the operation's declared answer type in full
    // (answer contracts, §10): an `Option` for a `Result<Int, BankError>` is refused
    // and the execution stays suspended on the same token.
    let e = number(
        &r.ok("start", &format!(r#"{{"program":{p},"entry":"main","capabilities":["Bank"]}}"#)),
        "execution",
    );
    let token = text(&r.ok("step", &format!(r#"{{"execution":{e}}}"#)), "token");
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{{"t":"variant","family":"Option","tag":"Some","fields":[{}]}}}}"#, int(7)));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    let e = number(
        &r.ok("start", &format!(r#"{{"program":{p},"entry":"attempt","capabilities":["Bank"]}}"#)),
        "execution",
    );
    let token = text(&r.ok("step", &format!(r#"{{"execution":{e}}}"#)), "token");
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{{"t":"variant","family":"Result","tag":"Err","fields":[{{"t":"variant","family":"error","tag":"Nope","fields":[]}}]}}}}"#));
    r.ok("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{{"t":"variant","family":"Result","tag":"Err","fields":[{{"t":"variant","family":"error","tag":"BankError","fields":[]}}]}}}}"#));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

/// Play through Terminal alone, as examples/checkers/checkers.ts does.
fn checkers(r: &mut Recorder) {
    let source = quote(&example("examples/checkers/checkers.telos"));
    let p = number(
        &r.ok("load", &format!(r#"{{"source":{source},"name":"checkers.telos"}}"#)),
        "program",
    );
    let e = number(
        &r.ok("start", &format!(r#"{{"program":{p},"entry":"play","capabilities":["Terminal"]}}"#)),
        "execution",
    );
    // Help, an unreadable line, an illegal move, then f6-e5, c3-d4 and Black's
    // jump e5xc3; then quit.
    let lines = ["?", "zz", "a1-b2", "f6-e5", "c3-d4", "E5xc3", "q"];
    let mut next = lines.iter();
    let mut output = String::new();
    loop {
        let step = r.ok("step", &format!(r#"{{"execution":{e},"budget":100000}}"#));
        match text(&step, "status").as_str() {
            "paused" => continue,
            "done" => break,
            _ => {}
        }
        let token = text(&step, "token");
        let request = step.get("request").expect("request");
        assert_eq!(text(request, "effect"), "Terminal");
        let answer = match text(request, "op").as_str() {
            "Write" => {
                let Some(Json::Array(args)) = request.get("args") else { panic!("missing text") };
                output.push_str(&text(&args[0], "v"));
                r#"{"t":"unit"}"#.to_owned()
            }
            "ReadLine" => {
                let items = next
                    .next()
                    .expect("scripted line")
                    .chars()
                    .map(|ch| format!(r#"{{"t":"string","v":{}}}"#, quote(&ch.to_string())))
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    r#"{{"t":"variant","family":"Option","tag":"Some","fields":[{{"t":"list","items":[{items}]}}]}}"#
                )
            }
            other => panic!("unexpected request {other}"),
        };
        r.ok("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{answer}}}"#));
    }
    assert!(next.next().is_none());
    assert!(output.contains("You have no piece on that square."));
    // Black sits on c3, d4 was captured, e5 is empty.
    assert!(output.contains("5  .   .   .   .    5\n4    .   .   .   .  4\n3  w   b   w   w    3"));
    assert!(output.ends_with("White quits. Black wins.\n"));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

fn values_limits_and_malformed_input(r: &mut Recorder) {
    let source = quote(
        "error Oops\n\
         fn double(n: Int) -> Int { n * 2 }\n\
         fn echo(s: String) -> String { s }\n\
         fn deep(n: Int) -> Int { n == 0 ? { 0 } ?? { 1 + deep(n - 1) } }\n\
         fn pick(r: Result<Int, Oops>) -> Int {\n    match r {\n        Ok(n) => n\n        Err(_) => 0\n    }\n}\n\
         fn closure() { fn(x: Int) { x } }\n",
    );
    let p = number(&r.ok("load", &format!(r#"{{"source":{source}}}"#)), "program");
    for n in ["0", "-1", "9223372036854775807", "-123456789012345678901234567890123456789"] {
        r.ask(
            "call",
            &format!(r#"{{"program":{p},"entry":"double","args":[{{"t":"int","v":"{n}"}}]}}"#),
        );
    }
    for s in ["", "héllo wörld", "\u{1F600} \u{2028} \"q\" \\ \u{0} \u{7f}", "\n\t"] {
        r.ask(
            "call",
            &format!(
                r#"{{"program":{p},"entry":"echo","args":[{{"t":"string","v":{}}}]}}"#,
                quote(s)
            ),
        );
    }
    r.ask("call", &format!(r#"{{"program":{p},"entry":"pick","args":[{{"t":"variant","family":"Result","tag":"Ok","fields":[{}]}}]}}"#, int(5)));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"pick","args":[{{"t":"variant","family":"Result","tag":"Ok","fields":[]}}]}}"#));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"pick","args":[{{"t":"variant","named":"Door","tag":"Open","fields":[]}}]}}"#));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"closure"}}"#));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"deep","args":[{}]}}"#, int(2000)));
    r.ask(
        "call",
        &format!(r#"{{"program":{p},"entry":"double","args":[{{"t":"int","v":"1e3"}}]}}"#),
    );
    r.ask("call", &format!(r#"{{"program":{p},"entry":"double","args":[{},{}]}}"#, int(1), int(2)));
    // Limits: a small frame limit stops deep recursion with a runtime error.
    let e = number(
        &r.ok(
            "start",
            &format!(
                r#"{{"program":{p},"entry":"deep","args":[{}],"limits":{{"maxFrames":50}}}}"#,
                int(500)
            ),
        ),
        "execution",
    );
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask(
        "start",
        &format!(
            r#"{{"program":{p},"entry":"deep","args":[{}],"limits":{{"maxFrames":-1}}}}"#,
            int(5)
        ),
    );
    r.ask(
        "start",
        &format!(r#"{{"program":{p},"entry":"deep","args":[{}],"limits":{{"bogus":1}}}}"#, int(5)),
    );
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));

    for (op, request) in [
        ("load", ""),
        ("load", "{"),
        ("load", "[]"),
        ("load", "{}"),
        ("load", r#"{"source":1}"#),
        ("load", r#"{"source":"fn main() { 1 }","name":2}"#),
        ("load", r#"{"source":"fn main() { 1 }"} trailing"#),
        ("load", r#"{"source":"\ud800"}"#),
        ("frobnicate", "{}"),
        ("call", r#"{"program":"1","entry":"main"}"#),
        ("call", r#"{"program":-1,"entry":"main"}"#),
        ("call", r#"{"program":4294967296,"entry":"main"}"#),
        ("call", r#"{"program":999,"entry":"main"}"#),
        ("call", r#"{"program":1,"entry":"main","args":{}}"#),
        ("call", r#"{"program":1,"entry":"main","args":[{"t":"int","v":"x"}]}"#),
        ("call", r#"{"program":1,"entry":"main","args":[{"t":"float","v":"1"}]}"#),
        (
            "call",
            r#"{"program":1,"entry":"main","args":[{"t":"variant","family":"Door","tag":"x","fields":[]}]}"#,
        ),
        ("step", r#"{"execution":999}"#),
        ("step", r#"{"execution":1,"budget":true}"#),
        ("step", r#"{"execution":1,"budget":"18446744073709551616"}"#),
        ("complete", r#"{"execution":999,"token":"999:0","answer":{"t":"unit"}}"#),
        ("complete", r#"{"execution":1,"token":"1:0"}"#),
        ("cancel", r#"{"execution":1,"token":"nope"}"#),
        ("cancel", r#"{"execution":1,"token":1}"#),
        ("drop_program", "{}"),
        ("stats", "{}"),
    ] {
        r.ask(op, request);
    }
    // Float and List values (provisional: audit decisions P6, P9).
    let numeric = quote(
        "fn same(x: Float) -> Float { x }\n\
         fn scale(items: List<Float>, k: Float) -> List<Float> { List.map(items, fn(x) { x * k }) }\n\
         fn sum(items: List<Int>) -> Int {\n    mut t = 0\n    for n in items {\n        t = t + n\n    }\n    t\n}\n",
    );
    let p = number(&r.ok("load", &format!(r#"{{"source":{numeric}}}"#)), "program");
    for v in
        ["0", "-0", "0.1", "1e16", "123456.789", "-2.5e-7", "1e400", "NaN", "Infinity", "1.2.3"]
    {
        r.ask(
            "call",
            &format!(r#"{{"program":{p},"entry":"same","args":[{{"t":"float","v":"{v}"}}]}}"#),
        );
    }
    r.ask("call", &format!(r#"{{"program":{p},"entry":"same","args":[{}]}}"#, int(1)));
    let floats = r#"{"t":"list","items":[{"t":"float","v":"1.5"},{"t":"float","v":"-0.25"}]}"#;
    r.ask(
        "call",
        &format!(r#"{{"program":{p},"entry":"scale","args":[{floats},{{"t":"float","v":"2"}}]}}"#),
    );
    r.ask("call", &format!(r#"{{"program":{p},"entry":"scale","args":[{{"t":"list","items":[]}},{{"t":"float","v":"2"}}]}}"#));
    let ints = format!(
        r#"{{"t":"list","items":[{},{}]}}"#,
        int(1),
        r#"{"t":"int","v":"99999999999999999999"}"#
    );
    r.ask("call", &format!(r#"{{"program":{p},"entry":"sum","args":[{ints}]}}"#));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"sum","args":[{floats}]}}"#));
    r.ask(
        "call",
        &format!(
            r#"{{"program":{p},"entry":"sum","args":[{{"t":"tuple","items":[{},{}]}}]}}"#,
            int(1),
            int(2)
        ),
    );
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));

    let deep = format!(r#"{{"source":"x","args":{}{}}}"#, "[".repeat(5000), "]".repeat(5000));
    r.ask("load", &deep);

    // Load gates: a syntax error, a checker rejection, multi-line positions.
    for source in [
        "fn main( {",
        "fn main() -> Int { true }",
        "fn main() {\n    let x = 1\n    y\n}",
        "// \u{1F600} emoji before the error\nfn main() -> Int { \"s\" }",
        "effect E =\n    | Go -> Int\nfn main() { E.Go }",
    ] {
        let request = format!(r#"{{"source":{},"name":"gate.telos"}}"#, quote(source));
        if let Some(ok) = r.ask("load", &request).get("ok") {
            let program = number(ok, "program");
            r.ask("signature", &format!(r#"{{"program":{program},"entry":"main"}}"#));
            r.ask("drop_program", &format!(r#"{{"program":{program}}}"#));
        }
        r.ask("check", &request);
        r.ask("outline", &request);
    }
}

/// Records and tagged-union values (spec §2.3.2, §2.3.3): field names, the declaring
/// union of each constructor (spread-in ones too), `Option` and nesting, both as
/// arguments and as host answers; and what is refused.
fn records_and_unions(r: &mut Recorder) {
    let source = quote(
        "type Shape =\n    | Circle(Int)\n    | Square(Int)\n\
         type Mouse =\n    | Click(Int)\n\
         type Input =\n    | ..Mouse\n    | Quit\n\
         type User = { name: String, age: Int }\n\
         effect Ask =\n    | Pick(prompt: String) -> Shape\n    | Who -> User\n    | Maybe -> Int?\n\
         fn grow(s: Shape) -> Shape {\n    match s {\n        Circle(r) => Circle(r + 1)\n        Square(w) => Square(w + 1)\n    }\n}\n\
         fn echo(i: Input) -> Input { i }\n\
         fn rename(u: { name: String, age: Int }) -> User { { ..u, name: \"Grace\" } }\n\
         fn label(u: { name: String, ..R }) -> String { u.name }\n\
         fn nest(u: User) -> (Option<{ who: User, shapes: List<Shape> }>, Int??) {\n    (Some({ who: u, shapes: [Circle(1), Square(2)] }), Some(None))\n}\n\
         fn ask() -> (User, Shape, Int?) {\n    let s = Ask.Pick(\"shape?\")\n    let w = Ask.Who\n    (w, grow(s), Ask.Maybe)\n}\n",
    );
    let request = format!(r#"{{"source":{source}}}"#);
    r.ask("outline", &request);
    let p = number(&r.ok("load", &request), "program");
    let ada = format!(
        r#"{{"t":"record","fields":{{"name":{{"t":"string","v":"Ada"}},"age":{}}}}}"#,
        int(36)
    );
    let circle =
        format!(r#"{{"t":"variant","named":"Shape","tag":"Circle","fields":[{}]}}"#, int(2));
    for (entry, arg) in [
        ("grow", circle.clone()),
        (
            "echo",
            format!(r#"{{"t":"variant","named":"Mouse","tag":"Click","fields":[{}]}}"#, int(7)),
        ),
        ("echo", r#"{"t":"variant","named":"Input","tag":"Quit","fields":[]}"#.to_owned()),
        ("rename", ada.clone()),
        (
            "label",
            format!(
                r#"{{"t":"record","fields":{{"id":{},"name":{{"t":"string","v":"Bo"}}}}}}"#,
                int(1)
            ),
        ),
        ("label", r#"{"t":"record","fields":{}}"#.to_owned()),
        ("nest", ada.clone()),
        // Refused: no such union or constructor, a constructor of another union, arity,
        // missing and extra fields, a repeated field, malformed record fields.
        ("grow", r#"{"t":"variant","named":"Door","tag":"Open","fields":[]}"#.to_owned()),
        ("grow", r#"{"t":"variant","named":"Shape","tag":"Triangle","fields":[]}"#.to_owned()),
        (
            "echo",
            format!(r#"{{"t":"variant","named":"Input","tag":"Click","fields":[{}]}}"#, int(1)),
        ),
        ("grow", r#"{"t":"variant","named":"Shape","tag":"Circle","fields":[]}"#.to_owned()),
        ("rename", r#"{"t":"record","fields":{"name":{"t":"string","v":"Ada"}}}"#.to_owned()),
        (
            "rename",
            format!(
                r#"{{"t":"record","fields":{{"name":{{"t":"string","v":"A"}},"age":{},"id":{}}}}}"#,
                int(1),
                int(2)
            ),
        ),
        (
            "rename",
            format!(
                r#"{{"t":"record","fields":{{"name":{{"t":"string","v":"A"}},"name":{{"t":"string","v":"B"}},"age":{}}}}}"#,
                int(1)
            ),
        ),
        ("rename", r#"{"t":"record","fields":[]}"#.to_owned()),
        ("rename", r#"{"t":"record"}"#.to_owned()),
    ] {
        r.ask("call", &format!(r#"{{"program":{p},"entry":"{entry}","args":[{arg}]}}"#));
    }
    let e = number(
        &r.ok("start", &format!(r#"{{"program":{p},"entry":"ask","capabilities":["Ask"]}}"#)),
        "execution",
    );
    let token = text(&r.ok("step", &format!(r#"{{"execution":{e}}}"#)), "token");
    let triangle = r#"{"t":"variant","named":"Shape","tag":"Triangle","fields":[]}"#;
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{triangle}}}"#));
    let some_big = r#"{"t":"variant","family":"Option","tag":"Some","fields":[{"t":"int","v":"99999999999999999999"}]}"#;
    let square =
        format!(r#"{{"t":"variant","named":"Shape","tag":"Square","fields":[{}]}}"#, int(4));
    let answers = [square, ada, some_big.to_owned()];
    for (i, answer) in answers.iter().enumerate() {
        let token = if i == 0 {
            token.clone()
        } else {
            text(&r.ok("step", &format!(r#"{{"execution":{e}}}"#)), "token")
        };
        r.ok("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{answer}}}"#));
    }
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

/// Error sets, a capturing block around host requests, `return` and `break` from
/// recovery arms, `caused_by` and guards (spec §8.4, §8.5, §2.3.4), as
/// examples/run-recovery.js drives them; then the checker's rejections.
fn recovery(r: &mut Recorder) {
    let source = quote(&example("examples/recovery.telos"));
    let request = format!(r#"{{"source":{source},"name":"recovery.telos"}}"#);
    r.ask("outline", &request);
    r.ask("check", &request);
    let p = number(&r.ok("load", &request), "program");
    r.ask("call", &format!(r#"{{"program":{p},"entry":"io","args":[{{"t":"bool","v":true}}]}}"#));
    for (entry, arg, answers) in [
        ("lookup", 3, &[5, 7][..]),
        ("lookup", 3, &[0][..]),
        ("lookup", 30, &[0][..]),
        ("lookup", 3, &[1][..]),
        ("first_found", 5, &[0, 0, 9][..]),
        ("first_found", 5, &[0, 1][..]),
    ] {
        let e = number(
            &r.ok(
                "start",
                &format!(
                    r#"{{"program":{p},"entry":"{entry}","args":[{}],"capabilities":["Users"]}}"#,
                    int(arg)
                ),
            ),
            "execution",
        );
        for &answer in answers {
            let token = text(&r.ok("step", &format!(r#"{{"execution":{e}}}"#)), "token");
            r.ok(
                "complete",
                &format!(r#"{{"execution":{e},"token":"{token}","answer":{}}}"#, int(answer)),
            );
        }
        r.ask("step", &format!(r#"{{"execution":{e}}}"#));
        r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    }
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
    for bad in [
        "error A\nerror S = A\nfn f() -> Result<Int, S> {\n    S\n}",
        "error A\nerror S = A | ..S",
        "fn f(n: Int) -> Int {\n    match n {\n        x ?> x > 0 => 1\n    }\n}",
        "error A\nerror B\nfn f() -> Result<Int, A> { A }\nfn g() -> Int {\n    match f() {\n        Ok(n) => n\n        Err(B) => 1\n    }\n}",
        "effect E =\n    | Op\nimpl h() for E {\n    Op ?> true => ()\n}",
    ] {
        let request = format!(r#"{{"source":{}}}"#, quote(bad));
        r.ask("outline", &request);
        r.ask("load", &request);
    }
}

/// `limits.maxListItems` bounds `List.filled`: at the limit the list is built, over
/// it the run ends with `list-limit` at the call's `(`.
fn list_limit(r: &mut Recorder) {
    let source = quote("fn row(n: Int) -> List<Int> { List.filled(n, 0) }\n");
    let p = number(&r.ok("load", &format!(r#"{{"source":{source}}}"#)), "program");
    for n in [2, 3] {
        let start = format!(
            r#"{{"program":{p},"entry":"row","args":[{}],"limits":{{"maxListItems":2}}}}"#,
            int(n)
        );
        let e = number(&r.ok("start", &start), "execution");
        r.ask("step", &format!(r#"{{"execution":{e}}}"#));
        r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    }
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

/// A `Range` (spec §2.3.7) crosses as `{"t":"range","first":..,"last":..}` both
/// ways: a result, an argument, a request's argument and an answer, exact past
/// 64 bits; a wrongly typed or malformed range is refused and the run continues.
fn ranges(r: &mut Recorder) {
    let source = quote(
        "effect Pick =\n    | Span(around: Range) -> Range\n\
         fn span(a: Int, b: Int) -> Range { a..b }\n\
         fn total(r: Range) -> Int {\n    mut t = 0\n    for n in r {\n        t = t + n\n    }\n    t\n}\n\
         fn asked() -> (Range, Int) requires Pick {\n    let r = Pick.Span(-1..1)\n    (r, total(r))\n}\n",
    );
    let p = number(&r.ok("load", &format!(r#"{{"source":{source}}}"#)), "program");
    let range =
        |first: &str, last: &str| format!(r#"{{"t":"range","first":"{first}","last":"{last}"}}"#);
    r.ask("call", &format!(r#"{{"program":{p},"entry":"span","args":[{},{}]}}"#, int(-5), int(3)));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"span","args":[{},{}]}}"#, int(3), int(1)));
    let big = "123456789012345678901234567890";
    for arg in [range("1", "100"), range("1", "0"), range(&format!("-{big}"), &format!("-{big}"))] {
        r.ask("call", &format!(r#"{{"program":{p},"entry":"total","args":[{arg}]}}"#));
    }
    for bad in [
        int(1),
        r#"{"t":"list","items":[]}"#.to_owned(),
        r#"{"t":"range","first":"1"}"#.to_owned(),
        r#"{"t":"range","first":1,"last":"3"}"#.to_owned(),
        r#"{"t":"range","first":"1","last":"x"}"#.to_owned(),
    ] {
        r.ask("call", &format!(r#"{{"program":{p},"entry":"total","args":[{bad}]}}"#));
    }
    let e = number(
        &r.ok("start", &format!(r#"{{"program":{p},"entry":"asked","capabilities":["Pick"]}}"#)),
        "execution",
    );
    let s = r.ok("step", &format!(r#"{{"execution":{e}}}"#));
    let token = text(&s, "token");
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{}}}"#, int(5)));
    r.ask(
        "complete",
        &format!(r#"{{"execution":{e},"token":"{token}","answer":{}}}"#, range("-2", "5")),
    );
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

/// Traversal views (spec §2.3.8): `Range.by`, `reversed` and `String.scalars`
/// iterate the same through the protocol, scalars are Unicode scalar values (not
/// bytes or grapheme clusters), a view result crosses as its opaque rendering, a
/// step under 1 is a defect at the call, and a request suspends a scalar loop.
fn views(r: &mut Recorder) {
    let source = quote(
        "effect Pick =\n    | Each(ch: String) -> Int\n\
         fn walk(r: Range, step: Int) -> String {\n    mut out = \"\"\n    for n in Range.by(r, step) {\n        out = \"{out}{n},\"\n    }\n    for n in reversed(Range.by(r, step)) {\n        out = \"{out}{n};\"\n    }\n    out\n}\n\
         fn scalars(text: String) -> (String, Int) {\n    mut out = \"\"\n    mut n = 0\n    for ch in String.scalars(text) {\n        out = \"{out}[{ch}]\"\n        n = n + 1\n    }\n    (out, n + List.length([n]) - 1)\n}\n\
         fn view() -> Stepped { Range.by(1..8, 2) }\n\
         fn asked(text: String) -> Int requires Pick {\n    mut t = 0\n    for ch in String.scalars(text) {\n        t = t + Pick.Each(ch)\n    }\n    t\n}\n",
    );
    let p = number(&r.ok("load", &format!(r#"{{"source":{source}}}"#)), "program");
    let range =
        |first: &str, last: &str| format!(r#"{{"t":"range","first":"{first}","last":"{last}"}}"#);
    let big = "123456789012345678901234567890";
    for (arg, step) in [
        (range("1", "8"), int(2)),
        (range("8", "1"), int(2)),
        (range(&format!("-{big}"), &format!("-{big}")), int(3)),
        (range("1", "3"), int(0)),
        (range("1", "3"), int(-1)),
    ] {
        r.ask("call", &format!(r#"{{"program":{p},"entry":"walk","args":[{arg},{step}]}}"#));
    }
    for t in ["", "abc", "h\u{e9}\u{20ac}\u{1F600}", "e\u{301}"] {
        let arg = format!(r#"{{"t":"string","v":{}}}"#, quote(t));
        r.ask("call", &format!(r#"{{"program":{p},"entry":"scalars","args":[{arg}]}}"#));
    }
    r.ask("call", &format!(r#"{{"program":{p},"entry":"view","args":[]}}"#));
    let arg = format!(r#"{{"t":"string","v":{}}}"#, quote("\u{e9}\u{1F600}"));
    let e = number(
        &r.ok(
            "start",
            &format!(r#"{{"program":{p},"entry":"asked","args":[{arg}],"capabilities":["Pick"]}}"#),
        ),
        "execution",
    );
    for answer in [1, 2] {
        let s = r.ok("step", &format!(r#"{{"execution":{e}}}"#));
        let token = text(&s, "token");
        r.ask(
            "complete",
            &format!(r#"{{"execution":{e},"token":"{token}","answer":{}}}"#, int(answer)),
        );
    }
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

fn transcript() -> String {
    let mut r = Recorder { session: Session::new(), lines: String::new() };
    approval(&mut r);
    atm(&mut r);
    checkers(&mut r);
    values_limits_and_malformed_input(&mut r);
    corpus(&mut r);
    records_and_unions(&mut r);
    recovery(&mut r);
    abandonment(&mut r);
    tasks(&mut r);
    list_limit(&mut r);
    modules(&mut r);
    ranges(&mut r);
    views(&mut r);
    let stats = r.ok("stats", "{}");
    assert_eq!((number(&stats, "programs"), number(&stats, "executions")), (0, 0), "leak");
    assert_eq!(number(&stats, "graphs"), 0, "graph leak");
    r.lines
}

/// Abandon (a lost worker, §10.4): no cleanup runs and the run is over; dropping
/// a run that has not ended abandons it and says so. Last, so the handles the
/// earlier exchanges record do not move.
fn abandonment(r: &mut Recorder) {
    let source = quote(&example("examples/approval.telos"));
    let p = number(&r.ok("load", &format!(r#"{{"source":{source}}}"#)), "program");
    let start = format!(
        r#"{{"program":{p},"entry":"ticket_review","args":[{{"t":"string","v":"x"}}],"capabilities":["Approval"]}}"#
    );
    let a = number(&r.ok("start", &start), "execution");
    r.ask("step", &format!(r#"{{"execution":{a}}}"#));
    r.ask("abandon", &format!(r#"{{"execution":{a}}}"#));
    r.ask("abandon", &format!(r#"{{"execution":{a}}}"#));
    r.ask("step", &format!(r#"{{"execution":{a}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{a}}}"#));
    let b = number(&r.ok("start", &start), "execution");
    r.ask("step", &format!(r#"{{"execution":{b}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{b}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

/// Tasks and selective waiting (§9, §9.5; provisional host protocol): several
/// outstanding requests with task paths, answered out of order; a `Wait` winner,
/// a late answer refused; alternatives delivered together; a failing sibling's
/// withdrawals and cleanup; a cancellation that runs every task's release. After
/// abandonment, so earlier handles do not move.
fn tasks(r: &mut Recorder) {
    let unit = r#"{"t":"unit"}"#;
    let start = |r: &mut Recorder, source: &str, cap: &str| {
        let p = number(&r.ok("load", &format!(r#"{{"source":{}}}"#, quote(source))), "program");
        let e = number(
            &r.ok(
                "start",
                &format!(r#"{{"program":{p},"entry":"main","capabilities":["{cap}"]}}"#),
            ),
            "execution",
        );
        (p, e)
    };
    let finish = |r: &mut Recorder, p: u64, e: u64| {
        r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
        r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
    };
    // Scheduling order: both children wait at once; answer b, then a.
    let (p, e) = start(
        r,
        &example("conformance/extensions/pending/concurrency/scheduling-order.telos"),
        "Log",
    );
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("outstanding", &format!(r#"{{"execution":{e}}}"#));
    r.ask("pending", &format!(r#"{{"execution":{e}}}"#));
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{e}:1","answer":{unit}}}"#));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("outstanding", &format!(r#"{{"execution":{e}}}"#));
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{e}:0","answer":{unit}}}"#));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{e}:0","answer":{unit}}}"#));
    finish(r, p, e);
    // Selective waiting: the timer wins; the receive is withdrawn and refused late.
    let select = example("conformance/extensions/pending/concurrency/selective-waiting.telos");
    let (p, e) = start(r, &select, "Wait");
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("outstanding", &format!(r#"{{"execution":{e}}}"#));
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{e}:1","answer":{unit}}}"#));
    r.ask(
        "complete",
        &format!(r#"{{"execution":{e},"token":"{e}:0","answer":{{"t":"string","v":"hi"}}}}"#),
    );
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    finish(r, p, e);
    // A tie: both alternatives ready together, the timer listed first; the receive
    // still wins (depth-first list order). A refused batch first changes nothing.
    let (p, e) = start(r, &select, "Wait");
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    let batch = |answer: &str| {
        format!(
            r#"{{"execution":{e},"answers":[{{"token":"{e}:1","answer":{unit}}},{{"token":"{e}:0","answer":{answer}}}]}}"#
        )
    };
    r.ask("complete_together", &batch(unit));
    r.ask("complete_together", &format!(r#"{{"execution":{e},"answers":{{}}}}"#));
    r.ask("complete_together", &batch(r#"{"t":"string","v":"hi"}"#));
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{e}:1","answer":{unit}}}"#));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    finish(r, p, e);
    // Fail fast: a's Boom withdraws b's request; the scope returns Err(Boom).
    let (p, e) =
        start(r, &example("conformance/extensions/pending/concurrency/fail-fast.telos"), "Log");
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{e}:0","answer":{unit}}}"#));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    finish(r, p, e);
    // Cancel at the root's request: the child's is withdrawn, both releases ask.
    let cleanup = r#"
effect Log =
    | Ev(label: String) -> Unit

fn main() requires Log {
    Task.scope(fn {
        let a = Task.Fork(fn {
            bracket(fn { 0 }, fn(_) { Log.Ev("a released") }, fn(_) { Log.Ev("a") })
        })
        bracket(fn { 0 }, fn(_) { Log.Ev("root released") }, fn(_) { Log.Ev("root") })
        a.Join
    })
}
"#;
    let (p, e) = start(r, cleanup, "Log");
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("outstanding", &format!(r#"{{"execution":{e}}}"#));
    r.ask("cancel", &format!(r#"{{"execution":{e},"token":"{e}:0"}}"#));
    for _ in 0..4 {
        let step = r.ok("step", &format!(r#"{{"execution":{e}}}"#));
        if text(&step, "status") != "suspended" {
            break;
        }
        let token = text(&step, "token");
        r.ask("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{unit}}}"#));
    }
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{e}:1","answer":{unit}}}"#));
    finish(r, p, e);
}

#[test]
fn native_transcript_is_current() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let actual = transcript();
    if std::env::var_os("TELOS_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
        std::fs::write(&path, &actual).expect("write fixture");
        return;
    }
    let recorded = std::fs::read_to_string(&path).unwrap_or_default();
    if recorded != actual {
        let line = recorded.lines().zip(actual.lines()).position(|(a, b)| a != b);
        panic!(
            "{FIXTURE} is stale (first difference at line {}); re-record with \
             mise run wasm:bless",
            line.map_or_else(|| "end".to_owned(), |l| (l + 1).to_string()),
        );
    }
}

/// A module host in the test: `resolve(importer, specifier)` is a canonical id or a
/// refusal answer; `load(id)` is `(origin, text)` or a refusal.
type Resolver<'a> = &'a dyn Fn(Option<&str>, &str) -> Result<String, (&'static str, String)>;
type Reader<'a> = &'a dyn Fn(&str) -> Result<(String, String), (&'static str, String)>;

/// Answer every request of graph `g` until none is outstanding, one batch per round
/// (newest first, to show that order does not matter); the `graph_link` answer.
fn drive_graph(r: &mut Recorder, begun: &Json, resolve: Resolver<'_>, load: Reader<'_>) -> Json {
    let g = number(begun, "graph");
    let mut pending = begun.get("pending").cloned();
    while let Some(Json::Array(requests)) = pending.as_ref()
        && !requests.is_empty()
    {
        let answers: Vec<String> = requests
            .iter()
            .rev()
            .map(|request| {
                let ticket = number(request, "ticket");
                let answer = if text(request, "kind") == "resolve" {
                    let importer = match request.get("importer") {
                        Some(Json::String(s)) => Some(s.as_str()),
                        _ => None,
                    };
                    resolve(importer, &text(request, "specifier"))
                        .map(|id| format!(r#""module":{}"#, quote(&id)))
                } else {
                    load(&text(request, "module")).map(|(origin, source)| {
                        format!(r#""origin":{},"text":{}"#, quote(&origin), quote(&source))
                    })
                };
                let answer =
                    answer.unwrap_or_else(|(how, reason)| format!(r#""{how}":{}"#, quote(&reason)));
                format!(r#"{{"ticket":{ticket},{answer}}}"#)
            })
            .collect();
        let request = format!(r#"{{"graph":{g},"answers":[{}]}}"#, answers.join(","));
        pending = r.ok("graph_answer", &request).get("pending").cloned();
    }
    r.ask("graph_link", &format!(r#"{{"graph":{g}}}"#))
}

/// Files under `examples/modules/<dir>`: a specifier is root-relative, so it is its
/// own id (as the CLI host does).
fn example_files(
    dir: &'static str,
) -> impl Fn(&str) -> Result<(String, String), (&'static str, String)> {
    move |id| {
        let origin = format!("{dir}/{id}.telos");
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules").join(&origin);
        std::fs::read_to_string(path).map(|t| (origin, t)).map_err(|e| ("failed", e.to_string()))
    }
}

fn root_relative(_: Option<&str>, specifier: &str) -> Result<String, (&'static str, String)> {
    Ok(specifier.to_owned())
}

/// Module graphs (spec §11.5): the host resolves and loads, the module links,
/// checks and runs the program; failures are located in their own module.
fn modules(r: &mut Recorder) {
    // The spec's counter example, and the shapes example with its facade.
    for (dir, expected) in [("counter", "(10, 11)"), ("shapes", "")] {
        let begun = r.ok("graph_begin", r#"{"entry":"main"}"#);
        let linked = drive_graph(r, &begun, &root_relative, &example_files(dir));
        let p = number(linked.get("ok").expect("linked"), "program");
        let value = r.ok("call", &format!(r#"{{"program":{p},"entry":"main"}}"#));
        if dir == "shapes" {
            // Declarations named by module, the opaque type without constructors.
            r.ask("contract", &format!(r#"{{"program":{p}}}"#));
        }
        if !expected.is_empty() {
            assert!(format!("{value:?}").contains("\"10\""), "{value:?}");
        }
        r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
    }

    // Importer contexts: `helper` means a different module in each importer's
    // directory; two spellings of one id are one module.
    let files = |id: &str| -> Result<(String, String), (&'static str, String)> {
        let text = match id {
            "main" => {
                "import a/entry\nimport b/entry as other\nimport b/helper as same\nfn main() { (entry.go(), other.go(), same.tag()) }\n"
            }
            "a/entry" | "b/entry" => "import helper\npub fn go() { helper.tag() }\n",
            "a/helper" => "pub fn tag() { \"a\" }\n",
            "b/helper" => "pub fn tag() { \"b\" }\n",
            _ => return Err(("failed", format!("no module {id}"))),
        };
        Ok((format!("mem:{id}"), text.to_owned()))
    };
    let relative =
        |importer: Option<&str>, specifier: &str| -> Result<String, (&'static str, String)> {
            let dir = importer.and_then(|i| i.rsplit_once('/')).map(|(d, _)| d);
            Ok(match dir {
                Some(dir) if !specifier.contains('/') => format!("{dir}/{specifier}"),
                _ => specifier.to_owned(),
            })
        };
    let begun = r.ok("graph_begin", r#"{"entry":"main"}"#);
    let linked = drive_graph(r, &begun, &relative, &files);
    let p = number(linked.get("ok").expect("linked"), "program");
    r.ok("call", &format!(r#"{{"program":{p},"entry":"main"}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));

    // Refusals at the import that needed the module: denied, not found, unreadable.
    let refusing = |id: &str| -> Result<(String, String), (&'static str, String)> {
        match id {
            "main" => Ok((
                "app/main.telos".to_owned(),
                "import secrets\nimport missing\nimport broken\nfn main() { 1 }\n".to_owned(),
            )),
            _ => Err(("failed", "permission denied (os error 13)".to_owned())),
        }
    };
    let gate = |_: Option<&str>, specifier: &str| -> Result<String, (&'static str, String)> {
        match specifier {
            "secrets" => Err(("denied", "secrets is outside this sandbox".to_owned())),
            "missing" => Err(("failed", "not found".to_owned())),
            other => Ok(other.to_owned()),
        }
    };
    let begun = r.ok("graph_begin", r#"{"entry":"main"}"#);
    drive_graph(r, &begun, &gate, &refusing);

    // Syntax, name, checker and runtime errors in an imported module are located in it.
    for lib in [
        "pub fn f( { 1 }\n",
        "pub fn f() -> Int { g() }\n",
        "pub fn f() -> Int {\n    \"text\"\n}\n",
        "fn hidden() -> Int { 1 }\npub fn f() -> Int { 1 }\n",
        "pub fn f() -> Int {\n    let zero = 0\n    10 / zero\n}\n",
    ] {
        let main = if lib.contains("hidden") {
            "import util/lib\nfn main() { lib.hidden() }\n"
        } else {
            "import util/lib\nfn main() { lib.f() }\n"
        };
        let files = move |id: &str| -> Result<(String, String), (&'static str, String)> {
            Ok((format!("src/{id}.telos"), if id == "main" { main } else { lib }.to_owned()))
        };
        let begun = r.ok("graph_begin", r#"{"entry":"main"}"#);
        let linked = drive_graph(r, &begun, &root_relative, &files);
        if let Some(ok) = linked.get("ok") {
            let p = number(ok, "program");
            r.ask("call", &format!(r#"{{"program":{p},"entry":"main"}}"#));
            r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
        }
    }

    // The host contract: answers must fit the outstanding requests, all or none.
    let begun = r.ok("graph_begin", r#"{"entry":"main","maxModules":2}"#);
    let g = number(&begun, "graph");
    for answers in [
        r#"[{"ticket":7,"module":"main"}]"#,
        r#"[{"ticket":0,"origin":"x","text":""}]"#,
        r#"[{"ticket":0,"module":"main"},{"ticket":0,"module":"main"}]"#,
        r#"[{"ticket":0,"module":""}]"#,
        r#"[{"ticket":0}]"#,
        r#"[{"ticket":0,"module":"main","failed":"x"}]"#,
        r#"{}"#,
    ] {
        r.ask("graph_answer", &format!(r#"{{"graph":{g},"answers":{answers}}}"#));
    }
    r.ask(
        "graph_answer",
        &format!(r#"{{"graph":{g},"answers":[{{"ticket":0,"module":"main"}}]}}"#),
    );
    r.ask(
        "graph_answer",
        &format!(r#"{{"graph":{g},"answers":[{{"ticket":1,"origin":"main.telos","text":"import a\nimport b\nfn main() {{ 1 }}"}}]}}"#),
    );
    r.ask(
        "graph_answer",
        &format!(
            r#"{{"graph":{g},"answers":[{{"ticket":2,"module":"a"}},{{"ticket":3,"module":"b"}}]}}"#
        ),
    );
    // One module too many for `maxModules`: reported at the import.
    r.ask(
        "graph_answer",
        &format!(r#"{{"graph":{g},"answers":[{{"ticket":4,"origin":"a.telos","text":"pub fn f() {{ 1 }}"}}]}}"#),
    );
    r.ask("graph_link", &format!(r#"{{"graph":{g}}}"#));
    r.ask("graph_link", &format!(r#"{{"graph":{g}}}"#));
    // Cancellation: a host that gives up drops the graph; linking one with requests
    // still open reports it incomplete (and consumes it).
    let g = number(&r.ok("graph_begin", r#"{"entry":"main"}"#), "graph");
    r.ask("graph_drop", &format!(r#"{{"graph":{g}}}"#));
    r.ask("graph_drop", &format!(r#"{{"graph":{g}}}"#));
    let g = number(&r.ok("graph_begin", r#"{"entry":"main"}"#), "graph");
    r.ask("graph_link", &format!(r#"{{"graph":{g}}}"#));
    r.ask("graph_begin", r#"{"entry":1}"#);
    r.ask("graph_begin", r#"{"entry":"main","maxModules":-1}"#);
}
