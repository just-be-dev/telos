//! Run the same artifact under the runtime-only Wasm build, still holding the
//! native benchmark's lock. Each workload gets its own process and linear memory.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use crate::options::Options;
use crate::report::Stats;
use crate::workload::Workload;

pub(crate) struct Wasm {
    pub(crate) wall: Stats,
    pub(crate) details: Value,
}

pub(crate) fn measure(
    options: &Options,
    workload: &Workload,
    artifact: &Path,
    requests: u64,
) -> Result<Wasm, String> {
    let job = json!({
        "artifact": artifact,
        "entry": workload.entry,
        "grants": workload.grants,
        "expect": workload.expect,
        "requests": requests,
        "slice": crate::SLICE,
        "limit": options.run_limit,
        "warmup": options.warmup,
        "time": options.time,
        "minRuns": options.min_runs,
        "maxRuns": options.max_runs,
    });
    let output = Command::new("node")
        .arg("scripts/bench-wasm.ts")
        .arg(job.to_string())
        .output()
        .map_err(|e| format!("cannot run node: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Wasm benchmark failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim_end()
        ));
    }
    let details: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("cannot read Wasm benchmark results: {e}"))?;
    let samples: Vec<u64> = serde_json::from_value(details["wall_ns"].clone())
        .map_err(|e| format!("invalid Wasm wall samples: {e}"))?;
    let times: Vec<_> = samples.into_iter().map(Duration::from_nanos).collect();
    let wall = Stats::of(&times).ok_or("missing Wasm timings")?;
    Ok(Wasm { wall, details })
}
