//! The bench/vm workloads, compiled by `telos compile` and run on the runtime's fast
//! path against its reference tree walker: the same requests, cancellations and
//! results under both everyday collection policies and two step budgets.

use std::path::{Path, PathBuf};
use std::process::Command;

use telos::embed::{Execution, HostValue, Program, Progress};
use telos::{Collection, Limits};

/// A workload's header fields: `// entry:` (default `main`) and `// grant:` lines.
fn header(text: &str) -> (String, Vec<String>) {
    let mut entry = "main".to_owned();
    let mut grants = Vec::new();
    for line in text.lines().take_while(|l| l.starts_with("//")) {
        let line = line.trim_start_matches('/').trim();
        if let Some(e) = line.strip_prefix("entry:") {
            entry = e.trim().to_owned();
        } else if let Some(g) = line.strip_prefix("grant:") {
            grants.push(g.trim().to_owned());
        }
    }
    (entry, grants)
}

fn compile(source: &Path, out: &Path) -> Program {
    let status = Command::new(env!("CARGO_BIN_EXE_telos"))
        .args(["compile", &source.display().to_string(), "--out", &out.display().to_string()])
        .status()
        .expect("runs telos");
    assert!(status.success(), "compiles {}", source.display());
    Program::load(&std::fs::read(out).expect("artifact")).expect("loads")
}

/// What the host sees: each request, then the outcome. Answers `n + 1`; cancels at
/// request `cancel_at`.
fn trace(
    p: &Program,
    entry: &str,
    grants: &[&str],
    limits: Limits,
    budget: u64,
    cancel_at: Option<usize>,
) -> Vec<String> {
    let mut seen = Vec::new();
    let mut run: Execution = p.start_with(entry, &[], grants, limits).expect("starts");
    loop {
        match run.step(budget) {
            Ok(Progress::Paused) => {}
            Ok(Progress::Done(v)) => {
                seen.push(format!("done {v}"));
                return seen;
            }
            Ok(Progress::Cancelled) => {
                seen.push("cancelled".into());
                return seen;
            }
            Ok(Progress::Suspended(s)) => {
                let args: Vec<String> = s.request.args.iter().map(ToString::to_string).collect();
                let index = seen.len();
                seen.push(format!("{}.{}({})", s.request.effect, s.request.op, args.join(", ")));
                if Some(index) == cancel_at {
                    run.begin_cancel(s.token).expect("cancels");
                    continue;
                }
                let Some(HostValue::Int(n)) = s.request.args.first() else {
                    panic!("the bench host answers Int operations");
                };
                let n = n.to_i64().expect("small");
                run.complete(s.token, &HostValue::int(n + 1)).expect("completes");
            }
            Err(e) => {
                let d = e.diagnostic();
                seen.push(format!("error {} {} {:?}", d.code, d.message, d.span));
                return seen;
            }
        }
    }
}

#[test]
fn bench_workloads_agree_with_the_reference_engine() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/vm");
    let out = std::env::temp_dir().join(format!("telos-fast-path-{}", std::process::id()));
    std::fs::create_dir_all(&out).expect("temp dir");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("bench/vm")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "telos"))
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 15, "the fifteen bench/vm workloads");
    for path in &paths {
        let name = path.file_stem().and_then(|s| s.to_str()).expect("name");
        let text = std::fs::read_to_string(path).expect("reads");
        let (entry, grants) = header(&text);
        let grants: Vec<&str> = grants.iter().map(String::as_str).collect();
        let fast = compile(path, &out.join(format!("{name}.telosc")));
        let (compiled, total) = fast.fast_coverage();
        assert!(compiled > 0, "{name}: no function of {total} compiled");
        let reference = fast.reference();
        assert_eq!(reference.fast_coverage().0, 0);
        let want = trace(&reference, &entry, &grants, Limits::default(), u64::MAX, None);
        assert!(want.last().is_some_and(|l| l.starts_with("done")), "{name}: {want:?}");
        // `EverySafePoint` collects at every transition: seconds per workload on either
        // engine. The runtime's own fast-path tests run it over small programs.
        for collection in [Collection::Adaptive, Collection::Never] {
            for budget in [u64::MAX, 997] {
                let limits = Limits { collection, ..Limits::default() };
                let got = trace(&fast, &entry, &grants, limits, budget, None);
                assert!(got == want, "{name}: {collection:?}, budget {budget}");
            }
        }
        // Cancelling at the first and a middle request.
        let requests = want.len() - 1;
        for at in [0, requests / 2] {
            if requests == 0 {
                break;
            }
            let want = trace(&reference, &entry, &grants, Limits::default(), 1000, Some(at));
            let got = trace(&fast, &entry, &grants, Limits::default(), 1000, Some(at));
            assert_eq!(got, want, "{name}: cancelled at request {at}");
        }
    }
    let _ = std::fs::remove_dir_all(&out);
}

