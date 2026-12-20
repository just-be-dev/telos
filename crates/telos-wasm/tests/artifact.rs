//! Trusted artifacts in the session: `load_artifact` and everything that runs a
//! program after it, in both builds of the module (this test has no
//! `required-features`, so `cargo test -p telos-wasm --no-default-features` runs it
//! against the runtime-only build).
//!
//! 1. The runtime-only transcript: a script of artifact loads, calls, host effects,
//!    grants, limits and refused artifacts, recorded in
//!    `tests/fixtures/artifact.jsonl`. `test/wasm-runtime.test.ts` replays it against
//!    the runtime-only Wasm module byte for byte (native Rust vs Wasm parity).
//! 2. With the `compiler` feature: the same script run on programs loaded from
//!    source gives the same answers (source vs artifact parity); a failure has the
//!    same kind, reason and code, and differs only in where it is located (an
//!    artifact has no source text).

use std::path::Path;

use telos_core::Source;
use telos_ir::artifact::{self, DEFAULT_MAX_DEPTH, Limits};
use telos_ir::ast::{Decl, Expr, ExprKind, StmtKind};
use telos_wasm::Session;
use telos_wasm::json::{self, Json};

const FIXTURE: &str = "tests/fixtures/artifact.jsonl";

/// How the script loads its programs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Artifact,
    #[cfg_attr(not(feature = "compiler"), allow(dead_code))]
    Source,
}

/// One exchange: the operation, its request (for `load_artifact`, the artifact's
/// bytes in hex) and the response.
struct Exchange {
    op: String,
    request: String,
    response: String,
}

struct Recorder {
    session: Session,
    mode: Mode,
    exchanges: Vec<Exchange>,
}

impl Recorder {
    fn new(mode: Mode) -> Self {
        Self { session: Session::new(), mode, exchanges: Vec::new() }
    }

    fn send(&mut self, op: &str, request: &[u8], shown: String) -> Json {
        let response = self.session.handle(op, request);
        self.exchanges.push(Exchange {
            op: op.to_owned(),
            request: shown,
            response: response.clone(),
        });
        json::parse(&response).expect("responses are JSON")
    }

    fn ask(&mut self, op: &str, request: &str) -> Json {
        self.send(op, request.as_bytes(), request.to_owned())
    }

    fn ok(&mut self, op: &str, request: &str) -> Json {
        let response = self.ask(op, request);
        response.get("ok").cloned().unwrap_or_else(|| panic!("{op} {request}: {response:?}"))
    }

    fn artifact(&mut self, bytes: &[u8]) -> Json {
        self.send("load_artifact", bytes, hex(bytes))
    }

