#!/usr/bin/env bash
# Profile one bench/vm workload with the macOS Time Profiler and attribute the
# samples (scripts/bench-profile.ts): a release build with line tables in
# target/profiling, a dSYM for line attribution, `telos-bench --profile`, then
# self time by cost bucket, subsystem, function and source line.
#   mise run bench:vm:profile WORKLOAD [SECONDS]
# The trace and its summary go to target/bench/profile/WORKLOAD.{trace,txt}.
set -euo pipefail
cd "$(dirname "$0")/.."

workload="${1:?usage: mise run bench:vm:profile WORKLOAD [SECONDS]}"
seconds="${2:-5}"
if ! command -v xctrace >/dev/null; then
  echo "bench:vm:profile needs xctrace (macOS with Xcode). Elsewhere, run" >&2
  echo "  target/profiling/release/telos-bench --profile $seconds --only $workload bench/vm" >&2
  echo "under your sampling profiler (perf record -g, samply record)." >&2
  exit 2
fi

export CARGO_TARGET_DIR="$PWD/target/profiling"
export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
cargo build --release --locked -p telos-cli -p telos-bench
bin="$CARGO_TARGET_DIR/release"
dsymutil "$bin/telos-bench"

out="$PWD/target/bench/profile"
mkdir -p "$out"
rm -rf "$out/$workload.trace"
xctrace record --quiet --template 'Time Profiler' --output "$out/$workload.trace" --launch -- \
  "$bin/telos-bench" --cli "$bin/telos" --out "$out" --profile "$seconds" --only "$workload" \
  "$PWD/bench/vm"
node scripts/bench-profile.ts "$out/$workload.trace" --lines | tee "$out/$workload.txt"
echo "summary: $out/$workload.txt (open the trace in Instruments: open $out/$workload.trace)"
