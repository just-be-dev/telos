// How fast the native Telos engine runs the bench/vm workloads, apart from compiling and
// loading them. Each workload is compiled once (`telos compile`), then timed by the Blood
// binary telos-bench (blood/cli/bench.blood), which runs it in one process: once to check
// the result against its `// expect:` header, then warm-up runs, then samples of CPU and
// wall time. bench/README.md describes the figures.
//
//   mise run bench:vm                               every workload, a table on stdout
//   mise run bench:vm -- --only fib --only lists    a subset
//   mise run bench:vm -- --baseline FILE            compare with an earlier results file
//   mise run bench:wasm                             each artifact in Node/Wasm too
import { execFileSync, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { availableParallelism, cpus, loadavg, tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { parseArgs } from "node:util";

const ROOT = join(import.meta.dirname, "..");
const TELOS = join(ROOT, "blood/out/telos");
const BENCH = join(ROOT, "blood/out/telos-bench");
/** One benchmark at a time on this machine, in any checkout; bench-lua.ts takes it too. */
const LOCK = join(tmpdir(), "telos-bench.lock");

const USAGE = `usage: node scripts/bench-vm.ts [OPTIONS]
  --dir DIR         the workloads (bench/vm)
  --only NAME       run only this workload (repeatable)
  --time SECS       sampling time per workload once --min-runs exist (3)
  --warmup SECS     untimed warm-up per workload (0.5)
  --min-runs N      at least N timed runs (5)
  --max-runs N      at most N timed runs (200)
  --run-limit SECS  fail a workload that takes longer than this per run (60)
  --json FILE       where to write the results (target/bench/vm/latest.json)
  --baseline FILE   compare CPU medians with an earlier results file
  --wasm            also time each artifact in Node with the runtime-only Wasm module`;

const { values } = parseArgs({
  options: {
    dir: { type: "string", default: join(ROOT, "bench/vm") },
    only: { type: "string", multiple: true, default: [] },
    time: { type: "string", default: "3" },
    warmup: { type: "string", default: "0.5" },
    "min-runs": { type: "string", default: "5" },
    "max-runs": { type: "string", default: "200" },
    "run-limit": { type: "string", default: "60" },
    json: { type: "string" },
    baseline: { type: "string" },
    wasm: { type: "boolean", default: false },
    help: { type: "boolean", short: "h", default: false },
  },
});

function stop(message: string): never {
  console.error(`bench-vm: ${message}`);
  process.exit(1);
}

if (values.help) {
  console.log(USAGE);
  process.exit(0);
}

const number = (flag: "time" | "warmup" | "min-runs" | "max-runs" | "run-limit"): number => {
  const n = Number(values[flag]);
  if (!Number.isFinite(n) || n < 0) stop(`--${flag} takes a number, not ${values[flag]}`);
  return flag.endsWith("-runs") ? Math.floor(n) : n;
};
const settings = {
  time_s: number("time"),
  warmup_s: number("warmup"),
  min_runs: number("min-runs"),
  max_runs: number("max-runs"),
};
const limit = number("run-limit");
if (settings.max_runs < Math.max(settings.min_runs, 1)) {
  stop("--max-runs must be at least --min-runs and 1");
}
const json = values.json ?? join(ROOT, "target/bench", values.wasm ? "wasm" : "vm", "latest.json");

interface Workload {
  readonly name: string;
  readonly file: string;
  readonly kind: string;
  readonly entry: string;
  readonly grants: ReadonlyArray<string>;
  readonly expect: string;
}

function workload(file: string): Workload {
  const headers = new Map<string, Array<string>>();
  for (const line of readFileSync(file, "utf8").split("\n")) {
    if (!line.startsWith("//")) break;
    const [, key, value] = /^\/\/\s*(\w+):\s*(.*)$/.exec(line) ?? [];
    if (key !== undefined && value !== undefined) {
      headers.set(key, [...(headers.get(key) ?? []), value.trim()]);
    }
  }
  const expect = headers.get("expect")?.[0];
  if (expect === undefined) stop(`${file} has no // expect: header`);
  return {
    name: basename(file, ".telos"),
    file,
    kind: headers.get("kind")?.[0] ?? "stress",
    entry: headers.get("entry")?.[0] ?? "main",
    grants: headers.get("grant") ?? [],
    expect,
  };
}

interface Stats {
  readonly runs: number;
  readonly median_ns: number;
  readonly min_ns: number;
  readonly max_ns: number;
  /** Median absolute deviation from the median, as a fraction of it. */
  readonly mad_fraction: number;
}

const middle = (sorted: ReadonlyArray<number>): number => {
  const at = (i: number): number => sorted[i] ?? Number.NaN;
  const n = sorted.length;
  return n % 2 === 1 ? at((n - 1) / 2) : (at(n / 2 - 1) + at(n / 2)) / 2;
};

const statsOf = (samples: ReadonlyArray<number>): Stats => {
  const sorted = [...samples].sort((a, b) => a - b);
  const median = middle(sorted);
  const deviations = sorted.map((s) => Math.abs(s - median)).sort((a, b) => a - b);
  return {
    runs: sorted.length,
    median_ns: median,
    min_ns: sorted[0] ?? Number.NaN,
    max_ns: sorted.at(-1) ?? Number.NaN,
    mad_fraction: median === 0 ? 0 : middle(deviations) / median,
  };
};

/** What telos-bench prints (`Report` in blood/cli/bench.blood). */
interface Report {
  readonly result: string;
  readonly requests: number;
  readonly collections: number;
  readonly load_ns: number;
  readonly warmup_runs: number;
  readonly cpu_ns: ReadonlyArray<number>;
  readonly wall_ns: ReadonlyArray<number>;
  readonly peak_rss_bytes: number | null;
}

/** What scripts/bench-wasm.ts prints, its samples among it. */
interface WasmReport {
  readonly wall_ns: ReadonlyArray<number>;
}

interface Measured {
  readonly name: string;
  readonly kind: string;
  readonly error: string | null;
  readonly result: string;
  readonly artifact_bytes?: number;
  readonly compile_process_ns?: number;
  readonly load_ns?: number;
  readonly collections?: number;
  readonly host_requests?: number;
  readonly peak_rss_bytes?: number | null;
  readonly warmup_runs: number;
  readonly cpu: Stats | null;
  readonly wall: Stats | null;
  readonly wasm?: WasmReport & { readonly wall: Stats };
}

/** Standard output of a program that has to succeed. */
function output(program: string, args: ReadonlyArray<string>, timeout?: number): string {
  const r = spawnSync(program, args, { encoding: "utf8", maxBuffer: 1 << 26, cwd: ROOT, timeout });
  if (r.error !== undefined) throw r.error;
  if (r.status !== 0) throw new Error(r.stderr.trim() || `${basename(program)} exited ${r.status}`);
  return r.stdout;
}

function measure(w: Workload, artifacts: string): Measured {
  const failed = (error: string): Measured => ({
    name: w.name,
    kind: w.kind,
    error,
    result: "",
    warmup_runs: 0,
    cpu: null,
    wall: null,
  });
  try {
    const artifact = join(artifacts, `${w.name}.telosc`);
    const t = process.hrtime.bigint();
    output(TELOS, ["compile", w.file, "--out", artifact]);
    const compiled = Number(process.hrtime.bigint() - t);
    const ms = (s: number): string => String(Math.round(s * 1000));
    const { time_s, warmup_s, min_runs, max_runs } = settings;
    const sampling = [ms(warmup_s), ms(time_s), String(min_runs), String(max_runs)];
    // The first run, a warm-up run and the samples may each reach the limit.
    const patience = (limit * (min_runs + 3) + warmup_s + time_s) * 1000;
    const report: Report = JSON.parse(output(BENCH, [artifact, w.entry, ...sampling], patience));
    if (report.result !== w.expect) {
      return failed(`expected ${w.expect} but got ${report.result}`);
    }
    const measured: Measured = {
      name: w.name,
      kind: w.kind,
      error: null,
      result: report.result,
      artifact_bytes: statSync(artifact).size,
      compile_process_ns: compiled,
      load_ns: report.load_ns,
      collections: report.collections,
      host_requests: report.requests,
      peak_rss_bytes: report.peak_rss_bytes,
      warmup_runs: report.warmup_runs,
      cpu: statsOf(report.cpu_ns),
      wall: statsOf(report.wall_ns),
    };
    if (!values.wasm) return measured;
    const job = {
      artifact,
      entry: w.entry,
      grants: w.grants,
      expect: w.expect,
      requests: report.requests,
      slice: 1 << 20,
      limit,
      warmup: warmup_s,
      time: time_s,
      minRuns: min_runs,
      maxRuns: max_runs,
    };
    const wasm: WasmReport = JSON.parse(
      output(process.execPath, [join(ROOT, "scripts/bench-wasm.ts"), JSON.stringify(job)]),
    );
    return { ...measured, wasm: { ...wasm, wall: statsOf(wasm.wall_ns) } };
  } catch (error) {
    return failed(error instanceof Error ? error.message : String(error));
  }
}

// --- the machine and its lock -------------------------------------------------------

const git = (...args: ReadonlyArray<string>): string => {
  try {
    return execFileSync("git", args, { cwd: ROOT, encoding: "utf8" }).trim();
  } catch {
    return "";
  }
};

const alive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error instanceof Error && "code" in error && error.code === "EPERM";
  }
};

