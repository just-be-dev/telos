//! `telos-bench`: how fast the Telos VM executes scripts, measured apart from
//! compilation and loading. Run it through `mise run bench:vm` (see `bench/README.md`).
//!
//! For each workload (a `.telos` file whose header comments give its expected
//! result, see [`workload`]) it
//!
//! 1. compiles the script once with the release `telos compile` (timed, but a
//!    one-shot figure that includes process start-up);
//! 2. loads the artifact with the runtime alone ([`telos_embed::Program::load`]),
//!    timed over repeated loads;
//! 3. runs the entry once and checks the result against the expectation, then once
//!    more one evaluation step at a time to count steps (untimed);
//! 4. times warm, repeated executions of the same loaded program: each sample is
//!    `start` plus stepping to the result, answering host requests in-process. A
//!    sample is not timed through a compile or load.
//!
//! Every sample records CPU time (user + system, the comparison figure) and wall time.
//! Sampling stops after `--time` seconds per workload once `--min-runs` samples exist,
//! or at `--max-runs`; a run longer than `--run-limit` aborts its workload.

mod alloc;
mod cpu;
mod options;
mod report;
mod system;
mod wasm;
mod workload;

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use telos_embed::{CallError, Execution, HostValue, Program, Progress};

use crate::options::Options;
use crate::report::{Measured, Stats};
use crate::workload::Workload;

/// Counts the heap traffic of each workload's untimed verification run.
#[global_allocator]
static ALLOCATOR: alloc::Counted = alloc::Counted;

/// Evaluation steps per [`Execution::step`] in a timed run, as the CLI's slice; the
/// slice only bounds how long the run goes between time-limit checks.
const SLICE: u64 = 1 << 20;

