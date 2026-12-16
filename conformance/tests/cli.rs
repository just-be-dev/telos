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

/// The numbers on the summary line that starts with `prefix`, in order, e.g.
/// `[4, 45, 24, 1, 21, 0]` for `runs:      normative 4 pass, 45 fail, 24 pending |
/// legacy 1 pass, 21 fail, 0 pending`. The totals move as the corpus and the crates
/// grow, so tests assert relations and floors on them, and pin individual cases in
/// `tests/runtime.rs` and `tests/check.rs`.
fn counts(out: &str, prefix: &str) -> Vec<u64> {
    let line =
        out.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}: {out}"));
    line[prefix.len()..]
        .split(|c: char| !c.is_ascii_digit())
        .filter(|w| !w.is_empty())
        .map(|w| w.parse().expect("number"))
        .collect()
}

/// `pending by component: parser P, checker C, runtime R` as `[P, C, R]`.
fn pending_by_component(out: &str) -> Vec<u64> {
    counts(out, "pending by component:")
}

#[test]
fn the_core_run_loads_through_the_checker() {
    // Static rejection at load (the spec) differs from the prototype's load-then-fail
    // and opt-in checker, so the lenient run fails; see conformance/README.md.
    let o = run(&["--quiet"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("FAIL (normative mismatches)"), "{out}");
    assert_eq!(pending_by_component(&out)[0], 0, "the parser is complete: {out}");
    // The runtime executes checked programs: some runs pass (`tests/runtime.rs` pins
    // which), and none is pending on the parser.
    let runs = counts(&out, "runs:");
    assert!(runs[0] > 0, "no normative run passes: {out}");

    // Effects, handlers and machines run through the façade: every run of these
    // machine cases passes, with nothing failing or pending.
    let o = run(&["--quiet", "machines/door-complete", "machines/atm"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    let runs = counts(&out, "runs:");
    assert_eq!((runs[1], runs[2]), (0, 0), "{out}");
    assert!(runs[0] >= 10, "{out}");

    // What the checker cannot establish stays pending on it (no core case is
    // incomplete any more; see `incomplete_corpus`).
    let dir = incomplete_corpus("lenient");
    let o = run(&["--cases", dir.to_str().expect("utf-8")]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert_eq!(pending_by_component(&stdout(&o))[1], 1, "{}", stdout(&o));
}

/// A corpus of one program the checker reports incomplete: `x.Get` is checked before
/// `g`, later in the same declaration group, decides `x`'s effect.
fn incomplete_corpus(name: &str) -> PathBuf {
    let dir = temp_dir(name);
    fs::write(
        dir.join("receiver-decided-later.telos"),
        "effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x) {\n    let n = x.Get\n    g(x)\n}\nfn g(y: A) -> Int { f(y) }\n",
    )
    .expect("write");
    fs::write(
        dir.join("receiver-decided-later.json"),
        r#"{ "format": "telos-conformance/1", "title": "t", "source": "receiver-decided-later.telos",
             "tier": "normative", "load": "ok", "runs": [] }"#,
    )
    .expect("write");
    dir
}

#[test]
fn strict_run_fails_on_pending_normative_items() {
    let dir = incomplete_corpus("strict");
    let o = run(&["--strict", "--cases", dir.to_str().expect("utf-8")]);
    assert_eq!(o.status.code(), Some(1));
    let out = stdout(&o);
    assert!(out.contains("pend receiver-decided-later"), "{out}");
    assert!(
        out.contains(
            "pending normative load: checker: semantic load: check incomplete (Cannot tell \
             which effect's Get this selects"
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
    // Every normative case passes; pending programs alone do not fail a run that is
    // not strict.
    let o = run(&["--extensions", "--quiet"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("119 cases"), "{out}");
    assert!(out.contains("pending programs (not cases; never pass): 12"), "{out}");
    assert!(out.contains("\nPASS"), "{out}");

    // The checker gates loading: every load passes and nothing fails.
    let o = run(&["--feature", "load-time-checking"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    // `  load-time-checking   N cases: P pass, F fail, Q pending; ...`
    let [cases, pass, fail, ..] = counts(&out, "  load-time-checking")[..] else { panic!("{out}") };
    assert!(cases > 0 && pass > 0 && fail == 0, "{out}");

    // The negative cases pass; pending programs alone do not fail a run.
    let o = run(&["--feature", "control-transfers", "--negative"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("6 cases"), "{out}");
    assert!(out.contains("pending/control/"), "{out}");

    // Numerics passes whole, even under --strict (provisional: audit decision P9).
    let o = run(&["--strict", "--feature", "numerics"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert!(stdout(&o).contains("6 cases"), "{}", stdout(&o));

    let listed = stdout(&run(&["--list-features"]));
    assert_eq!(listed.lines().count(), 11, "{listed}");
}

/// An extension root whose index lists one `host-protocol` pending program that has no
/// host checks (`ownership/unchecked`), the shipped one with every program checked.
fn unchecked_root() -> telos_conformance::files::TempDir {
    let root = telos_conformance::files::TempDir::new("unchecked").expect("temp dir");
    let shipped = telos_conformance::extensions::default_dir();
    let mut index: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(shipped.join("index.json")).expect("index"))
            .expect("json");
    let bullet = index["bullets"]
        .as_array_mut()
        .and_then(|b| b.iter_mut().find(|b| b["id"] == "coverage-ownership"))
        .expect("bullet");
    bullet["positive"] = serde_json::json!([]);
    bullet["negative"] = serde_json::json!([]);
    bullet["pending"] = serde_json::json!([
        { "id": "ownership/unchecked", "needs": "host-protocol", "gap": "No host checks." }
    ]);
    let bullets = index["bullets"].as_array_mut().expect("bullets");
    bullets.retain(|b| b["id"] == "coverage-ownership");
    fs::write(root.path().join("index.json"), index.to_string()).expect("write index");
    fs::create_dir_all(root.path().join("cases")).expect("cases");
    fs::create_dir_all(root.path().join("pending/ownership")).expect("pending");
    fs::write(root.path().join("pending/ownership/unchecked.telos"), "fn main() { 1 }\n")
        .expect("write program");
    root
}

#[test]
fn strict_extension_runs_fail_while_cases_or_programs_are_pending() {
    // A pending program without host checks alone fails a strict run.
    let root = unchecked_root();
    let dir = root.path().to_str().expect("utf-8");
    let o = run(&["--strict", "--extensions", "--cases", dir]);
    assert_eq!(o.status.code(), Some(1), "{}{}", stdout(&o), String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("pending programs remain"), "{}", stdout(&o));
}

#[test]
fn pending_durability_programs_run_as_host_checks() {
    // Every documented replay scenario passes, so a strict run of the program passes
    // although it selects no case.
    let o = run(&["--strict", "--feature", "concurrency-cleanup-durability", "durability/replay"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("host pass    durability/replay#D2"), "{out}");
    assert!(out.contains("[host checks: pass]"), "{out}");

    // One scenario by `program#scenario`.
    let o = run(&["--strict", "--extensions", "durability/replay#D4"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(out.contains("durability/replay#D4") && !out.contains("#D2"), "{out}");

    // Forced collection is a hook JournalHost provides: the program passes strict.
    let o = run(&["--strict", "--extensions", "durability/collection-independence"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));

    // Cleanup after a cancel is a hook JournalHost provides: worker loss passes strict.
    let o = run(&["--strict", "--extensions", "durability/worker-loss"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));

    // So do the File capability (real files), the recursion limit and the task
    // programs (several outstanding requests, withdrawals, selective waiting).
    for program in [
        "cleanup/file-open",
        "control/recursion-limit",
        "concurrency/fail-fast",
        "concurrency/scheduling-order",
        "concurrency/selective-waiting",
    ] {
        let o = run(&["--strict", "--extensions", program]);
        assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    }

    // The runtime discharges Heap: the counter-aliases program passes strict.
    let o = run(&["--strict", "--extensions", "ownership/heap-counter-aliases"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert!(stdout(&o).contains("host pass    ownership/heap-counter-aliases#discharged"));

    // A pending program without host checks keeps --strict failing, and says so as JSON.
    let root = unchecked_root();
    let dir = root.path().to_str().expect("utf-8");
    let o = run(&["--strict", "--json", "--extensions", "--cases", dir]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    let json: serde_json::Value = serde_json::from_slice(&o.stdout).expect("json");
    assert_eq!(json["format"], "telos-conformance-extensions-report/1");
    assert_eq!(json["verdict"], "fail");
    assert_eq!(json["host_checks"].as_array().map(Vec::len), Some(0));
    assert_eq!(json["pending_programs"][0]["state"], "pending");
    assert_eq!(json["pending_programs"][0]["host_checked"], false);

    // --json is for the extension corpus.
    assert_eq!(run(&["--json"]).status.code(), Some(2));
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
    let o = run(&["--spec", "--strict", "--quiet"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    assert_eq!(pending_by_component(&out)[0], 0, "{out}");
    assert!(counts(&out, "runs:")[0] > 0, "no normative run passes: {out}");
    assert!(counts(&out, "spec overrides applied:")[0] > 0, "{out}");
    let moved = counts(&out, "runs moved unchanged to split fixtures:");
    let superseded = counts(&out, "runs superseded by a static rejection (not executed):");
    assert!(moved.iter().sum::<u64>() > 0 && superseded.iter().sum::<u64>() > 0, "{out}");
    // Every normative item passes: no mismatch and nothing pending.
    let items = counts(&out, "all items:");
    assert_eq!((items[1], items[2]), (0, 0), "{out}");
    assert!(out.ends_with("PASS\n"), "{out}");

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
