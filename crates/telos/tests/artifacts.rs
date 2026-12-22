//! Checked artifacts (`docs/artifacts.md`): a program compiled by the façade and
//! loaded by the runtime alone (`telos::embed::Program::load`) behaves exactly as the
//! program loaded from source; the format version 4 is pinned by a committed
//! artifact; damaged, foreign, oversized and unchecked inputs are refused.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use telos::artifact::{self, ArtifactError, Limits};
use telos::embed::{self, LoadError};
use telos::{CallError, HostValue, State, compile, load};
use telos_core::Source;

fn source(name: &str, text: &str) -> Source {
    Source::new(name, text).unwrap()
}

/// The single-file examples of `examples/` (imports need a module host).
fn examples() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut found: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "telos"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            (p.file_name().unwrap().to_string_lossy().into_owned(), text)
        })
        .filter(|(_, text)| !text.lines().any(|l| l.starts_with("import ")))
        .collect();
    found.sort();
    assert!(found.len() >= 4, "{found:?}");
    found
}

/// Run `entry()` with every effect the program declares granted, answering each
/// request with `()`, at most a few times; the observable outcome as text.
fn outcome(program: &embed::Program, entry: &str) -> String {
    let effects: Vec<&str> = program.effects().collect();
    let mut execution = match program.start(entry, &[], &effects) {
        Ok(e) => e,
        Err(e) => return format!("start: {e:?}"),
    };
    let mut trace = String::new();
    let mut state = execution.run();
    for _ in 0..8 {
        match state {
            Ok(State::Suspended(s)) => {
                trace.push_str(&format!("{:?}; ", s.request));
                state = execution.resume(s.token, &HostValue::Unit);
            }
            other => return format!("{trace}{other:?}"),
        }
    }
    format!("{trace}...")
}

#[test]
fn an_artifact_runs_as_its_source() {
    for (name, text) in examples() {
        let source = source(&name, &text);
        let Ok(from_source) = load(&source) else { continue };
        let compiled = compile(&source).unwrap();
        let from_artifact = embed::Program::load(compiled.artifact()).unwrap();
        assert_eq!(from_artifact.entries(), from_source.entries(), "{name}");
        assert_eq!(
            from_artifact.effects().collect::<Vec<_>>(),
            from_source.effects().collect::<Vec<_>>()
        );
        for entry in from_source.entries() {
            assert_eq!(
                from_artifact.signature(entry),
                from_source.signature(entry),
                "{name} {entry}"
            );
            if from_source.signature(entry).unwrap().params.is_empty() {
                assert_eq!(
                    outcome(&from_artifact, entry),
                    outcome(&from_source, entry),
                    "{name} {entry}"
                );
            }
        }
    }
}

/// The functions the checker reports, which a source load lists (`load` in the Wasm
/// protocol): the traversal prelude's are left out, the program's own are in.
fn reported(program: &telos::Program) -> Vec<String> {
    program
        .report()
        .signatures
        .iter()
        .filter(|(_, s)| s.kind == telos_check::DeclKind::Function)
        .map(|(name, _)| name.clone())
        .collect()
}

#[test]
fn entries_are_the_programs_functions_and_not_the_preludes() {
    for (text, expected) in [
        // The prelude's `reversed` is linked (and callable from Telos), not an entry.
        ("fn main() -> Int { 1 }", vec!["main"]),
        (
            "fn main() -> Int {\n    mut n = 0\n    for d in reversed([1, 2]) { n = n * 10 + d }\n    n\n}",
            vec!["main"],
        ),
        // A program's own `reversed` is an entry, from source and from an artifact.
        (
            "fn reversed(xs: List<Int>) -> Int { 0 }\nfn main() -> Int { reversed([]) }",
            vec!["main", "reversed"],
        ),
        (
            "type Reversed = | Rev(Int)\nfn reversed(n: Int) -> Reversed { Rev(n) }\nfn main() -> Int { 1 }",
            vec!["main", "reversed"],
        ),
    ] {
        let source = source("entries", text);
        let from_source = load(&source).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        let from_artifact = embed::Program::load(compile(&source).unwrap().artifact()).unwrap();
        assert_eq!(from_source.entries(), expected, "{text}");
        assert_eq!(from_artifact.entries(), expected, "{text}");
        assert_eq!(reported(&from_source), expected, "{text}");
    }
}

#[test]
fn an_artifact_decodes_to_the_checked_program_and_reencodes_identically() {
    for (name, text) in examples() {
        let source = source(&name, &text);
        let Ok(compiled) = compile(&source) else { continue };
        let decoded = artifact::decode(compiled.artifact(), &Limits::default()).unwrap();
        assert_eq!(artifact::encode(&decoded).unwrap(), compiled.artifact(), "{name}");
        // The checker's own compilation, decoded, is what was encoded.
        let loaded = telos_check::load(&source, telos_check::LoadPolicy::RequireVerified).unwrap();
        assert_eq!(decoded, loaded.into_checked().0, "{name}");
    }
}

const PINNED: &str = "tests/fixtures/v4.telos";
const PINNED_ARTIFACT: &str = "tests/fixtures/v4.telosc";