    /// Load `text` as this recorder's mode does: its artifact, or (with the compile
    /// side) its source. The program handle.
    fn program(&mut self, name: &str, text: &str) -> u64 {
        let loaded = match self.mode {
            Mode::Artifact => self.artifact(&compile(name, text)),
            Mode::Source => {
                let mut quoted = String::new();
                json::write_string(&mut quoted, text);
                self.ask("load", &format!(r#"{{"source":{quoted},"name":"{name}"}}"#))
            }
        };
        let ok = loaded.get("ok").unwrap_or_else(|| panic!("{name}: {loaded:?}"));
        number(ok, "program")
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn compile(name: &str, text: &str) -> Vec<u8> {
    let source = Source::new(name, text).expect("source");
    telos::compile(&source).unwrap_or_else(|e| panic!("{name}: {e:?}")).into_artifact()
}

fn example(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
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

fn int(n: i64) -> String {
    format!(r#"{{"t":"int","v":"{n}"}}"#)
}

/// The approval example: an eager entry, a host effect answered, refused and
/// cancelled, one-shot tokens, and the grant checks.
fn approval(r: &mut Recorder) {
    let p = r.program("approval.telos", &example("examples/approval.telos"));
    r.ask("signature", &format!(r#"{{"program":{p},"entry":"main"}}"#));
    r.ask("signature", &format!(r#"{{"program":{p},"entry":"ticket_review"}}"#));
    r.ask("signature", &format!(r#"{{"program":{p},"entry":"missing"}}"#));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"main"}}"#));
    // Grants: an entry that needs a capability the host did not grant is refused by
    // `call` and by `start`; granting an effect the program does not declare too.
    r.ask(
        "call",
        &format!(r#"{{"program":{p},"entry":"ticket_review","args":[{{"t":"string","v":"x"}}]}}"#),
    );
    let review = |caps: &str| {
        format!(
            r#"{{"program":{p},"entry":"ticket_review","args":[{{"t":"string","v":"ship it"}}],"capabilities":{caps}}}"#
        )
    };
    r.ask("start", &review("[]"));
    r.ask("start", &review(r#"["Counter"]"#));
    r.ask("start", &review(r#"["Approval","Nope"]"#));
    // Answered: an ill-typed answer is refused, the right one is taken once.
    let e = number(&r.ok("start", &review(r#"["Approval"]"#)), "execution");
    let step = r.ok("step", &format!(r#"{{"execution":{e}}}"#));
    let token = text(&step, "token");
    r.ask("pending", &format!(r#"{{"execution":{e}}}"#));
    r.ask("outstanding", &format!(r#"{{"execution":{e}}}"#));
    r.ask("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{}}}"#, int(1)));
    r.ask(
        "complete",
        &format!(r#"{{"execution":{e},"token":"{token}","answer":{{"t":"bool","v":true}}}}"#),
    );
    r.ask(
        "complete",
        &format!(r#"{{"execution":{e},"token":"{token}","answer":{{"t":"bool","v":true}}}}"#),
    );
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    // Cancelled while suspended.
    let e = number(&r.ok("start", &review(r#"["Approval"]"#)), "execution");
    let token = text(&r.ok("step", &format!(r#"{{"execution":{e}}}"#)), "token");
    r.ask("cancel", &format!(r#"{{"execution":{e},"token":"{token}"}}"#));
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    // Dropped while suspended: abandoned.
    let e = number(&r.ok("start", &review(r#"["Approval"]"#)), "execution");
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"main"}}"#));
}

/// The ATM example: a host effect whose answers are `Result` variants.
fn atm(r: &mut Recorder) {
    let p = r.program("atm.telos", &example("examples/atm.telos"));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"offline"}}"#));
    let e = number(
        &r.ok("start", &format!(r#"{{"program":{p},"entry":"main","capabilities":["Bank"]}}"#)),
        "execution",
    );
    let ok = |inner: &str| {
        format!(r#"{{"t":"variant","family":"Result","tag":"Ok","fields":[{inner}]}}"#)
    };
    for answer in [ok(&int(100)), ok(r#"{"t":"unit"}"#), ok(&int(60))] {
        let step = r.ok("step", &format!(r#"{{"execution":{e}}}"#));
        if text(&step, "status") != "suspended" {
            break;
        }
        let token = text(&step, "token");
        r.ask("complete", &format!(r#"{{"execution":{e},"token":"{token}","answer":{answer}}}"#));
    }
    r.ask("step", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

/// Values in and out, run-time failures and the execution limits.
fn values_and_limits(r: &mut Recorder) {
    let p = r.program(
        "values.telos",
        "fn double(n: Int) -> Int { n * 2 }\n\
         fn deep(n: Int) -> Int { if n == 0 { 0 } else { 1 + deep(n - 1) } }\n\
         fn divide(a: Int, b: Int) -> Int { a / b }\n\
         fn filled(n: Int) -> Int { List.length(List.filled(n, 0)) }\n\
         fn shapes() -> (List<Float>, Option<String>, Range) { ([1.5, -0.0], Some(\"x\"), 1..3) }\n",
    );
    r.ask("call", &format!(r#"{{"program":{p},"entry":"double","args":[{}]}}"#, int(21)));
    r.ask(
        "call",
        &format!(r#"{{"program":{p},"entry":"double","args":[{{"t":"string","v":"no"}}]}}"#),
    );
    r.ask("call", &format!(r#"{{"program":{p},"entry":"double","args":[]}}"#));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"divide","args":[{},{}]}}"#, int(1), int(0)));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"shapes"}}"#));
    r.ask("call", &format!(r#"{{"program":{p},"entry":"deep","args":[{}]}}"#, int(500)));
    for (entry, n, limits) in [
        ("deep", 500, r#"{"maxFrames":50}"#),
        ("filled", 100, r#"{"maxListItems":10}"#),
        ("double", 1, r#"{"nope":1}"#),
    ] {
        let started = r.ask(
            "start",
            &format!(
                r#"{{"program":{p},"entry":"{entry}","args":[{}],"limits":{limits}}}"#,
                int(n)
            ),
        );
        if let Some(ok) = started.get("ok") {
            let e = number(ok, "execution");
            r.ask("step", &format!(r#"{{"execution":{e}}}"#));
            r.ask("drop_execution", &format!(r#"{{"execution":{e}}}"#));
        }
    }
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
}

/// Run `f` on a thread with a stack for the deepest artifact in an unoptimized
/// build: decoding, running and dropping its ~1000 nested nodes takes between 8 and
/// 16 MiB of stack in a debug build, but under 768 KiB optimized (natively, and the
/// Wasm module's 1 MiB stack runs it: `test/wasm-runtime.test.ts`).
fn deep_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .expect("thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// The deepest expression the decoder takes: `fn deep() -> Int` whose body is
/// `- - - ... 1`, as many negations as [`DEFAULT_MAX_DEPTH`] allows, which no
/// source parses into (the parser stops at a quarter of the depth). It stresses
/// the stack of the decoder, the runtime and the drop of the tree; the Wasm module
/// must run it (`test/wasm-runtime.test.ts`). Also the artifact one level deeper,
/// which is refused.
fn deepest() -> (Vec<u8>, Vec<u8>) {
    let base =
        artifact::decode(&compile("deep.telos", "fn deep() -> Int { 1 }"), &Limits::default())
            .expect("decodes");
    let nested = |levels: u32| {
        let mut program = base.program().clone();
        let Some(Decl::Fn(f)) = program.decls.iter_mut().find(|d| matches!(d, Decl::Fn(_))) else {
            panic!("fn deep");
        };
        let Some(StmtKind::Expr(body)) = f.body.stmts.last_mut().map(|s| &mut s.kind) else {
            panic!("body")
        };
        for _ in 0..levels {
            let span = body.span;
            let inner = std::mem::replace(body, Expr { kind: ExprKind::Unit, span });
            *body = Expr { kind: ExprKind::Negate(Box::new(inner)), span };
        }
        let checked = telos_ir::CheckedProgram::new(program, base.completion().clone())
            .with_rows(base.rows().clone())
            .with_requirements(base.all_requirements().clone());
        artifact::encode(&checked).expect("encodes")
    };
    // The most levels that still decode.
    let fits = |levels| artifact::decode(&nested(levels), &Limits::default()).is_ok();
    let (mut lo, mut hi) = (0, DEFAULT_MAX_DEPTH);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(mid) { lo = mid } else { hi = mid - 1 }
    }
    assert!(lo > 900, "only {lo} levels fit");
    (nested(lo), nested(lo + 1))
}

/// Bytes `load_artifact` refuses, and a deep artifact it runs.
fn refused_and_deep(r: &mut Recorder) {
    let bytes = compile("pure.telos", "fn add(a: Int, b: Int) -> Int { a + b }");
    r.artifact(b"");
    r.artifact(b"fn add(a: Int, b: Int) -> Int { a + b }");
    r.artifact(&bytes[..5]);
    r.artifact(&bytes[..bytes.len() - 1]);
    let mut version = bytes.clone();
    version[8] = 2;
    r.artifact(&version);
    let mut damaged = bytes.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 0x40;
    r.artifact(&damaged);
    let (deep, too_deep) = deepest();
    let p = number(r.artifact(&deep).get("ok").expect("the deepest artifact loads"), "program");
    r.ask("call", &format!(r#"{{"program":{p},"entry":"deep"}}"#));
    r.ask("drop_program", &format!(r#"{{"program":{p}}}"#));
    r.artifact(&too_deep);
}

/// The script both modes run.
fn script(r: &mut Recorder) {
    approval(r);
    atm(r);
    values_and_limits(r);
    // Operations of the compile side: the runtime-only build has none.
    r.ask("contract", r#"{"program":1}"#);
    r.ask("stats", "{}");
}

fn transcript() -> String {
    let mut r = Recorder::new(Mode::Artifact);
    script(&mut r);
    refused_and_deep(&mut r);
    r.ask("stats", "{}");
    r.exchanges
        .iter()
        .map(|e| {
            let line = Json::object([
                ("op", Json::str(&e.op)),
                ("request", Json::str(&e.request)),
                ("response", Json::str(&e.response)),
            ]);
            line.encode() + "\n"
        })
        .collect()
}

#[test]
fn native_transcript_is_current() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let actual = deep_stack(transcript);
    // Recorded from the runtime-only build: the compiler build answers the compile
    // side's operations itself (`contract`), so only the other build records.
    if cfg!(feature = "compiler") {
        let recorded = std::fs::read_to_string(&path).expect("the transcript exists");
        let differs = recorded
            .lines()
            .zip(actual.lines())
            .filter(|(a, b)| a != b)
            .map(|(_, b)| json::parse(b).expect("json"))
            .map(|line| text(&line, "op"))
            .collect::<Vec<_>>();
        assert!(differs.iter().all(|op| op == "contract"), "{differs:?}");
        return;
    }
    if std::env::var_os("TELOS_BLESS").is_some() {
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

#[test]
fn every_refused_artifact_is_an_artifact_failure() {
    deep_stack(refused_artifacts);
}

fn refused_artifacts() {
    let mut r = Recorder::new(Mode::Artifact);
    refused_and_deep(&mut r);
    let loads: Vec<_> = r.exchanges.iter().filter(|e| e.op == "load_artifact").collect();
    assert_eq!(loads.len(), 8);
    for (i, e) in loads.iter().enumerate() {
        let answer = json::parse(&e.response).expect("json");
        // The seventh is the deepest artifact the decoder takes; it loads.
        if i == 6 {
            assert!(answer.get("ok").is_some(), "{}", e.response);
            continue;
        }
        let error = answer.get("error").unwrap_or_else(|| panic!("{}", e.response));
        assert_eq!(text(error, "code"), "artifact", "{}", e.response);
        assert_eq!(text(error, "reason"), "artifact");
        assert_eq!(text(error, "kind"), "runtime");
    }
    let deep = r.exchanges.iter().find(|e| e.request.contains(r#""entry":"deep""#)).expect("call");
    assert!(deep.response.starts_with(r#"{"ok":{"value":{"t":"int","v":"#), "{}", deep.response);
    assert_eq!(r.session.counts(), (0, 0));
}

#[cfg(not(feature = "compiler"))]
#[test]
fn the_runtime_only_build_has_no_compile_side() {
    let mut s = Session::new();
    for op in ["load", "check", "outline", "std", "contract", "graph_begin"] {
        let answer = s.handle(op, br#"{"source":"fn main() { 1 }"}"#);
        assert!(answer.contains("Unknown operation"), "{op}: {answer}");
    }
}

/// Source vs artifact: the same script, the same answers. A failure differs only
/// in its location: an artifact's diagnostics have no source text to point into.
#[cfg(feature = "compiler")]
#[test]
fn artifacts_answer_as_their_source_does() {
    let mut from_source = Recorder::new(Mode::Source);
    let mut from_artifact = Recorder::new(Mode::Artifact);
    script(&mut from_source);
    script(&mut from_artifact);
    assert_eq!(from_source.exchanges.len(), from_artifact.exchanges.len());
    let mut compared = 0;
    for (s, a) in from_source.exchanges.iter().zip(&from_artifact.exchanges) {
        let (sj, aj) =
            (json::parse(&s.response).expect("json"), json::parse(&a.response).expect("json"));
        match (s.op.as_str(), sj.get("ok"), aj.get("ok")) {
            ("load", Some(so), Some(ao)) => {
                assert_eq!(a.op, "load_artifact");
                for key in ["program", "effects"] {
                    assert_eq!(so.get(key), ao.get(key), "{key} of {}", s.request);
                }
                // An artifact also lists the traversal prelude's `reversed`, which the
                // checker linked into the program (callable either way): the artifact
                // does not record which declarations were the library's.
                let names = |o: &Json| match o.get("functions") {
                    Some(Json::Array(items)) => items
                        .iter()
                        .filter_map(
                            |j| if let Json::String(s) = j { Some(s.clone()) } else { None },
                        )
                        .filter(|n| n != "reversed")
                        .collect::<Vec<_>>(),
                    other => panic!("functions: {other:?}"),
                };
                assert_eq!(names(so), names(ao), "functions of {}", s.request);
            }
            ("contract", _, _) => {
                // A contract is read from the checker's report, which an artifact
                // does not record: refused for the artifact.
                assert!(aj.get("error").is_some(), "{}", a.response);
            }
            (_, Some(_), Some(_)) => assert_eq!(s.response, a.response, "{} {}", s.op, s.request),
            (_, None, None) => {
                let (se, ae) = (sj.get("error").expect("error"), aj.get("error").expect("error"));
                for key in ["kind", "reason", "code", "limitation"] {
                    assert_eq!(se.get(key), ae.get(key), "{key}: {} vs {}", s.response, a.response);
                }
            }
            _ => panic!(
                "{} {}:\n  source   {}\n  artifact {}",
                s.op, s.request, s.response, a.response
            ),
        }
        compared += 1;
    }
    assert!(compared > 40, "{compared}");
}
