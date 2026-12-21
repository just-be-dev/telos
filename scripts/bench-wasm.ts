// One child per workload, invoked by telos-bench --wasm while it holds the
// benchmark lock. The native driver owns workload selection and statistics.
import { readFileSync } from "node:fs";
import { formatValue, TelosWasm } from "../src/wasm/runtime.ts";

interface Job {
  artifact: string;
  entry: string;
  grants: string[];
  expect: string;
  requests: number;
  slice: number;
  limit: number;
  warmup: number;
  time: number;
  minRuns: number;
  maxRuns: number;
}

const job: Job = JSON.parse(process.argv[2] ?? "");
const moduleBytes = readFileSync(
  process.env["TELOS_RUNTIME_WASM"] ?? "target/wasm/telos-runtime.wasm",
);
const runtime = TelosWasm.instantiateSync(moduleBytes);
const initialBytes = runtime.linearMemoryBytes;
const artifact = readFileSync(job.artifact);
const program = runtime.loadArtifact(artifact);
const loadedBytes = runtime.linearMemoryBytes;

// Match native's start, step budget and synchronous Int host. Keep result
// formatting and the correctness check outside the timed region.
function run() {
  const start = process.hrtime.bigint();
  const execution = program.open(job.entry, [], { capabilities: job.grants });
  let requests = 0;
  for (;;) {
    const step = execution.step(job.slice);
    const elapsed = Number(process.hrtime.bigint() - start);
    if (elapsed > job.limit * 1e9) throw new Error("Wasm run limit exceeded");
    if (step.status === "done") {
      const result = formatValue(step.value);
      if (result !== job.expect || requests !== job.requests) {
        throw new Error(
          `Wasm returned ${result} (${requests} requests), expected ${job.expect} (${job.requests} requests)`,
        );
      }
      return elapsed;
    }
    if (step.status === "cancelled") throw new Error("Wasm run cancelled");
    if (step.status === "suspended") {
      const n = step.request.args[0];
      if (typeof n !== "bigint") throw new Error("Expected an Int host argument");
      execution.complete(step.token, n + 1n);
      requests++;
    }
  }
}

run();
const firstRunBytes = runtime.linearMemoryBytes;
const warmStart = performance.now();
let warmupRuns = 0;
do {
  run();
  warmupRuns++;
} while (performance.now() - warmStart < job.warmup * 1000);

const wall: number[] = [];
const start = performance.now();
do {
  wall.push(run());
} while (
  wall.length < job.maxRuns &&
  (wall.length < job.minRuns || performance.now() - start < job.time * 1000)
);
program.dispose();
const handles = runtime.stats();
if (handles.programs || handles.executions || handles.graphs) {
  throw new Error("Wasm retained handles after disposal");
}

console.log(
  JSON.stringify({
    node: process.version,
    v8: process.versions.v8,
    module_bytes: moduleBytes.length,
    warmup_runs: warmupRuns,
    wall_ns: wall,
    linear_memory_bytes: {
      initial: initialBytes,
      loaded: loadedBytes,
      first_run: firstRunBytes,
      final: runtime.linearMemoryBytes,
    },
  }),
);