/// Capturing blocks (spec §8.4) on both engines: every test of test/lang/capture.telos,
/// then one that asks the host from inside a block, answered or cancelled at each request.
#[test]
fn capturing_blocks_agree_with_the_reference_engine() {
    let out = std::env::temp_dir().join(format!("telos-capture-{}", std::process::id()));
    std::fs::create_dir_all(&out).expect("temp dir");
    let suite = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test/lang/capture.telos");
    let text = std::fs::read_to_string(&suite).expect("reads");
    let fast = compile(&suite, &out.join("capture.telosc"));
    let reference = fast.reference();
    let mut compared = 0;
    for entry in text.lines().filter_map(|l| l.strip_prefix("fn test_")?.split_once('(')) {
        agree(&fast, &reference, &format!("test_{}", entry.0), &[], None);
        compared += 1;
    }
    assert!(compared > 10);

    let asking = out.join("asking.telos");
    std::fs::write(&asking, ASKING).expect("writes");
    let fast = compile(&asking, &out.join("asking.telosc"));
    let reference = fast.reference();
    let grants = ["Host"];
    let want = agree(&fast, &reference, "main", &grants, None);
    assert_eq!(want.last().map(String::as_str), Some("done (6, 100, -1, 31)"), "{want:?}");
    for at in 0..want.len() - 1 {
        let want = agree(&fast, &reference, "main", &grants, Some(at));
        // A cancellation is not captured; the open scope is released.
        assert_eq!(want.last().map(String::as_str), Some("cancelled"), "{want:?}");
    }
    let _ = std::fs::remove_dir_all(&out);
}

/// The host answers `n + 1`.
const ASKING: &str = "error Big(n: Int)
effect Host =
    | Ask(n: Int) -> Int
fn ask(n: Int) -> Result<Int, Big> requires Host {
    let a = Host.Ask(n)
    a > 10 ? { Big(a) } ?? { a }
}
fn use(n: Int) -> Int requires Host {
    let r = ({
        let a = bracket(fn { Host.Ask(n) }, fn(_) { let _ = Host.Ask(0) }, fn(x) { ask(x)! })!
        a > 5 ? { return 100 }
        ask(a * 2)!
    })
    match r {
        Ok(v) => v - 1
        Err(Big(n)) ?> n == 12 => -1
        Err(_) => -2
    }
}
fn count() requires Host {
    mut total = 0
    for n in [1, 20, 2, 30] {
        let r = ({
            total += 10
            n == 30 ? { break }
            ask(n)!
        })
        match r {
            Ok(v) => { total += v - 1 }
            Err(Big(_)) => { total -= 12 }
        }
    }
    total
}
fn main() requires Host { (use(1), use(7), use(10), count()) }
";

/// The outcome of `entry`, the same on both engines under every collection policy.
fn agree(
    fast: &Program,
    reference: &Program,
    entry: &str,
    grants: &[&str],
    cancel_at: Option<usize>,
) -> Vec<String> {
    let want = trace(reference, entry, grants, Limits::default(), u64::MAX, cancel_at);
    for collection in [Collection::Adaptive, Collection::Never, Collection::EverySafePoint] {
        for budget in [u64::MAX, 7] {
            let limits = Limits { collection, ..Limits::default() };
            let got = trace(fast, entry, grants, limits, budget, cancel_at);
            assert_eq!(got, want, "{entry}: {collection:?}, budget {budget}, {cancel_at:?}");
        }
    }
    want
}