function lock(): void {
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      writeFileSync(LOCK, String(process.pid), { flag: "wx" });
      process.on("exit", () => unlinkSync(LOCK));
      for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => process.exit(1));
      return;
    } catch {
      if (!existsSync(LOCK)) stop(`cannot create ${LOCK}`);
      const holder = Number.parseInt(readFileSync(LOCK, "utf8"), 10);
      if (Number.isInteger(holder) && alive(holder)) {
        stop(`another benchmark (process ${holder}) is running (lock: ${LOCK})`);
      }
      unlinkSync(LOCK);
    }
  }
}

// --- the table ----------------------------------------------------------------------

const ms = (ns: number): string => (ns / 1e6).toFixed(3);
const pct = (f: number): string => `${(100 * f).toFixed(1)}%`;

interface Baseline {
  readonly commit: string;
  readonly figures: ReadonlyMap<string, number>;
}

function readBaseline(path: string): Baseline {
  const doc: { commit?: string; workloads: ReadonlyArray<Pick<Measured, "name" | "cpu">> } =
    JSON.parse(readFileSync(path, "utf8"));
  const figures = doc.workloads.flatMap(({ name, cpu }): Array<[string, number]> =>
    cpu === null ? [] : [[name, cpu.median_ns]],
  );
  return { commit: (doc.commit ?? "unknown").slice(0, 12), figures: new Map(figures) };
}

