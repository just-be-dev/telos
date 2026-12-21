//! Statistics, the results table, the JSON results file and baseline comparison.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::alloc::Traffic;
use crate::options::Options;
use crate::system::Machine;
use crate::wasm::Wasm;
use crate::workload::Workload;

/// Summary of one set of samples.
#[derive(Clone, Copy)]
pub(crate) struct Stats {
    pub(crate) runs: usize,
    pub(crate) median: Duration,
    pub(crate) min: Duration,
    pub(crate) max: Duration,
    /// Median absolute deviation from the median, as a fraction of the median.
    pub(crate) mad: f64,
}

impl Stats {
    pub(crate) fn of(samples: &[Duration]) -> Option<Self> {
        let mut sorted = samples.to_vec();
        sorted.sort();
        let median = middle(&sorted)?;
        let mut deviations: Vec<Duration> = sorted.iter().map(|d| d.abs_diff(median)).collect();
        deviations.sort();
        let mad = middle(&deviations).unwrap_or_default();
        Some(Stats {
            runs: sorted.len(),
            median,
            min: *sorted.first()?,
            max: *sorted.last()?,
            mad: if median.is_zero() { 0.0 } else { mad.as_secs_f64() / median.as_secs_f64() },
        })
    }
}

fn middle(sorted: &[Duration]) -> Option<Duration> {
    let n = sorted.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(sorted[n / 2]),
        _ => Some((sorted[n / 2 - 1] + sorted[n / 2]) / 2),
    }
}

/// Everything measured for one workload.
pub(crate) struct Measured {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) result: String,
    pub(crate) error: Option<String>,
    pub(crate) compile: Option<Duration>,
    pub(crate) artifact_bytes: usize,
    pub(crate) load: Option<Duration>,
    pub(crate) steps: Option<u64>,
    pub(crate) collections: u64,
    pub(crate) requests: u64,
    /// The verification run's heap traffic.
    pub(crate) traffic: Option<Traffic>,
    pub(crate) warmup_runs: usize,
    pub(crate) cpu: Option<Stats>,
    pub(crate) wall: Option<Stats>,
    pub(crate) wasm: Option<Wasm>,
}

impl Measured {
    pub(crate) fn new(w: &Workload) -> Self {
        Measured {
            name: w.name.clone(),
            kind: w.kind.clone(),
            result: String::new(),
            error: None,
            compile: None,
            artifact_bytes: 0,
            load: None,
            steps: None,
            collections: 0,
            requests: 0,
            traffic: None,
            warmup_runs: 0,
            cpu: None,
            wall: None,
            wasm: None,
        }
    }

    pub(crate) fn failed(mut self, error: impl Into<String>) -> Self {
        self.error = Some(error.into());
        self
    }

    /// The comparison figure: the CPU median, or the wall median where CPU time
    /// cannot be read.
    fn figure(&self) -> Option<Duration> {
        self.cpu.or(self.wall).map(|s| s.median)
    }
}

fn ms(d: Duration) -> String {
    format!("{:.3}", d.as_secs_f64() * 1e3)
}

pub(crate) fn header(compare: bool, wasm: bool) -> String {
    let mut h = format!(
        "{:<15}{:<10}{:>5}{:>12}{:>7}{:>12}{:>12}{:>10}{:>10}{:>13}{:>9}{:>6}{:>11}{:>10}",
        "workload",
        "kind",
        "runs",
        "cpu ms",
        "±mad",
        "wall ms",
        "min ms",
        "load µs",
        "comp ms",
        "steps",
        "ns/step",
        "gcs",
        "allocs",
        "peak KB"
    );
    if wasm {
        h.push_str(&format!("{:>8}{:>12}{:>7}{:>12}", "W runs", "Wasm ms", "±mad", "Wasm/native"));
    }
    if compare {
        h.push_str(&format!("{:>11}", "vs base"));
    }
    h
}

pub(crate) fn row(m: &Measured, baseline: Option<&Baseline>) -> String {
    if m.error.is_some() {
        return format!("{:<15}{:<10} FAILED (see below)", m.name, m.kind);
    }
    let cpu = m.cpu.or(m.wall);
    let ns_per_step = match (m.figure(), m.steps) {
        (Some(t), Some(s)) if s > 0 => {
            #[allow(clippy::cast_precision_loss)]
            let s = s as f64;
            format!("{:.1}", t.as_secs_f64() * 1e9 / s)
        }
        _ => "-".to_owned(),
    };
    let mut r = format!(
        "{:<15}{:<10}{:>5}{:>12}{:>6.1}%{:>12}{:>12}{:>10.1}{:>10.1}{:>13}{:>9}{:>6}{:>11}{:>10}",
        m.name,
        m.kind,
        cpu.map_or(0, |s| s.runs),
        cpu.map_or("-".to_owned(), |s| ms(s.median)),
        cpu.map_or(0.0, |s| s.mad * 100.0),
        m.wall.map_or("-".to_owned(), |s| ms(s.median)),
        cpu.map_or("-".to_owned(), |s| ms(s.min)),
        m.load.map_or(0.0, |d| d.as_secs_f64() * 1e6),
        m.compile.map_or(0.0, |d| d.as_secs_f64() * 1e3),
        m.steps.map_or("-".to_owned(), |s| s.to_string()),
        ns_per_step,
        m.collections,
        m.traffic.map_or("-".to_owned(), |t| t.allocs.to_string()),
        m.traffic.map_or("-".to_owned(), |t| format!("{:.0}", t.peak as f64 / 1024.0)),
    );
    if let Some(wasm) = &m.wasm {
        let ratio = match m.wall {
            Some(native) if !native.median.is_zero() => {
                format!("{:.2}×", wasm.wall.median.as_secs_f64() / native.median.as_secs_f64())
            }
            _ => "-".to_owned(),
        };
        r.push_str(&format!(
            "{:>8}{:>12}{:>6.1}%{ratio:>12}",
            wasm.wall.runs,
            ms(wasm.wall.median),
            wasm.wall.mad * 100.0
        ));
    }
    if let Some(b) = baseline {
        r.push_str(&match (b.figures.get(&m.name), m.figure()) {
            (Some(base), Some(now)) if !now.is_zero() => {
                format!("{:>10.2}×", base.as_secs_f64() / now.as_secs_f64())
            }
            _ => format!("{:>11}", "-"),
        });
    }
    r
}

