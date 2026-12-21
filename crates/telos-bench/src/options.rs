//! Command-line options.

use std::path::PathBuf;

pub(crate) const USAGE: &str = "\
usage: telos-bench [OPTIONS] SOURCE...
  SOURCE            a workload .telos file, or a directory of them (bench/vm)
  --cli PATH        the telos binary that compiles workloads (target/release/telos)
  --out DIR         artifacts and latest.json (target/bench/vm)
  --only NAME       run only this workload (repeatable)
  --time SECS       sampling time per workload once --min-runs exist (3)
  --warmup SECS     untimed warm-up runs per workload (0.5)
  --min-runs N      at least N timed runs (5)
  --max-runs N      at most N timed runs (200)
  --run-limit SECS  fail a workload whose single run exceeds this (60)
  --no-steps        skip the untimed step-counting run
  --json PATH       write results here instead of OUT/latest.json
  --baseline PATH   compare CPU medians with an earlier results file
  --wasm            also time each artifact in Node using the runtime-only
                    Wasm build (run from repository root, see mise run bench:wasm)
  --reference       time the runtime's reference tree walker instead of its
                    fast path (the same program and results)
  --profile SECS    no timing: run each selected workload back to back for SECS
                    seconds (attach a sampling profiler)
  --fallbacks       no timing: for each workload, the functions the fast path
                    rejects (by reason) and what left the fast path during one
                    run (delegated nodes, tree-walker calls, machine calls)";

/// Parsed options.
pub(crate) struct Options {
    pub(crate) sources: Vec<PathBuf>,
    pub(crate) cli: PathBuf,
    pub(crate) out: PathBuf,
    pub(crate) only: Vec<String>,
    pub(crate) time: f64,
    pub(crate) warmup: f64,
    pub(crate) min_runs: usize,
    pub(crate) max_runs: usize,
    pub(crate) run_limit: f64,
    pub(crate) steps: bool,
    pub(crate) json: Option<PathBuf>,
    pub(crate) baseline: Option<PathBuf>,
    pub(crate) profile: Option<f64>,
    pub(crate) reference: bool,
    pub(crate) fallbacks: bool,
    pub(crate) wasm: bool,
}

impl Options {
    pub(crate) fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut o = Options {
            sources: Vec::new(),
            cli: PathBuf::from("target/release/telos"),
            out: PathBuf::from("target/bench/vm"),
            only: Vec::new(),
            time: 3.0,
            warmup: 0.5,
            min_runs: 5,
            max_runs: 200,
            run_limit: 60.0,
            steps: true,
            json: None,
            baseline: None,
            profile: None,
            reference: false,
            fallbacks: false,
            wasm: false,
        };
        while let Some(arg) = args.next() {
            let mut value = |flag: &str| args.next().ok_or(format!("{flag} needs a value"));
            match arg.as_str() {
                "--cli" => o.cli = value("--cli")?.into(),
                "--out" => o.out = value("--out")?.into(),
                "--only" => o.only.push(value("--only")?),
                "--time" => o.time = number("--time", &value("--time")?)?,
                "--warmup" => o.warmup = number("--warmup", &value("--warmup")?)?,
                "--min-runs" => o.min_runs = count("--min-runs", &value("--min-runs")?)?,
                "--max-runs" => o.max_runs = count("--max-runs", &value("--max-runs")?)?,
                "--run-limit" => o.run_limit = number("--run-limit", &value("--run-limit")?)?,
                "--no-steps" => o.steps = false,
                "--reference" => o.reference = true,
                "--fallbacks" => o.fallbacks = true,
                "--wasm" => o.wasm = true,
                "--json" => o.json = Some(value("--json")?.into()),
                "--baseline" => o.baseline = Some(value("--baseline")?.into()),
                "--profile" => o.profile = Some(number("--profile", &value("--profile")?)?),
                "-h" | "--help" => return Err("help".to_owned()),
                flag if flag.starts_with('-') => return Err(format!("unknown flag {flag}")),
                _ => o.sources.push(arg.into()),
            }
        }
        if o.wasm && (o.reference || o.fallbacks || o.profile.is_some()) {
            return Err("--wasm cannot be used with --reference, --fallbacks or --profile".into());
        }
        if o.wasm && o.min_runs == 0 {
            return Err(
                "--wasm requires at least one sample per side (--min-runs 1 or more)".into()
            );
        }
        if o.sources.is_empty() {
            return Err("no workload sources given".to_owned());
        }
        if o.max_runs < o.min_runs.max(1) {
            return Err("--max-runs must be at least --min-runs and 1".to_owned());
        }
        std::fs::create_dir_all(&o.out)
            .map_err(|e| format!("cannot create {}: {e}", o.out.display()))?;
        Ok(o)
    }
}

fn number(flag: &str, text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(n) if n.is_finite() && n >= 0.0 => Ok(n),
        _ => Err(format!("{flag} takes a non-negative number of seconds, not {text}")),
    }
}

fn count(flag: &str, text: &str) -> Result<usize, String> {
    text.parse().map_err(|_| format!("{flag} takes a count, not {text}"))
}
