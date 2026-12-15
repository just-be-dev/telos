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
fn lenient_run_passes_with_everything_pending() {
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
}

#[test]
fn strict_run_fails_on_pending_normative_items() {
    let o = run(&["--strict", "machines/"]);
    assert_eq!(o.status.code(), Some(1));
    let out = stdout(&o);
    assert!(out.contains("pend machines/atm"), "{out}");
    assert!(out.contains("pending normative load: parser: load"), "{out}");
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
