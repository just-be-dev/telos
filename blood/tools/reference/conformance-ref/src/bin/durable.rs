//! The Rust reference for blood/conformance/durable_dump.blood: same arguments, same output lines.
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use telos_conformance::JournalHost;
use telos_conformance::host::{self, HostAdapter, Observed, ScenarioInput};

fn main() {
    // A scenario that panics fails, as in `host::run_checks`; its message is the detail.
    std::panic::set_hook(Box::new(|_| {}));
    let list = std::env::args().nth(1).expect("usage: durable LIST");
    let mut out = std::io::stdout().lock();
    for line in std::fs::read_to_string(list).expect("list").lines() {
        let part: Vec<&str> = line.split('\t').collect();
        let source = std::fs::read_to_string(part[1]).expect("source");
        writeln!(out, "= {}", part[1]).expect("writes");
        for scenario in host::check_for(part[0]).expect("a pending program").scenarios {
            let input = ScenarioInput { program: part[0], source: &source, scenario, pending_dir: Path::new(part[2]) };
            let o = catch_unwind(AssertUnwindSafe(|| JournalHost.run(&input))).unwrap_or_else(|_| Observed::fail("panicked"));
            let detail = o.detail.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t");
            writeln!(out, "{}\t{}\t{}\t{detail}", part[0], scenario.id, o.state.as_str()).expect("writes");
            out.flush().expect("writes");
        }
    }
}
