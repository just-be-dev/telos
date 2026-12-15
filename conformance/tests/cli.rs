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
fn the_core_run_loads_through_the_checker() {
    // Static rejection at load (the spec) differs from the prototype's load-then-fail
    // and opt-in checker on 36 normative cases, so the lenient run fails; see
    // conformance/README.md. Nothing runs: no run passes.
    let o = run(&["--quiet"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("83 cases"), "{out}");
    assert!(
        out.contains(
            "runs:      normative 0 pass, 45 fail, 28 pending | legacy 0 pass, 21 fail, 1 pending"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "all items: normative 87 pass, 107 fail, 37 pending | legacy 8 pass, 26 fail, 1 pending"
        ),
        "{out}"
    );
    assert!(out.contains("pending by component: parser 0, checker 14, runtime 24"), "{out}");
    assert!(out.contains("FAIL (normative mismatches)"), "{out}");

    // Cases the checker verifies (or leaves incomplete) stay pending on the runtime.
    let o = run(&["--quiet", "machines/door-complete", "machines/atm", "checker/incomplete"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert!(stdout(&o).contains("pending by component: parser 0, checker 2, runtime 14"));
}

#[test]
fn strict_run_fails_on_pending_normative_items() {
    let o = run(&["--strict", "machines/door-complete"]);
    assert_eq!(o.status.code(), Some(1));
    let out = stdout(&o);
    assert!(out.contains("pend machines/door-complete"), "{out}");
    assert!(
        out.contains(
            "pending normative run 0 (A complete door machine loads and runs): runtime: call"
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
    // The checker statically rejects the negatives that parse.
    let o = run(&["--extensions", "--quiet"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("80 cases"), "{out}");
    assert!(out.contains("pending programs (not cases; never pass): 20"), "{out}");
    assert!(out.contains("FAIL (normative mismatches)"), "{out}");

    // The checker gates loading: every load passes, runs stay pending on the runtime.
    let o = run(&["--feature", "load-time-checking"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert!(stdout(&o).contains("7 cases: 7 pass, 0 fail, 9 pending"));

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

#[test]
fn spec_mode_applies_the_reviewed_overrides() {
    let o = run(&["--spec", "--quiet"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("96 cases"), "{out}");
    assert!(
        out.contains(
            "runs:      normative 0 pass, 6 fail, 65 pending | legacy 0 pass, 0 fail, 2 pending"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "all items: normative 145 pass, 22 fail, 93 pending | legacy 8 pass, 0 fail, 2 pending"
        ),
        "{out}"
    );
    assert!(
        out.contains("runs moved unchanged to split fixtures: normative 39, legacy 7"),
        "{out}"
    );
    assert!(
        out.contains(
            "runs superseded by a static rejection (not executed): normative 2, legacy 20"
        ),
        "{out}"
    );
    assert!(out.contains("FAIL (normative mismatches)"), "{out}");

    // An overridden case passes where reference mode fails it.
    let o = run(&["--spec", "checker/missing-ok", "checker/unused-result-warning"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert_eq!(run(&["checker/missing-ok"]).status.code(), Some(1));

    // --both runs both and reports both.
    let o = run(&["--both", "--quiet", "checker/missing-ok"]);
    assert_eq!(o.status.code(), Some(1));
    let out = stdout(&o);
    assert!(out.contains("== reference mode") && out.contains("== spec mode"), "{out}");

    // A broken overrides file is malformed input (exit 2), not a quiet pass.
    let dir = std::env::temp_dir().join(format!("telos-spec-{}", std::process::id()));
    fs::create_dir_all(dir.join("cases")).expect("test input");
    fs::write(
        dir.join("overrides.json"),
        r#"{"format":"telos-spec-overrides/1","overrides":[{"case":"checker/arity",
            "basis":"load-time-typing","cite":[],"reason":"","load":"ok"}]}"#,
    )
    .expect("test input");
    let o = run(&["--spec", "--spec-dir", dir.to_str().expect("test input")]);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(o.status.code(), Some(2), "{}", stdout(&o));
    assert!(run(&["--spec", "--extensions"]).status.code() == Some(2));
}
