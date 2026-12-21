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
