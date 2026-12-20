//! Parity with the TypeScript interpreter over the evaluation corpus.
//!
//! `tests/fixtures/eval.txt` records, for each program with a zero-argument `main`,
//! what the reference's `load(source).call("main")` gave: a value as `formatValue`
//! printed it, or an error with its kind, position and message. It was recorded by
//! `scripts/runtime-corpus.ts`; the reference and the recorder were removed after
//! commit 899777c, so the fixture is a frozen snapshot that nothing regenerates.
//!
//! Cases this runtime cannot run yet are counted, not compared: the Rust run fails
//! with `unsupported` (effects, `given`, machines), or the reference reports a host error
//! or a load-time requirement error (that analysis belongs to `telos-check`). Every other case must match
//! exactly, except the [`SPEC_DELTAS`], where this runtime follows the specification
//! and the reference prototype does not.

use std::path::Path;

use telos_core::Source;
use telos_runtime::{Program, codes, value::format_value};
use telos_syntax::{dump::json_string as encode, parse};

/// Cases where the canonical specification and the reference disagree: the case name,
/// the reference's result (to notice when the fixture changes) and this runtime's.
const SPEC_DELTAS: &[(&str, &str, &str)] = &[
    // §2.2, §8.2.1: `Option` is in the prelude, so `Some` is a known constructor; the
    // pattern's next fault is that `Some(y as z) | None` binds different names (§2.3.6).
    (
        "hand-written:41",
        r#"error runtime 5:5 "Unknown constructor Some in a pattern""#,
        r#"error runtime 5:5 "The alternatives of a pattern must bind the same names: {y, z} vs {}""#,
    ),
];

struct Case {
    name: String,
    source: String,
    expected: String,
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
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/eval.txt");
    let text = std::fs::read_to_string(path).expect("fixture");
    let mut cases: Vec<Case> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("case ") {
            cases.push(Case { name: name.into(), source: String::new(), expected: String::new() });
        } else if let Some(source) = line.strip_prefix("source ") {
            cases.last_mut().expect("case").source = json_string(source);
        } else if line.starts_with("value ") || line.starts_with("error ") {
            cases.last_mut().expect("case").expected = line.into();
        }
    }
    cases
}

/// The Rust result in the fixture's line format, or `None` if unsupported here.
fn actual(case: &Case) -> Option<String> {
    let source = Source::new(case.name.clone(), case.source.clone()).expect("small");
    let program = parse(&source).expect("the corpus holds programs that parse");
    let result = telos_check::prepare(&program)
        .and_then(|c| Program::load_checked(&c))
        .and_then(|p| p.call("main", vec![]));
    match result {
        Ok(value) => Some(format!("value {}", format_value(&value))),
        Err(d) if d.code == codes::UNSUPPORTED => None,
        Err(d) => {
            let at = d.js_location(&source).map_or("-".into(), |(l, c)| format!("{l}:{c}"));
            Some(format!("error {} {at} {}", d.phase.as_str(), encode(&d.message)))
        }
    }
}

#[test]
fn rust_runtime_matches_the_reference_on_the_corpus() {
    let cases = cases();
    assert!(cases.len() > 100, "corpus has {} cases", cases.len());
    let (mut compared, mut skipped, mut failures) = (0, 0, Vec::new());
    for case in &cases {
        let elsewhere = ["error host ", "error requirements ", "error internal "];
        if elsewhere.iter().any(|p| case.expected.starts_with(p)) {
            skipped += 1;
            continue;
        }
        let Some(got) = actual(case) else {
            skipped += 1;
            continue;
        };
        compared += 1;
        let expected = match SPEC_DELTAS.iter().find(|(name, _, _)| *name == case.name) {
            Some((_, reference, ours)) => {
                assert_eq!(case.expected, *reference, "{}: the reference changed", case.name);
                (*ours).to_string()
            }
            None => case.expected.clone(),
        };
        if got != expected {
            failures.push(format!(
                "--- {}\n{}\nexpected: {}\nactual:   {}",
                case.name, case.source, expected, got
            ));
        }
    }
    println!("compared {compared}, skipped {skipped} of {} cases", cases.len());
    assert!(compared >= 80, "only {compared} cases compared");
    assert!(
        failures.is_empty(),
        "{} of {compared} compared cases differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