/// The geometric mean speedup over the workloads both runs measured.
pub(crate) fn summary(results: &[Measured], baseline: &Baseline) -> String {
    let ratios: Vec<f64> = results
        .iter()
        .filter_map(|m| {
            let base = baseline.figures.get(&m.name)?;
            let now = m.figure()?;
            (!now.is_zero()).then(|| base.as_secs_f64() / now.as_secs_f64())
        })
        .collect();
    if ratios.is_empty() {
        return "no workload in common with the baseline".to_owned();
    }
    #[allow(clippy::cast_precision_loss)]
    let geomean = (ratios.iter().map(|r| r.ln()).sum::<f64>() / ratios.len() as f64).exp();
    format!(
        "speedup vs baseline {} (CPU medians): geometric mean {geomean:.2}× over {} workloads",
        baseline.commit,
        ratios.len()
    )
}

fn stats_json(s: Option<Stats>) -> Value {
    s.map_or(Value::Null, |s| {
        json!({
            "runs": s.runs,
            "median_ns": s.median.as_nanos() as u64,
            "min_ns": s.min.as_nanos() as u64,
            "max_ns": s.max.as_nanos() as u64,
            "mad_fraction": s.mad,
        })
    })
}

fn machine_json(m: &Machine) -> Value {
    json!({
        "cpu": m.cpu,
        "cores": m.cores,
        "os": m.os,
        "load_average": m.load.map(|l| l.to_vec()),
    })
}

/// The results file: the machine before and after, the settings and every workload.
pub(crate) fn json(
    options: &Options,
    before: &Machine,
    after: &Machine,
    results: &[Measured],
) -> String {
    let workloads: Vec<Value> = results
        .iter()
        .map(|m| {
            let mut entry = json!({
                "name": m.name,
                "kind": m.kind,
                "error": m.error,
                "result": m.result,
                "compile_process_ns": m.compile.map(|d| d.as_nanos() as u64),
                "artifact_bytes": m.artifact_bytes,
                "load_median_ns": m.load.map(|d| d.as_nanos() as u64),
                "steps": m.steps,
                "allocations": m.traffic.map(|t| json!({
                    "count": t.allocs,
                    "bytes": t.bytes,
                    "peak_live_bytes": t.peak,
                })),
                "collections": m.collections,
                "host_requests": m.requests,
                "warmup_runs": m.warmup_runs,
                "cpu": stats_json(m.cpu),
                "wall": stats_json(m.wall),
            });
            if let Some(wasm) = &m.wasm {
                entry["wasm"] = wasm.details.clone();
                entry["wasm"]["wall"] = stats_json(Some(wasm.wall));
            }
            entry
        })
        .collect();
    let doc = json!({
        "format": "telos-bench/1",
        "commit": before.commit,
        "dirty": before.dirty,
        "engine": if options.reference { "reference" } else { "fast" },
        "machine": machine_json(before),
        "load_average_after": after.load.map(|l| l.to_vec()),
        "settings": {
            "time_s": options.time,
            "warmup_s": options.warmup,
            "min_runs": options.min_runs,
            "max_runs": options.max_runs,
        },
        "workloads": workloads,
    });
    let mut text = serde_json::to_string_pretty(&doc).unwrap_or_default();
    text.push('\n');
    text
}

/// An earlier results file: its commit and each workload's comparison figure.
pub(crate) struct Baseline {
    commit: String,
    figures: BTreeMap<String, Duration>,
}

impl Baseline {
    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read baseline {}: {e}", path.display()))?;
        let doc: Value = serde_json::from_str(&text)
            .map_err(|e| format!("baseline {} is not JSON: {e}", path.display()))?;
        let commit = doc["commit"].as_str().unwrap_or("unknown");
        let mut figures = BTreeMap::new();
        for w in doc["workloads"].as_array().into_iter().flatten() {
            let (Some(name), Some(ns)) = (
                w["name"].as_str(),
                w["cpu"]["median_ns"].as_u64().or_else(|| w["wall"]["median_ns"].as_u64()),
            ) else {
                continue;
            };
            figures.insert(name.to_owned(), Duration::from_nanos(ns));
        }
        Ok(Baseline { commit: commit.get(..12).unwrap_or(commit).to_owned(), figures })
    }
}