/// Format version 4 is pinned: the committed artifact decodes, re-encodes byte for
/// byte and runs. If the source's compilation changes the bytes, either the
/// encoding changed (bump `FORMAT_VERSION`) or the checker's elaboration did:
/// rewrite the fixture with `TELOS_BLESS=1 cargo test -p telos --test artifacts`.
#[test]
fn format_version_4_is_pinned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(root.join(PINNED)).unwrap();
    let compiled = compile(&source("v4.telos", &text)).unwrap();
    if std::env::var_os("TELOS_BLESS").is_some() {
        std::fs::write(root.join(PINNED_ARTIFACT), compiled.artifact()).unwrap();
    }
    let pinned = std::fs::read(root.join(PINNED_ARTIFACT)).unwrap();
    assert_eq!(artifact::version(&pinned), Some(4));
    assert_eq!(artifact::FORMAT_VERSION, 4, "a new version needs a new pinned fixture");
    let decoded = artifact::decode(&pinned, &Limits::default()).unwrap();
    assert_eq!(artifact::encode(&decoded).unwrap(), pinned, "re-encoding changed the bytes");
    assert_eq!(compiled.artifact(), pinned, "compiling {PINNED} no longer gives the pinned bytes");
    let program = embed::Program::load(&pinned).unwrap();
    for enabled in [true, false] {
        assert_eq!(program.call("discard", &[HostValue::Bool(enabled)]), Ok(HostValue::Unit));
    }
    assert_eq!(program.call("area", &[HostValue::int(3)]).unwrap(), HostValue::int(9),);
    for (key, n) in [("a", 2), ("b", 0)] {
        assert_eq!(program.call("count", &[HostValue::String(key.into())]), Ok(HostValue::int(n)));
    }
    // The recorded fixed-width types (§2.3.9) reach the runtime.
    let bytes = HostValue::List(vec![HostValue::int(97), HostValue::int(98)]);
    assert_eq!(program.call("checksum", &[bytes]).unwrap().to_string(), "1294271946");
    assert_eq!(program.call("level", &[HostValue::int(200)]).unwrap(), HostValue::int(72));
    assert!(program.call("level", &[HostValue::int(256)]).is_err());
    let mut run = program.start("main", &[], &["Ask"]).unwrap();
    let Ok(State::Suspended(s)) = run.run() else { panic!("Ask suspends") };
    assert!(
        matches!(run.resume(s.token, &HostValue::int(4)), Ok(State::Done(v)) if v == HostValue::int(16))
    );
}

fn pure() -> Vec<u8> {
    compile(&source("pure.telos", "fn add(a: Int, b: Int) -> Int { a + b }"))
        .unwrap()
        .into_artifact()
}

fn refusal(bytes: &[u8]) -> ArtifactError {
    match embed::Program::load(bytes) {
        Err(LoadError::Artifact(e)) => e,
        other => panic!("expected an artifact error, got {other:?}"),
    }
}

#[test]
fn foreign_damaged_and_oversized_artifacts_are_refused() {
    let bytes = pure();
    assert_eq!(refusal(b"fn main() { 1 }"), ArtifactError::NotAnArtifact);
    assert_eq!(refusal(&bytes[..5]), ArtifactError::Truncated);
    assert_eq!(refusal(&bytes[..30]), ArtifactError::Truncated);
    let mut version = bytes.clone();
    version[8] = 1;
    assert_eq!(refusal(&version), ArtifactError::Version { found: 1, supported: 4 });
    for i in artifact::HEADER_LEN..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[i] ^= 0x40;
        assert_eq!(refusal(&damaged), ArtifactError::Checksum, "byte {i}");
    }
    let small = Limits { max_bytes: 64, ..Limits::default() };
    assert!(matches!(
        embed::Program::load_with(&bytes, &small),
        Err(LoadError::Artifact(ArtifactError::TooLarge { limit: 64, .. }))
    ));
}

#[test]
fn deep_programs_are_bounded_by_the_depth_limit() {
    let nested = format!("fn deep() -> Int {{ {}1{} }}", "1 + (".repeat(40), ")".repeat(40));
    let bytes = compile(&source("deep.telos", &nested)).unwrap().into_artifact();
    assert_eq!(embed::Program::load(&bytes).unwrap().call("deep", &[]), Ok(HostValue::int(41)));
    let shallow = Limits { max_depth: 8, ..Limits::default() };
    assert!(matches!(
        embed::Program::load_with(&bytes, &shallow),
        Err(LoadError::Artifact(ArtifactError::TooDeep { limit: 8 }))
    ));
}

#[test]
fn only_programs_that_would_load_compile() {
    let rejected = compile(&source("r.telos", "fn main() -> Int { missing }"));
    assert!(matches!(rejected, Err(telos::LoadError::Rejected(_))));
    let syntax = compile(&source("s.telos", "fn main( {"));
    assert!(matches!(syntax, Err(telos::LoadError::Syntax(_))));
    // A program prepared without the checker has no artifact and does not load.
    let parsed = telos_syntax::parse(&source("u.telos", "fn main() -> Int { 1 }")).unwrap();
    let unchecked = telos_ir::CheckedProgram::new(parsed, telos_ir::Completion::Inferred);
    assert_eq!(artifact::encode(&unchecked), Err(artifact::EncodeError::Unchecked));
    assert!(matches!(embed::Program::from_checked(&unchecked), Err(LoadError::Unchecked)));
}

#[test]
fn the_host_contract_holds_for_an_artifact() {
    let text = "effect Ask =\n    | Question -> Int\n\nfn ask() -> Int { Ask.Question }\n";
    let program =
        embed::Program::load(compile(&source("a.telos", text)).unwrap().artifact()).unwrap();
    assert!(matches!(program.call("ask", &[]), Err(CallError::Host(_))));
    assert!(matches!(program.start("ask", &[], &[]), Err(CallError::Host(_))));
    assert!(matches!(program.start("ask", &[], &["Nope"]), Err(CallError::Host(_))));
    let mut run = program.start("ask", &[], &["Ask"]).unwrap();
    let Ok(State::Suspended(s)) = run.run() else { panic!("Ask suspends") };
    // Answers are checked against the declared types, as from source.
    assert!(matches!(run.resume(s.token, &HostValue::string("x")), Err(CallError::Host(_))));
}