const HEAD = ["workload", "kind", "runs", "cpu ms", "±mad", "wall ms", "min ms", "load µs"];
const WASM_HEAD = ["W runs", "Wasm ms", "±mad", "Wasm/native"];
const widths = [15, 10, 5, 11, 7, 11, 11, 9, 9, 6, 10, 8, 11, 7, 12];

function row(m: Measured, baseline: Baseline | undefined): ReadonlyArray<string> {
  if (m.cpu === null || m.wall === null) return [m.name, m.kind, " FAILED (see below)"];
  const cells = [
    m.name,
    m.kind,
    String(m.cpu.runs),
    ms(m.cpu.median_ns),
    pct(m.cpu.mad_fraction),
    ms(m.wall.median_ns),
    ms(m.cpu.min_ns),
    ((m.load_ns ?? 0) / 1e3).toFixed(1),
    ms(m.compile_process_ns ?? 0).slice(0, -2),
    String(m.collections),
    ((m.peak_rss_bytes ?? 0) / 1e6).toFixed(1),
  ];
  if (m.wasm !== undefined) {
    const { runs, median_ns, mad_fraction } = m.wasm.wall;
    const ratio = `${(median_ns / m.wall.median_ns).toFixed(2)}×`;
    cells.push(String(runs), ms(median_ns), pct(mad_fraction), ratio);
  }
  const base = baseline?.figures.get(m.name);
  if (baseline !== undefined) {
    cells.push(base === undefined ? "-" : `${(base / m.cpu.median_ns).toFixed(2)}×`);
  }
  return cells;
}

