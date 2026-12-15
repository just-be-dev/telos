//! The protocol transcript: every request a set of host scenarios sends, with the
//! response the native build gives, in `tests/fixtures/protocol.jsonl`.
//!
//! `test/wasm.test.ts` replays each request against the Wasm build and requires the
//! same bytes back, so the module and the native crates are checked to agree on the
//! whole corpus, the examples (approval, ATM, a checkers game driven by a host), the
//! load gates, the step budget, one-shot tokens, cancellation, limits and malformed
//! input. After a deliberate change, re-record with
//! `TELOS_BLESS=1 cargo test -p telos-wasm --test protocol`.
//!
//! One line per exchange: `{"op":...,"request":"<JSON text>","response":"<JSON text>"}`.
//! Requests are text, so malformed ones are recorded byte for byte (as long as they
//! are UTF-8; the non-UTF-8 case is a test of its own on both sides).

use std::fmt::Write as _;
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

fn as_int(value: &Json) -> i64 {
    match value.get("v") {
        Some(Json::String(s)) => s.parse().expect("small int"),
        _ => panic!("not an int: {value:?}"),
    }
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

/// A checkers game: the host keeps the board and types the moves, as
/// examples/checkers/checkers.js does.
fn checkers(r: &mut Recorder) {
    let source = quote(&example("examples/checkers/checkers.telos"));
    let p = number(
        &r.ok("load", &format!(r#"{{"source":{source},"name":"checkers.telos"}}"#)),
        "program",
    );
    let e = number(
        &r.ok(
            "start",
            &format!(
                r#"{{"program":{p},"entry":"play","capabilities":["Board","Screen","Input"]}}"#
            ),
        ),
        "execution",
    );
    // Help, an unreadable line, an illegal move, then f6-e5, c3-d4 and Black's
    // jump e5xc3; then quit.
    let lines = ["?", "zz", "a1-b2", "f6-e5", "c3-d4", "e5-c3", "q"];
    let mut next = lines.iter();
    let mut board = [[0_i64; 9]; 9];
    let mut last = [0_i64; 4];
    let mut said = String::new();
    loop {
        let step = r.ok("step", &format!(r#"{{"execution":{e},"budget":100000}}"#));
        match text(&step, "status").as_str() {
            "paused" => continue,
            "done" => break,
            _ => {}
        }
        let token = text(&step, "token");
        let request = step.get("request").expect("request");
        let op = format!("{}.{}", text(request, "effect"), text(request, "op"));
        let args = match request.get("args") {
            Some(Json::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let unit = r#"{"t":"unit"}"#.to_owned();
        let answer = match op.as_str() {
            "Board.At" => int(board[as_int(&args[0]) as usize][as_int(&args[1]) as usize]),
            "Board.Put" => {
                board[as_int(&args[0]) as usize][as_int(&args[1]) as usize] = as_int(&args[2]);
                unit
            }
            "Screen.Show" => unit,
            "Screen.Say" => {
                let _ = writeln!(said, "{}", text(&args[0], "v"));
                unit
            }
            "Input.Read" => {
                let line = next.next().copied().unwrap_or("q");
                let square = |s: &[u8]| [i64::from(s[1] - b'0'), i64::from(s[0] - b'a' + 1)];
                let command = match line {
                    "q" => 1,
                    "?" => 2,
                    l if l.len() == 5 && l.as_bytes()[2] == b'-' => {
                        let b = l.as_bytes();
                        let [fr, fc] = square(&b[0..2]);
                        let [tr, tc] = square(&b[3..5]);
                        last = [fr, fc, tr, tc];
                        0
                    }
                    _ => 3,
                };
                int(command)
            }
            "Input.FromRow" => int(last[0]),
            "Input.FromCol" => int(last[1]),
            "Input.ToRow" => int(last[2]),
            "Input.ToCol" => int(last[3]),
            other => panic!("unexpected request {other}"),
        };
        r.ok("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{answer}}}"#));
    }
    assert!(said.contains("You have no piece on that square."), "the game said: {said}");
    // The jump happened: Black sits on c3, d4 was captured, e5 is empty.
    assert_eq!((board[3][3], board[4][4], board[5][5]), (1, 0, 0));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

fn values_limits_and_malformed_input(r: &mut Recorder) {
    let source = quote(
        "error Oops\n\
         fn double(n: Int) -> Int { n * 2 }\n\
         fn echo(s: String) -> String { s }\n\
         fn deep(n: Int) -> Int { if n == 0 { 0 } else { 1 + deep(n - 1) } }\n\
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

/// Error sets, block `catch` around host requests, `return` and `break` from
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
        "fn f(n: Int) -> Int {\n    match n {\n        x if x > 0 => 1\n    }\n}",
        "error A\nerror B\nfn f() -> Result<Int, A> { A }\nfn g() -> Int {\n    (f()) catch {\n        B => 1\n    }\n}",
        "effect E =\n    | Op\nimpl h() for E {\n    Op if true => ()\n}",
    ] {
        let request = format!(r#"{{"source":{}}}"#, quote(bad));
        r.ask("outline", &request);
        r.ask("load", &request);
    }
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
    let stats = r.ok("stats", "{}");
    assert_eq!((number(&stats, "programs"), number(&stats, "executions")), (0, 0), "leak");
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
    Task.scope(fn() {
        let a = Task.Fork(fn() {
            bracket(fn() { 0 }, fn(_) { Log.Ev("a released") }, fn(_) { Log.Ev("a") })
        })
        bracket(fn() { 0 }, fn(_) { Log.Ev("root released") }, fn(_) { Log.Ev("root") })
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
             TELOS_BLESS=1 cargo test -p telos-wasm --test protocol",
            line.map_or_else(|| "end".to_owned(), |l| (l + 1).to_string()),
        );
    }
}
