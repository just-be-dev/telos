//! Parity with the TypeScript reference parser over a frozen corpus.
//!
//! `tests/fixtures/corpus.txt` records, for each program, the reference's tree (in
//! the format of `telos_syntax::dump`) or its error message and position. It was
//! recorded by `scripts/syntax-corpus.ts` from every Telos program in the repository
//! at the time. The reference and the recorder were removed after commit 899777c, so
//! the fixture is a snapshot: it no longer follows the examples, and nothing
//! regenerates it. Edit it by hand only to retire a case.

use std::path::{Path, PathBuf};

use telos_core::Source;
use telos_syntax::{dump::dump, parse};

/// Cases the reference rejects for a construct it does not support and this parser
/// accepts (lists, floats, `/` and `%`, loops and transfers, interpolation,
/// `catch`, named error sets, match guards and trailing closures): the
/// case name and the reference's error, to notice when the fixture changes. Past
/// that error this parser may accept the program or stop at a later one.
const EXTENSIONS: &[(&str, &str)] = &[
    ("tree-sitter-telos/test/fixtures/direct.telos", "Unexpected character '['"),
    ("spec/01-complete-script.md:48", "Expected a new line but found '/'"),
    ("spec/03-direct-calls.md:70", "Unexpected character '['"),
    (
        "spec/05a-effect-declarations.md:11",
        "String interpolation is not supported by this prototype",
    ),
    ("spec/05a-effect-declarations.md:73", "Unexpected 'for'"),
    ("spec/05a-effect-declarations.md:85", "Unexpected 'for'"),
    ("spec/05a-effect-declarations.md:157", "Expected a new line but found '/'"),
    ("spec/05b-generic-effects-and-rows.md:192", "Unexpected character '['"),
    (
        "spec/06a-parameterized-handlers.md:88",
        "String interpolation is not supported by this prototype",
    ),
    (
        "spec/06a-parameterized-handlers.md:268",
        "String interpolation is not supported by this prototype",
    ),
    (
        "spec/06b-handler-lifetimes-and-machines.md:7",
        "String interpolation is not supported by this prototype",
    ),
    ("spec/09-concurrency.md:184", "Unexpected character '['"),
    ("test/interpreter.test.js:374", "String interpolation is not supported by this prototype"),
    ("hand-written:6", "Float literals are not supported by this prototype"),
    ("hand-written:8", "String interpolation is not supported by this prototype"),
    ("hand-written:24", "'return' is not supported by this prototype"),
    ("hand-written:25", "'loop' is not supported by this prototype"),
    ("hand-written:38", "Expected a new line but found '/'"),
    // Type parameters on functions parse (answer contracts, §5.9, §13.1).
    ("spec/02-values-blocks-types.md:116", "Generic functions are not supported by this prototype"),
    (
        "spec/05b-generic-effects-and-rows.md:212",
        "Generic functions are not supported by this prototype",
    ),
    (
        "spec/05b-generic-effects-and-rows.md:255",
        "Generic functions are not supported by this prototype",
    ),
    ("spec/08-errors.md:144", "Generic functions are not supported by this prototype"),
    ("hand-written:19", "Generic functions are not supported by this prototype"),
    // Callable type annotations and generic effects parse (§2.3.3, §5.6, §5.8).
    ("spec/05a-effect-declarations.md:104", "Expected upper but found 'fn'"),
    (
        "spec/05b-generic-effects-and-rows.md:9",
        "Generic effects are not supported by this prototype",
    ),
    (
        "spec/06a-parameterized-handlers.md:283",
        "Generic effects are not supported by this prototype",
    ),
    ("hand-written:13", "Generic effects are not supported by this prototype"),
    // Recovery, named error sets and match guards (§8.4, §8.5, §2.3.4).
    ("spec/08-errors.md:160", "Expected a new line but found 'catch'"),
    ("spec/08-errors.md:192", "Expected a new line but found 'catch'"),
    ("spec/08-errors.md:209", "Expected a new line before the next declaration"),
    ("hand-written:44", "Match guards are not supported by this prototype"),
    ("examples/recovery.telos", "Expected a new line before the next declaration"),
    // Effect<F, A> is now the request type (§5.9); the checker rejects malformed uses.
    (
        "test/interpreter.test.js:375",
        "Use a direct result type and requires instead of Effect<...>",
    ),
    ("hand-written:20", "Use a direct result type and requires instead of Effect<...>"),
    // Trailing closures (§3.1.1): `g() {}` passes `fn() {}` as the last argument.
    ("test/interpreter.test.js:377", "Expected a new line but found '{'"),
];

struct Case {
    name: String,
    source: String,
    expected: Vec<String>,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Decode a JSON string literal (as `JSON.stringify` writes it).
fn json_string(text: &str) -> String {
    let inner = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or_else(|| panic!("not a JSON string: {text}"));
    let mut out = String::new();
    let mut chars = inner.chars();
    let mut pending_high: Option<u32> = None;
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let escaped = chars.next().expect("escape");
        let decoded = match escaped {
            '"' => '"',
            '\\' => '\\',
            '/' => '/',
            'b' => '\u{8}',
            'f' => '\u{c}',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'u' => {
                let hex: String = chars.by_ref().take(4).collect();
                let unit = u32::from_str_radix(&hex, 16).expect("hex escape");
                if (0xD800..0xDC00).contains(&unit) {
                    pending_high = Some(unit);
                    continue;
                }
                let code = match pending_high.take() {
                    Some(high) => 0x10000 + ((high - 0xD800) << 10) + (unit - 0xDC00),
                    None => unit,
                };
                char::from_u32(code).expect("scalar value")
            }
            other => panic!("bad escape \\{other}"),
        };
        out.push(decoded);
    }
    out
}