const line = (cells: ReadonlyArray<string>): string =>
  cells.map((c, i) => (i < 2 ? c.padEnd(widths[i] ?? 11) : c.padStart(widths[i] ?? 11))).join("");

// --- main ---------------------------------------------------------------------------

for (const binary of [TELOS, BENCH]) {
  if (!existsSync(binary)) stop(`${binary} is missing: run \`mise run bench:vm\``);
}
const all = readdirSync(values.dir)
  .filter((f) => f.endsWith(".telos"))
  .sort()
  .map((f) => workload(join(values.dir, f)));
for (const name of values.only) {
  if (!all.some((w) => w.name === name)) stop(`no workload named ${name}`);
}
const chosen = values.only.length === 0 ? all : all.filter((w) => values.only.includes(w.name));
const baseline = values.baseline === undefined ? undefined : readBaseline(values.baseline);
lock();

const commit = git("rev-parse", "HEAD") || "unknown";
const dirty = git("status", "--porcelain", "--untracked-files=no") !== "";
const cores = availableParallelism();
const machine = {
  cpu: cpus()[0]?.model ?? "unknown",
  cores,
  os: `${process.platform} ${process.arch}`,
  load_average: loadavg(),
};
const loads = (l: ReadonlyArray<number>): string => l.map((x) => x.toFixed(2)).join(" ");
console.log(
  `bench-vm: commit ${commit.slice(0, 12)}${dirty ? " (with uncommitted changes)" : ""}; ` +
    `${machine.cpu} (${cores} cores, ${machine.os}); load average ${loads(machine.load_average)}`,
);
if ((machine.load_average[0] ?? 0) > cores / 2) {
  console.log("warning: other work competes with the benchmark; compare CPU times only");
}
console.log(
  line([
    ...HEAD,
    "comp ms",
    "gcs",
    "peak MB",
    ...(values.wasm ? WASM_HEAD : []),
    ...(baseline === undefined ? [] : ["vs base"]),
  ]),
);

const artifacts = dirname(json);
mkdirSync(artifacts, { recursive: true });
const results: Array<Measured> = [];
for (const w of chosen) {
  const m = measure(w, artifacts);
  results.push(m);
  console.log(line(row(m, baseline)));
}

if (baseline !== undefined) {
  const ratios = results.flatMap((m) => {
    const base = baseline.figures.get(m.name);
    return base === undefined || m.cpu === null ? [] : [base / m.cpu.median_ns];
  });
  const mean = Math.exp(ratios.reduce((s, r) => s + Math.log(r), 0) / ratios.length);
  console.log(
    ratios.length === 0
      ? "no workload in common with the baseline"
      : `speedup over ${baseline.commit} (CPU medians): geometric mean ${mean.toFixed(2)}× over ${ratios.length} workloads`,
  );
}

const doc = {
  format: "telos-bench/2",
  commit,
  dirty,
  machine,
  load_average_after: loadavg(),
  settings,
  workloads: results,
};
writeFileSync(json, `${JSON.stringify(doc, null, 2)}\n`);
console.log(`results: ${json}`);
for (const { name, error } of results) {
  if (error !== null) {
    console.error(`${name}: ${error}`);
    process.exitCode = 1;
  }
}
