//! The machine a run measured on, and a lock so two benchmark runs never overlap.

use std::path::{Path, PathBuf};
use std::process::Command;

/// What was measured where: recorded with every result.
pub(crate) struct Machine {
    pub(crate) cpu: String,
    pub(crate) cores: usize,
    pub(crate) os: String,
    /// The 1-, 5- and 15-minute load averages, where the OS reports them.
    pub(crate) load: Option<[f64; 3]>,
    pub(crate) commit: String,
    pub(crate) dirty: bool,
}

impl Machine {
    pub(crate) fn read() -> Self {
        let cpu = output("sysctl", &["-n", "machdep.cpu.brand_string"])
            .or_else(|| {
                let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
                let line = info.lines().find(|l| l.starts_with("model name"))?;
                Some(line.split_once(':')?.1.trim().to_owned())
            })
            .unwrap_or_else(|| "unknown".to_owned());
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let load = output("sysctl", &["-n", "vm.loadavg"])
            .or_else(|| std::fs::read_to_string("/proc/loadavg").ok())
            .and_then(|text| {
                let nums: Vec<f64> = text
                    .split(|c: char| c.is_whitespace() || c == '{' || c == '}')
                    .filter_map(|t| t.parse().ok())
                    .take(3)
                    .collect();
                Some([*nums.first()?, *nums.get(1)?, *nums.get(2)?])
            });
        let commit = output("git", &["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".to_owned());
        let dirty = output("git", &["status", "--porcelain", "--untracked-files=no"])
            .is_some_and(|s| !s.is_empty());
        Machine {
            cpu,
            cores,
            os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            load,
            commit,
            dirty,
        }
    }

    pub(crate) fn describe(&self) -> String {
        let load =
            self.load.map_or("unknown".to_owned(), |[a, b, c]| format!("{a:.2} {b:.2} {c:.2}"));
        format!(
            "telos-bench: commit {}{}; {} ({} cores, {}); load average {load}",
            short(&self.commit),
            if self.dirty { " (with uncommitted changes)" } else { "" },
            self.cpu,
            self.cores,
            self.os,
        )
    }

    /// A warning when other work competes for the cores (1-minute load average
    /// above half the cores): wall times are then unreliable, CPU times less so.
    pub(crate) fn load_warning(&self) -> Option<String> {
        let [one, _, _] = self.load?;
        #[allow(clippy::cast_precision_loss)]
        let cores = self.cores as f64;
        (one > cores / 2.0).then(|| {
            format!(
                "1-minute load average {one:.1} on {} cores: other work competes with the \
                 benchmark; compare CPU times, and rerun on a quiet machine for a baseline",
                self.cores
            )
        })
    }
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// An exclusive lock file holding this process's id; removed on drop. A lock left by
/// a process that no longer runs is taken over.
pub(crate) struct Lock {
    path: PathBuf,
}

impl Lock {
    pub(crate) fn take(path: &Path) -> Result<Self, String> {
        let pid = std::process::id().to_string();
        for _ in 0..2 {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(mut file) => {
                    use std::io::Write;
                    file.write_all(pid.as_bytes()).map_err(|e| e.to_string())?;
                    return Ok(Lock { path: path.to_owned() });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let holder = std::fs::read_to_string(path).unwrap_or_default();
                    let holder = holder.trim();
                    let alive = !holder.is_empty()
                        && Command::new("kill")
                            .args(["-0", holder])
                            .stderr(std::process::Stdio::null())
                            .status()
                            .is_ok_and(|s| s.success());
                    if alive {
                        return Err(format!(
                            "another benchmark (process {holder}) is running; concurrent runs \
                             disturb each other's timings (lock: {})",
                            path.display()
                        ));
                    }
                    std::fs::remove_file(path).map_err(|e| e.to_string())?;
                }
                Err(e) => return Err(format!("cannot create {}: {e}", path.display())),
            }
        }
        Err(format!("cannot take the lock {}", path.display()))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