fn main() -> ExitCode {
    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("telos-bench: {message}\n\n{}", options::USAGE);
            return ExitCode::from(2);
        }
    };
    // One lock per machine (the temporary directory), not per checkout: benchmark runs
    // from two worktrees would disturb each other too.
    let _lock = match system::Lock::take(&std::env::temp_dir().join("telos-bench.lock")) {
        Ok(lock) => lock,
        Err(message) => {
            eprintln!("telos-bench: {message}");
            return ExitCode::from(2);
        }
    };
    let workloads = match workload::discover(&options.sources, &options.only) {
        Ok(w) if w.is_empty() => {
            eprintln!("telos-bench: no workloads selected");
            return ExitCode::from(2);
        }
        Ok(w) => w,
        Err(message) => {
            eprintln!("telos-bench: {message}");
            return ExitCode::from(2);
        }
    };
    if let Some(seconds) = options.profile {
        return profile(&options, &workloads, seconds);
    }
    if options.fallbacks {
        return fallbacks(&options, &workloads);
    }
    let machine = system::Machine::read();
    println!("{}", machine.describe());
    if let Some(warning) = machine.load_warning() {
        eprintln!("telos-bench: warning: {warning}");
    }
    let baseline = match options.baseline.as_deref().map(report::Baseline::read).transpose() {
        Ok(b) => b,
        Err(message) => {
            eprintln!("telos-bench: {message}");
            return ExitCode::from(2);
        }
    };
    println!("{}", report::header(baseline.is_some(), options.wasm));
    let mut results = Vec::new();
    let mut failed = false;
    for w in &workloads {
        let result = measure(&options, w);
        if result.error.is_some() {
            failed = true;
        }
        println!("{}", report::row(&result, baseline.as_ref()));
        results.push(result);
    }
    let machine_after = system::Machine::read();
    for r in &results {
        if let Some(e) = &r.error {
            eprintln!("telos-bench: {}: {e}", r.name);
        }
    }
    if let Some(warning) = machine_after.load_warning() {
        eprintln!("telos-bench: warning at the end: {warning}");
    }
    if let Some(baseline) = &baseline {
        println!("{}", report::summary(&results, baseline));
    }
    let json = report::json(&options, &machine, &machine_after, &results);
    let path = options.json.clone().unwrap_or_else(|| options.out.join("latest.json"));
    match std::fs::write(&path, json) {
        Ok(()) => println!("results: {}", path.display()),
        Err(e) => eprintln!("telos-bench: cannot write {}: {e}", path.display()),
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// Compile, load, verify and time one workload.
fn measure(options: &Options, w: &Workload) -> Measured {
    let mut m = Measured::new(w);
    let artifact = options.out.join(format!("{}.telosc", w.name));
    let compile = match compile(&options.cli, &w.source, &artifact) {
        Ok(d) => d,
        Err(e) => return m.failed(e),
    };
    m.compile = Some(compile);
    let bytes = match std::fs::read(&artifact) {
        Ok(b) => b,
        Err(e) => return m.failed(format!("cannot read {}: {e}", artifact.display())),
    };
    m.artifact_bytes = bytes.len();
    let program = match Program::load(&bytes) {
        Ok(p) if options.reference => p.reference(),
        Ok(p) => p,
        Err(e) => return m.failed(format!("load: {e:?}")),
    };
    m.load = Some(sample_load(&bytes));

    // Verify the result and count its heap traffic, then count steps, before any
    // timing.
    let limit = Duration::from_secs_f64(options.run_limit);
    let (outcome, traffic) = alloc::count(|| run(&program, w, SLICE, limit));
    match outcome {
        Ok(outcome) => {
            m.traffic = Some(traffic);
            let got = outcome.value.to_string();
            if got != w.expect {
                return m.failed(format!("expected {} but got {got}", w.expect));
            }
            m.result = got;
            m.collections = outcome.collections;
            m.requests = outcome.requests;
        }
        Err(e) => return m.failed(e),
    }
    if options.steps {
        match run(&program, w, 1, limit) {
            Ok(outcome) => m.steps = Some(outcome.steps),
            Err(e) => return m.failed(format!("counting steps: {e}")),
        }
    }

    // Warm up, then sample.
    let warm_until = Instant::now() + Duration::from_secs_f64(options.warmup);
    let mut warm = 0;
    while warm < 1 || Instant::now() < warm_until {
        if let Err(e) = run(&program, w, SLICE, limit) {
            return m.failed(e);
        }
        warm += 1;
    }
    m.warmup_runs = warm;
    let budget = Duration::from_secs_f64(options.time);
    let began = Instant::now();
    let mut cpu = Vec::new();
    let mut wall = Vec::new();
    while wall.len() < options.max_runs
        && (wall.len() < options.min_runs || began.elapsed() < budget)
    {
        let c0 = cpu::used();
        let t0 = Instant::now();
        let outcome = run(&program, w, SLICE, limit);
        let elapsed = t0.elapsed();
        let c1 = cpu::used();
        if let Err(e) = outcome {
            return m.failed(e);
        }
        wall.push(elapsed);
        if let (Some(a), Some(b)) = (c0, c1) {
            cpu.push(b.saturating_sub(a));
        }
    }
    if options.wasm {
        match wasm::measure(options, w, &artifact, m.requests) {
            Ok(measured) => m.wasm = Some(measured),
            Err(e) => return m.failed(e),
        }
    }
    m.wall = Stats::of(&wall);
    m.cpu = Stats::of(&cpu);
    m
}

/// What one run produced.
struct Outcome {
    value: HostValue,
    steps: u64,
    collections: u64,
    requests: u64,
}

/// Run `w`'s entry once on `program`, stepping `slice` steps at a time and answering
/// each host request with its first Int argument plus one.
fn run(program: &Program, w: &Workload, slice: u64, limit: Duration) -> Result<Outcome, String> {
    let grants: Vec<&str> = w.grants.iter().map(String::as_str).collect();
    let began = Instant::now();
    let mut execution = program.start(&w.entry, &[], &grants).map_err(|e| describe(&e))?;
    let mut steps = 0;
    let mut requests = 0;
    loop {
        let progress = execution.step(slice).map_err(|e| describe(&e))?;
        match progress {
            Progress::Done(value) => {
                return Ok(Outcome {
                    value,
                    steps: steps + if slice == 1 { 1 } else { 0 },
                    collections: execution.collections(),
                    requests,
                });
            }
            Progress::Paused => steps += slice,
            Progress::Cancelled => return Err("the run was cancelled".to_owned()),
            Progress::Suspended(s) => {
                requests += 1;
                answer(&mut execution, &s.request.args, s.token)?;
            }
        }
        if began.elapsed() > limit {
            return Err(format!("a run took longer than the {}s run limit", limit.as_secs_f64()));
        }
    }
}

/// The benchmark host: every operation answers its first Int argument plus one.
fn answer(
    execution: &mut Execution,
    args: &[HostValue],
    token: telos_embed::Token,
) -> Result<(), String> {
    let Some(HostValue::Int(n)) = args.first() else {
        return Err("the benchmark host answers operations whose first argument is an Int".into());
    };
    let n = n.to_i64().ok_or("host argument out of range")?;
    execution.complete(token, &HostValue::int(n + 1)).map_err(|e| describe(&e))
}

fn describe(e: &CallError) -> String {
    let d = e.diagnostic();
    format!("{}: {}", d.code, d.message)
}

/// Median time of `Program::load` over repeated loads of `bytes`.
fn sample_load(bytes: &[u8]) -> Duration {
    let began = Instant::now();
    let mut times = Vec::new();
    while times.len() < 5 || (times.len() < 200 && began.elapsed() < Duration::from_millis(300)) {
        let t = Instant::now();
        let program = Program::load(bytes);
        times.push(t.elapsed());
        drop(program);
    }
    Stats::of(&times).map_or(Duration::ZERO, |s| s.median)
}

/// Compile `source` to `artifact` with the release CLI; the wall time of the process.
fn compile(cli: &Path, source: &Path, artifact: &Path) -> Result<Duration, String> {
    let t = Instant::now();
    let output = std::process::Command::new(cli)
        .arg("compile")
        .arg(source)
        .arg("--out")
        .arg(artifact)
        .output()
        .map_err(|e| format!("cannot run {}: {e}", cli.display()))?;
    let elapsed = t.elapsed();
    if !output.status.success() {
        return Err(format!(
            "telos compile failed:\n{}",
            String::from_utf8_lossy(&output.stderr).trim_end()
        ));
    }
    Ok(elapsed)
}

/// `--fallbacks`: what leaves the fast path, statically (rejected functions) and in
/// one run of each workload (counted by the runtime's `fast_stats`).
fn fallbacks(options: &Options, workloads: &[Workload]) -> ExitCode {
    let limit = Duration::from_secs_f64(options.run_limit);
    for w in workloads {
        let artifact = options.out.join(format!("{}.telosc", w.name));
        if let Err(e) = compile(&options.cli, &w.source, &artifact) {
            eprintln!("telos-bench: {}: {e}", w.name);
            return ExitCode::FAILURE;
        }
        let program = match std::fs::read(&artifact)
            .map_err(|e| e.to_string())
            .and_then(|b| Program::load(&b).map_err(|e| format!("load: {e:?}")))
            .map(|p| if options.reference { p.reference() } else { p })
        {
            Ok(p) => p,
            Err(e) => {
                eprintln!("telos-bench: {}: {e}", w.name);
                return ExitCode::FAILURE;
            }
        };
        let (compiled, total) = program.fast_coverage();
        println!("{}: {compiled}/{total} functions compiled", w.name);
        for (why, n) in program.fast_rejections() {
            println!("  rejected {n:>4}  {why}");
        }
        telos_embed::fast_stats::begin();
        let outcome = run(&program, w, SLICE, limit);
        let counts = telos_embed::fast_stats::end();
        if let Err(e) = outcome {
            eprintln!("telos-bench: {}: {e}", w.name);
            return ExitCode::FAILURE;
        }
        let mut counts = counts;
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (what, n) in counts {
            println!("  run {n:>10}  {what}");
        }
    }
    ExitCode::SUCCESS
}

/// `--profile SECONDS`: run each selected workload's entry back to back for about
/// `seconds`, without timing, for a sampling profiler attached to this process.
fn profile(options: &Options, workloads: &[Workload], seconds: f64) -> ExitCode {
    let limit = Duration::from_secs_f64(options.run_limit);
    for w in workloads {
        let artifact = options.out.join(format!("{}.telosc", w.name));
        if let Err(e) = compile(&options.cli, &w.source, &artifact) {
            eprintln!("telos-bench: {}: {e}", w.name);
            return ExitCode::FAILURE;
        }
        let program = match std::fs::read(&artifact)
            .map_err(|e| e.to_string())
            .and_then(|b| Program::load(&b).map_err(|e| format!("load: {e:?}")))
            .map(|p| if options.reference { p.reference() } else { p })
        {
            Ok(p) => p,
            Err(e) => {
                eprintln!("telos-bench: {}: {e}", w.name);
                return ExitCode::FAILURE;
            }
        };
        let until = Instant::now() + Duration::from_secs_f64(seconds);
        let mut runs = 0u64;
        while runs == 0 || Instant::now() < until {
            if let Err(e) = run(&program, w, SLICE, limit) {
                eprintln!("telos-bench: {}: {e}", w.name);
                return ExitCode::FAILURE;
            }
            runs += 1;
        }
        println!("{}: {runs} runs", w.name);
    }
    ExitCode::SUCCESS
}
