// Load and execution cost of the two Wasm modules on the same programs: the full
// module loading source (`load`) and loading the compiled artifact
// (`loadArtifact`), and the runtime-only module loading the artifact. Prints the
// median of repeated samples; a sample, not a benchmark suite (numbers vary by
// machine and Node version).
//   mise run wasm:bench       (or: node scripts/wasm-bench.ts [--no-build])

import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { TelosWasm } from "../src/wasm/runtime.ts";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** The examples sampled, with an entry and its arguments to call repeatedly. */
const PROGRAMS = [
  { example: "approval", entry: "main", args: [] },
  { example: "ranges", entry: "first_square_over", args: [50n] },
] as const;

const LOADS = 200;
const CALLS = 2000;

const median = (xs: Array<number>): number => {
  const sorted = [...xs].sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)] ?? Number.NaN;
};

/** Median milliseconds of `f` over `n` runs, after `n / 10` warm-up runs. */
const sample = (n: number, f: () => void): number => {
  for (let i = 0; i < Math.ceil(n / 10); i++) f();
  const times: Array<number> = [];
  for (let i = 0; i < n; i++) {
    const t = performance.now();
    f();
    times.push(performance.now() - t);
  }
  return median(times);
};

const us = (ms: number): string => `${(ms * 1000).toFixed(1)} µs`.padStart(11);

if (import.meta.main ?? process.argv[1] === fileURLToPath(import.meta.url)) {
  if (!process.argv.includes("--no-build")) {
    for (const flavor of ["full", "runtime"]) {
      execFileSync(join(ROOT, "scripts", "build-wasm.sh"), [flavor], {
        cwd: ROOT,
        stdio: ["ignore", "ignore", "inherit"],
      });
    }
  }
  const fullBytes = readFileSync(join(ROOT, "target/wasm/telos.wasm"));
  const runtimeBytes = readFileSync(join(ROOT, "target/wasm/telos-runtime.wasm"));
  const compileMs = (bytes: Uint8Array): number =>
    sample(20, () => void new WebAssembly.Module(bytes));
  const instantiateMs = (bytes: Uint8Array): number => {
    const module = new WebAssembly.Module(bytes);
    return sample(50, () => void TelosWasm.instantiateSync(module));
  };
  console.log(`node ${process.version}; medians (${LOADS} loads, ${CALLS} calls)`);
  console.log("module          compile      instantiate");
  console.log(`full        ${us(compileMs(fullBytes))}  ${us(instantiateMs(fullBytes))}`);
  console.log(`runtime     ${us(compileMs(runtimeBytes))}  ${us(instantiateMs(runtimeBytes))}`);

  const full = TelosWasm.instantiateSync(fullBytes);
  const runtime = TelosWasm.instantiateSync(runtimeBytes);
  mkdirSync(join(ROOT, "target/artifacts"), { recursive: true });
  console.log("\nprogram    path                         load        call");
  for (const { example, entry, args } of PROGRAMS) {
    const sourcePath = join(ROOT, "examples", `${example}.telos`);
    const artifactPath = join(ROOT, "target/artifacts", `${example}.telosc`);
    execFileSync(
      "cargo",
      [
        "run",
        "-q",
        "--locked",
        "-p",
        "telos-cli",
        "--",
        "compile",
        sourcePath,
        "--out",
        artifactPath,
      ],
      { cwd: ROOT, stdio: ["ignore", "ignore", "inherit"] },
    );
    const source = readFileSync(sourcePath, "utf8");
    const artifact = readFileSync(artifactPath);
    const paths = [
      ["full, source", () => full.load(source)],
      ["full, artifact", () => full.loadArtifact(artifact)],
      ["runtime, artifact", () => runtime.loadArtifact(artifact)],
    ] as const;
    for (const [name, load] of paths) {
      const loadMs = sample(LOADS, () => load().dispose());
      const program = load();
      const callMs = sample(CALLS, () => void program.call(entry, ...args));
      program.dispose();
      console.log(`${example.padEnd(11)}${name.padEnd(25)}${us(loadMs)} ${us(callMs)}`);
    }
    console.log(
      `${"".padEnd(11)}(artifact ${artifact.length} bytes, source ${source.length} bytes)`,
    );
  }
}
