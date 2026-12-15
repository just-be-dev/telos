//! The `telos-conformance` binary: exit statuses and report sections.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_telos-conformance")).args(args).output().expect("runs")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn lenient_run_passes_syntax_cases_and_leaves_the_rest_pending() {
    let o = run(&["--quiet"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("83 cases"), "{out}");
    assert!(
        out.contains(
            "runs:      normative 0 pass, 0 fail, 73 pending | legacy 0 pass, 0 fail, 22 pending"
        ),
        "{out}"
    );
    // The binary uses the real parser: the 11 syntax-error loads pass (8 normative, 3
    // legacy); every source that parses stays pending on the semantic gate.
    assert!(
        out.contains(
            "all items: normative 8 pass, 0 fail, 223 pending | legacy 3 pass, 0 fail, 32 pending"
        ),
        "{out}"
    );
    assert!(out.contains("pending by component: parser 187, checker 68, runtime 0"), "{out}");
    let o = run(&["--quiet", "--informative"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
}

#[test]
fn strict_run_fails_on_pending_normative_items() {
    let o = run(&["--strict", "machines/"]);
    assert_eq!(o.status.code(), Some(1));
    let out = stdout(&o);
    assert!(out.contains("pend machines/atm"), "{out}");
    assert!(
        out.contains(
            "pending normative load: parser: semantic load (source parsed; declarations not built)"
        ),
        "{out}"
    );
    assert!(out.contains("FAIL (strict"), "{out}");
}

#[test]
fn strict_run_fails_when_nothing_is_selected() {
    assert_eq!(run(&["--strict", "no-such-area/"]).status.code(), Some(1));
    assert_eq!(run(&["no-such-area/"]).status.code(), Some(0));
}

#[test]
fn bad_arguments_and_malformed_corpora_exit_2() {
    assert_eq!(run(&["--frobnicate"]).status.code(), Some(2));
    assert_eq!(run(&["--cases"]).status.code(), Some(2));

    let dir = temp_dir("malformed");
    fs::write(dir.join("bad.json"), r#"{ "format": "telos-conformance/1" }"#).expect("write");
    let o = run(&["--cases", dir.to_str().expect("utf-8")]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("malformed corpus: bad:"));

    let missing_source = temp_dir("missing-source");
    fs::write(
        missing_source.join("x.json"),
        r#"{ "format": "telos-conformance/1", "title": "t", "source": "x.telos",
             "tier": "normative", "load": "ok", "runs": [] }"#,
    )
    .expect("write");
    assert_eq!(run(&["--cases", missing_source.to_str().expect("utf-8")]).status.code(), Some(2));
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("telos-conformance-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn the_extension_corpus_runs_by_feature() {
    // The parser is at parity with the TypeScript prototype, so it rejects most
    // extension syntax: those loads fail (exit 1) rather than pass or stay pending.
    let o = run(&["--extensions", "--quiet"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("80 cases"), "{out}");
    assert!(out.contains("pending programs (not cases; never pass): 20"), "{out}");
    assert!(out.contains("FAIL (normative mismatches)"), "{out}");

    // A feature whose cases all parse is pending, so the lenient run passes.
    let o = run(&["--feature", "load-time-checking"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert!(stdout(&o).contains("7 cases: 0 pass, 0 fail, 16 pending"));

    let o = run(&["--feature", "numerics", "--negative"]);
    assert_eq!(o.status.code(), Some(1));
    let out = stdout(&o);
    assert!(out.contains("1 cases"), "{out}");
    assert!(out.contains("pending/numerics/"), "{out}");

    let listed = stdout(&run(&["--list-features"]));
    assert_eq!(listed.lines().count(), 10, "{listed}");
}

#[test]
fn strict_extension_runs_fail_while_cases_or_programs_are_pending() {
    let o = run(&["--strict", "--feature", "interpolation"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stdout(&o).contains("pending programs remain"));
}

#[test]
fn bad_extension_arguments_exit_2() {
    assert_eq!(run(&["--feature", "no-such-feature"]).status.code(), Some(2));
    assert_eq!(run(&["--feature"]).status.code(), Some(2));
    assert_eq!(run(&["--positive", "--negative"]).status.code(), Some(2));
    let empty = temp_dir("empty-extensions");
    assert_eq!(
        run(&["--extensions", "--cases", empty.to_str().expect("utf-8")]).status.code(),
        Some(2)
    );
}