fn cases() -> Vec<Case> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/corpus.txt");
    let text = std::fs::read_to_string(path).expect("fixture");
    let mut cases: Vec<Case> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("case ") {
            cases.push(Case { name: name.into(), source: String::new(), expected: Vec::new() });
        } else if let Some(source) = line.strip_prefix("source ") {
            cases.last_mut().expect("case").source = json_string(source);
        } else if line.starts_with("ast ") || line.starts_with("error ") {
            cases.last_mut().expect("case").expected.push(line.into());
        }
    }
    cases
}

/// What the Rust parser produces, in the fixture's line format.
fn actual(case: &Case) -> Vec<String> {
    let source = Source::new(case.name.clone(), case.source.clone()).expect("small");
    match parse(&source) {
        Ok(program) => {
            let text = dump(&program, &source);
            if text.is_empty() {
                Vec::new()
            } else {
                text.lines().map(|l| format!("ast {l}")).collect()
            }
        }
        Err(error) => {
            let at = error.js_location(&source).map_or("-".into(), |(l, c)| format!("{l}:{c}"));
            vec![format!("error {at} {}", telos_syntax::dump::json_string(&error.message))]
        }
    }
}

/// Reference rejections of constructs this parser implements beyond the reference
/// (records, `type` declarations, tagged unions and absence, spec §2.3): for a case the
/// reference rejects with one of these, the Rust parser must get past that point.
const SUPERSEDED: &[&str] = &[
    "\"Type declarations are not supported by this prototype\"",
    "\"The absence suffix ? is not supported by this prototype\"",
    // Interface inclusion and implementation expressions (spec §5.6.5, §6.1.5–§6.1.7).
    "\"Interface inclusion (| ..Name) is not supported by this prototype\"",
    "\"Unexpected 'impl'\"",
    "\"Expected a declaration (effect, error, impl, machine or fn) but found 'let'\"",
];

/// Record literals (`{ count: 42 }`), which the reference reads as a block.
const RECORD_LITERALS: &[&str] = &["spec/06b-handler-lifetimes-and-machines.md:99"];

/// A case where the reference stops at a construct this parser implements: the Rust
/// parser must not report the same error at the same place.
fn superseded(case: &Case, got: &[String]) -> bool {
    let [expected] = case.expected.as_slice() else { return false };
    let applies = RECORD_LITERALS.contains(&case.name.as_str())
        || SUPERSEDED.iter().any(|m| expected.starts_with("error ") && expected.ends_with(m));
    applies && got.first() != Some(expected)
}

#[test]
fn rust_parser_matches_the_reference_on_the_corpus() {
    let cases = cases();
    assert!(cases.len() > 200, "corpus has {} cases", cases.len());
    let mut failures = Vec::new();
    for case in &cases {
        let got = actual(case);
        // The frozen reference accepted the retired if/else grammar. Keep
        // those programs as negative syntax tests without rewriting history.
        if case.expected.iter().any(|line| line.contains("(if @")) {
            assert!(
                matches!(got.as_slice(), [error] if error.starts_with("error ")),
                "{}",
                case.name
            );
            continue;
        }
        if let Some((_, message)) = EXTENSIONS.iter().find(|(name, _)| *name == case.name) {
            let reference = case.expected.join("\n");
            assert!(
                reference.starts_with("error ") && reference.ends_with(&format!("{message:?}")),
                "{}: the reference now gives {reference}",
                case.name
            );
            assert_ne!(got, case.expected, "{}: no longer an extension", case.name);
            continue;
        }
        if got != case.expected && !superseded(case, &got) {
            failures.push(format!(
                "--- {}\nexpected:\n{}\nactual:\n{}",
                case.name,
                case.expected.join("\n"),
                got.join("\n")
            ));
        }
    }
    let shown: Vec<_> = failures.iter().take(5).collect();
    assert!(
        failures.is_empty(),
        "{} of {} cases differ; first:\n{}",
        failures.len(),
        cases.len(),
        shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")
    );
}

/// Every example parses as a module (imports allowed; `telos-modules` links them).
#[test]
fn every_example_parses() {
    let mut files = Vec::new();
    let mut dirs = vec![repo_root().join("examples")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).expect("examples dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "telos") {
                files.push(path);
            }
        }
    }
    assert!(files.iter().any(|f| f.ends_with("checkers/checkers.telos")), "{files:?}");
    assert!(files.len() >= 3, "{files:?}");
    for file in files {
        let text = std::fs::read_to_string(&file).expect("read");
        let source = Source::new(file.display().to_string(), text).expect("small");
        if let Err(error) =
            telos_syntax::parse_module_with(&source, telos_syntax::ParseOptions::default())
        {
            panic!("{}", error.render(&source));
        }
    }
}

#[test]
fn json_decoding_round_trips() {
    let text = "a\"b\\c\n\t\r\u{1}\u{8}é中😀";
    let encoded = telos_syntax::dump::json_string(text);
    assert_eq!(encoded, "\"a\\\"b\\\\c\\n\\t\\r\\u0001\\bé中😀\"");
    assert_eq!(json_string(&encoded), text);
    assert_eq!(json_string("\"\\ud83d\\ude00\""), "😀");
}
