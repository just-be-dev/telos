// Telos against stock PUC Lua on the bench/vm workloads: each workload's Telos
// original timed by telos-bench, and its Lua port (bench/lua/NAME.lua) timed by
// bench/lua/harness.lua under the same rules (compile and load excluded, result
// checked against the same `// expect:` header, same warm-up, sample count and time
// budget, process CPU time per execution, median and median absolute deviation).
//
//   mise run bench:lua                         all workloads with a Lua port
//   mise run bench:lua -- --only fib           a subset (repeatable)
//   mise run bench:lua -- --check              check every port's result once, untimed,
//                                              and that a wrong result fails the check
//   node scripts/bench-lua.ts --help           every option
//
// Workloads run one at a time, Telos then Lua, so a drift in machine load touches
// both sides of a ratio alike; the whole pass repeats --rounds times (3), and each
// side reports the median of its round medians, so a burst of other work in one
// round does not decide the ratio. Neither side overlaps another benchmark: telos-bench
// takes the machine-wide lock file itself, and this script holds the same lock while
// Lua runs. Results go to target/bench/lua/latest.json (or --json FILE).

import { spawnSync } from "node:child_process";
import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  unlinkSync,
  writeFileSync,
  writeSync,
} from "node:fs";
import { cpus, loadavg, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";

const ROOT = resolve(import.meta.dirname, "..");
const VM_DIR = join(ROOT, "bench/vm");
const LUA_DIR = join(ROOT, "bench/lua");
const HARNESS = join(LUA_DIR, "harness.lua");
const TELOS_BENCH = join(ROOT, "target/release/telos-bench");
const LOCK = join(tmpdir(), "telos-bench.lock");

class BenchError extends Schema.TaggedError<BenchError, { readonly brand: unique symbol }>()(
  "BenchLua.BenchError",
  { message: Schema.String },
) {}

const fail = (message: string) => Effect.fail(new BenchError({ message }));

// --- options ----------------------------------------------------------------------

interface Options {
  readonly only: ReadonlyArray<string>;
  readonly time: number;
  readonly warmup: number;
  readonly minRuns: number;
  readonly maxRuns: number;
  readonly json: string;
  readonly lua: string;
  readonly check: boolean;
  readonly reference: boolean;
  readonly wait: number;
  readonly rounds: number;
}

const USAGE = `usage: node scripts/bench-lua.ts [OPTIONS]
  --only NAME       run only this workload (repeatable)
  --time SECS       sampling time per workload and side, after --min-runs (3)
  --warmup SECS     untimed warm-up per workload and side (0.5)
  --min-runs N      at least N samples per side (5)
  --max-runs N      at most N samples per side (200)
  --json FILE       where to write the results (target/bench/lua/latest.json)
  --lua PATH        the Lua interpreter (lua on PATH; mise puts the pinned one there)
  --rounds N        repeat the Telos-then-Lua pass over the workloads N times (3)
  --wait SECS       how long to wait for another benchmark to finish (600)
  --reference       time Telos's reference tree walker instead of its fast path
                    (telos-bench --reference)
  --check           run each port once and check its result, and check that a
                    wrong result fails; no timing`;

const parseOptions = (args: ReadonlyArray<string>): Effect.Effect<Options, BenchError> =>
  Effect.gen(function* () {
    const only: Array<string> = [];
    let time = 3;
    let warmup = 0.5;
    let minRuns = 5;
    let maxRuns = 200;
    let json = join(ROOT, "target/bench/lua/latest.json");
    let lua = "lua";
    let check = false;
    let reference = false;
    let wait = 600;
    let rounds = 3;
    for (let i = 0; i < args.length; i++) {
      const flag = args[i];
      if (flag === "--check") {
        check = true;
        continue;
      }
      if (flag === "--reference") {
        reference = true;
        continue;
      }
      if (flag === "-h" || flag === "--help") return yield* fail(USAGE);
      const value = args[++i];
      if (value === undefined) return yield* fail(`${flag} needs a value\n${USAGE}`);
      const number = () => {
        const n = Number(value);
        return Number.isFinite(n) && n >= 0
          ? Effect.succeed(n)
          : fail(`${flag}: not a number: ${value}`);
      };
      switch (flag) {
        case "--only":
          only.push(value);
          break;
        case "--time":
          time = yield* number();
          break;
        case "--warmup":
          warmup = yield* number();
          break;
        case "--min-runs":
          minRuns = Math.floor(yield* number());
          break;
        case "--max-runs":
          maxRuns = Math.floor(yield* number());
          break;
        case "--rounds":
          rounds = Math.max(1, Math.floor(yield* number()));
          break;
        case "--wait":
          wait = yield* number();
          break;
        case "--json":
          json = resolve(value);
          break;
        case "--lua":
          lua = value;
          break;
        default:
          return yield* fail(`unknown option ${flag}\n${USAGE}`);
      }
    }
    if (maxRuns < minRuns || maxRuns < 1)
      return yield* fail("--max-runs must be at least --min-runs and 1");
    return { only, time, warmup, minRuns, maxRuns, json, lua, check, reference, wait, rounds };
  });

// --- workloads --------------------------------------------------------------------

/** How closely a Lua port matches its Telos original (the `-- match:` header). */
type Match = "same" | "ported" | "approx";

const MATCH_MEANING: Record<Match, string> = {
  same: "same algorithm, inputs and result; only Telos and Lua features both have",
  ported:
    "realistic task: same algorithms, inputs and result; Telos-only features (handlers, Result, variants) as Lua idioms",
  approx:
    "approximation: effect handlers and host requests modelled with Lua coroutines; not the same mechanism",
};

interface Workload {
  readonly name: string;
  readonly kind: string;
  readonly expect: string;
  readonly grants: ReadonlyArray<string>;
  /** The Lua port, or why there is none. */
  readonly port: { readonly path: string; readonly match: Match } | { readonly missing: string };
}

const headers = (text: string, prefix: string): Map<string, Array<string>> => {
  const out = new Map<string, Array<string>>();
  for (const line of text.split("\n")) {
    if (!line.startsWith(prefix)) break;
    const m = /^(\w[\w-]*):\s*(.*)$/.exec(line.slice(prefix.length).trim());
    if (m?.[1] !== undefined && m[2] !== undefined) out.set(m[1], [...(out.get(m[1]) ?? []), m[2]]);
  }
  return out;
};

const readWorkloads = (
  only: ReadonlyArray<string>,
): Effect.Effect<ReadonlyArray<Workload>, BenchError> =>
  Effect.gen(function* () {
    const names = readdirSync(VM_DIR)
      .filter((f) => f.endsWith(".telos"))
      .map((f) => basename(f, ".telos"))
      .sort();
    for (const name of only) {
      if (!names.includes(name)) return yield* fail(`no workload ${name} in bench/vm`);
    }
    const out: Array<Workload> = [];
    for (const name of names) {
      if (only.length > 0 && !only.includes(name)) continue;
      const telos = headers(readFileSync(join(VM_DIR, `${name}.telos`), "utf8"), "//");
      const expect = telos.get("expect")?.[0];
      if (expect === undefined)
        return yield* fail(`bench/vm/${name}.telos has no // expect: header`);
      const path = join(LUA_DIR, `${name}.lua`);
      let port: Workload["port"];
      if (existsSync(path)) {
        const match = headers(readFileSync(path, "utf8"), "--").get("match")?.[0];
        if (match !== "same" && match !== "ported" && match !== "approx") {
          return yield* fail(`bench/lua/${name}.lua needs a -- match: same|ported|approx header`);
        }
        port = { path, match };
      } else {
        port = { missing: `no Lua port (bench/lua/${name}.lua)` };
      }
      out.push({
        name,
        kind: telos.get("kind")?.[0] ?? "stress",
        expect,
        grants: telos.get("grant") ?? [],
        port,
      });
    }
    return out;
  });

// --- statistics (the same definitions as telos-bench's report.rs) ----------------------

interface Stats {
  readonly runs: number;
  readonly medianNs: number;
  readonly minNs: number;
  readonly maxNs: number;
  /** Median absolute deviation from the median, as a fraction of the median. */
  readonly mad: number;
}

const middle = (sorted: ReadonlyArray<number>): number => {
  const n = sorted.length;
  const at = (i: number) => sorted[i] ?? Number.NaN;
  return n % 2 === 1 ? at((n - 1) / 2) : (at(n / 2 - 1) + at(n / 2)) / 2;
};

const statsOf = (samples: ReadonlyArray<number>): Stats => {
  const sorted = [...samples].sort((a, b) => a - b);
  const median = middle(sorted);
  const deviations = sorted.map((s) => Math.abs(s - median)).sort((a, b) => a - b);
  return {
    runs: sorted.length,
    medianNs: median,
    minNs: sorted[0] ?? Number.NaN,
    maxNs: sorted[sorted.length - 1] ?? Number.NaN,
    mad: median === 0 ? 0 : middle(deviations) / median,
  };
};

const geomean = (xs: ReadonlyArray<number>) =>
  Math.exp(xs.reduce((s, x) => s + Math.log(x), 0) / xs.length);

// --- running ----------------------------------------------------------------------

const run = (program: string, args: ReadonlyArray<string>) =>
  Effect.sync(() => {
    const r = spawnSync(program, args, { encoding: "utf8", maxBuffer: 1 << 26, cwd: ROOT });
    return {
      status: r.status ?? -1,
      stdout: r.stdout ?? "",
      stderr: `${r.stderr ?? ""}${r.error ? String(r.error) : ""}`.trim(),
    };
  });

const LuaResult = Schema.Struct({
  version: Schema.String,
  result: Schema.String,
  warmup_runs: Schema.Finite,
  cpu_ns: Schema.Array(Schema.Finite),
});

const TelosStats = Schema.Struct({
  runs: Schema.Finite,
  median_ns: Schema.Finite,
  min_ns: Schema.Finite,
  max_ns: Schema.Finite,
  mad_fraction: Schema.Finite,
});

const TelosRun = Schema.Struct({
  commit: Schema.String,
  dirty: Schema.Boolean,
  machine: Schema.Struct({
    cpu: Schema.String,
    cores: Schema.Finite,
    os: Schema.String,
    load_average: Schema.NullOr(Schema.Array(Schema.Finite)),
  }),
  load_average_after: Schema.NullOr(Schema.Array(Schema.Finite)),
  workloads: Schema.Array(
    Schema.Struct({
      name: Schema.String,
      error: Schema.NullOr(Schema.String),
      result: Schema.String,
      warmup_runs: Schema.Finite,
      cpu: Schema.NullOr(TelosStats),
    }),
  ),
});
type TelosRun = typeof TelosRun.Type;

const decodeJson = <S extends Schema.Top & { readonly DecodingServices: never }>(
  schema: S,
  text: string,
  what: string,
) =>
  Effect.try({
    try: (): unknown => JSON.parse(text),
    catch: () => new BenchError({ message: `${what} did not print JSON:\n${text.slice(0, 2000)}` }),
  }).pipe(
    Effect.flatMap((json) => Schema.decodeUnknownEffect(schema)(json)),
    Effect.mapError((e) =>
      e instanceof BenchError ? e : new BenchError({ message: `${what}: ${String(e)}` }),
    ),
  );

const sleep = (ms: number) =>
  Effect.promise(() => new Promise<void>((done) => setTimeout(done, ms)));

const errorCode = (e: unknown): string =>
  typeof e === "object" && e !== null && "code" in e ? String(e.code) : "";

const alive = (pid: number) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return errorCode(e) === "EPERM";
  }
};

/** Create the lock file holding this process id: "taken", "exists", or why not. */
const createLock = (): string => {
  try {
    const fd = openSync(LOCK, "wx");
    writeSync(fd, String(process.pid));
    closeSync(fd);
    return "taken";
  } catch (e) {
    return errorCode(e) === "EEXIST" ? "exists" : String(e);
  }
};

/** Take telos-bench's machine-wide lock file (waiting up to `wait` seconds), run `body`, release it. */
const withLock = <A, E>(wait: number, body: Effect.Effect<A, E>) =>
  Effect.acquireUseRelease(
    Effect.gen(function* () {
      const deadline = Date.now() + wait * 1000;
      for (;;) {
        const created = createLock();
        if (created === "taken") return;
        if (created !== "exists") return yield* fail(`cannot create ${LOCK}: ${created}`);
        const holder = Number.parseInt(readFileSync(LOCK, "utf8").trim(), 10);
        if (!Number.isInteger(holder) || !alive(holder)) {
          unlinkSync(LOCK);
          continue;
        }
        if (Date.now() > deadline)
          return yield* fail(`another benchmark (process ${holder}) holds ${LOCK}`);
        yield* sleep(1000);
      }
    }),
    () => body,
    () => Effect.sync(() => unlinkSync(LOCK)),
  );

/** Wait until no benchmark holds the lock (telos-bench takes it itself). */
const waitForQuiet = (wait: number) => withLock(wait, Effect.void);

const telosSide = (o: Options, w: Workload, scratch: string) =>
  Effect.gen(function* () {
    for (let attempt = 0; ; attempt++) {
      yield* waitForQuiet(o.wait);
      const r = yield* run(TELOS_BENCH, [
        ...(o.reference ? ["--reference"] : []),
        "--only",
        w.name,
        "--no-steps",
        "--time",
        String(o.time),
        "--warmup",
        String(o.warmup),
        "--min-runs",
        String(o.minRuns),
        "--max-runs",
        String(o.maxRuns),
        "--json",
        scratch,
        VM_DIR,
      ]);
      // Another benchmark took the lock between our check and telos-bench's start.
      if (r.status !== 0 && r.stderr.includes("another benchmark") && attempt < 5) continue;
      if (!existsSync(scratch))
        return yield* fail(`telos-bench failed (exit ${r.status}):\n${r.stderr}`);
      const doc = yield* decodeJson(TelosRun, readFileSync(scratch, "utf8"), "telos-bench");
      unlinkSync(scratch);
      const m = doc.workloads.find((x) => x.name === w.name);
      if (m === undefined) return yield* fail(`telos-bench did not run ${w.name}`);
      if (m.error !== null) return yield* fail(`Telos ${w.name}: ${m.error}`);
      if (m.result !== w.expect)
        return yield* fail(`Telos ${w.name}: expected ${w.expect} but got ${m.result}`);
      if (m.cpu === null) return yield* fail(`Telos ${w.name}: no CPU time on this platform`);
      const stats: Stats = {
        runs: m.cpu.runs,
        medianNs: m.cpu.median_ns,
        minNs: m.cpu.min_ns,
        maxNs: m.cpu.max_ns,
        mad: m.cpu.mad_fraction,
      };
      return { doc, stats, warmupRuns: m.warmup_runs };
    }
  });

const luaArgs = (w: Workload, path: string, mode: "check" | "time", o: Options) => [
  HARNESS,
  mode,
  path,
  w.expect,
  ...(mode === "time" ? [o.warmup, o.time, o.minRuns, o.maxRuns].map(String) : []),
  ...w.grants,
];

const luaSide = (o: Options, w: Workload, path: string) =>
  withLock(
    o.wait,
    Effect.gen(function* () {
      const r = yield* run(o.lua, luaArgs(w, path, "time", o));
      if (r.status !== 0)
        return yield* fail(`Lua ${w.name} failed (exit ${r.status}): ${r.stderr}`);
      const out = yield* decodeJson(LuaResult, r.stdout, `Lua ${w.name}`);
      // The harness checks too; checking here keeps a broken harness from passing.
      if (out.result !== w.expect)
        return yield* fail(`Lua ${w.name}: expected ${w.expect} but got ${out.result}`);
      return { stats: statsOf(out.cpu_ns), warmupRuns: out.warmup_runs };
    }),
  );

/** The interpreter's `-v` line, which must be the version mise.toml pins and not LuaJIT. */
const luaVersion = (o: Options) =>
  Effect.gen(function* () {
    const r = yield* run(o.lua, ["-v"]);
    const line = `${r.stdout}${r.stderr}`.trim().split("\n")[0] ?? "";
    if (r.status !== 0 || !/^Lua 5\.\d+\.\d+ /.test(line)) {
      return yield* fail(
        `${o.lua} -v printed "${line}"; expected stock PUC Lua ("Lua 5.x.y  Copyright ... PUC-Rio")`,
      );
    }
    const pinned = /^lua\s*=\s*"([^"]+)"/m.exec(readFileSync(join(ROOT, "mise.toml"), "utf8"))?.[1];
    if (pinned !== undefined && !line.startsWith(`Lua ${pinned} `)) {
      return yield* fail(
        `${o.lua} is "${line}", but mise.toml pins lua ${pinned}; run through mise`,
      );
    }
    return line;
  });

// --- check mode -------------------------------------------------------------------

const checkPorts = (o: Options, workloads: ReadonlyArray<Workload>) =>
  Effect.gen(function* () {
    let failures = 0;
    for (const w of workloads) {
      if (!("path" in w.port)) {
        console.log(`${w.name.padEnd(15)} skipped: ${w.port.missing}`);
        continue;
      }
      const r = yield* run(o.lua, luaArgs(w, w.port.path, "check", o));
      const ok = r.status === 0;
      if (!ok) failures++;
      console.log(`${w.name.padEnd(15)} ${ok ? `ok   ${w.expect}` : `FAIL ${r.stderr}`}`);
    }
    // A port whose result differs from the expectation must fail the check.
    const fib = workloads.find((w) => w.name === "fib") ?? workloads.find((w) => "path" in w.port);
    if (fib !== undefined && "path" in fib.port) {
      const wrong = { ...fib, expect: `${fib.expect}0` };
      const r = yield* run(o.lua, luaArgs(wrong, fib.port.path, "check", o));
      const rejected = r.status !== 0;
      if (!rejected) failures++;
      console.log(
        `${"(negative)".padEnd(15)} ${rejected ? "ok   " : "FAIL "}${fib.name} against ${wrong.expect} ${rejected ? "is rejected" : "was accepted"}`,
      );
    }
    if (failures > 0) return yield* fail(`${failures} check(s) failed`);
  });

// --- report -----------------------------------------------------------------------

/** One pass: the Telos and the Lua side of a workload, run back to back. */
interface Round {
  readonly telos: Stats;
  readonly lua: Stats;
  readonly telosWarmupRuns: number;
  readonly luaWarmupRuns: number;
}

interface Row {
  readonly workload: Workload;
  readonly match: Match;
  readonly rounds: ReadonlyArray<Round>;
}

/** A side over all rounds: the median of its round medians and of its round MADs. */
interface Side {
  readonly medianNs: number;
  readonly mad: number;
  readonly runs: number;
}

const side = (rounds: ReadonlyArray<Stats>): Side => ({
  medianNs: middle([...rounds.map((s) => s.medianNs)].sort((a, b) => a - b)),
  mad: middle([...rounds.map((s) => s.mad)].sort((a, b) => a - b)),
  runs: rounds.reduce((n, s) => n + s.runs, 0),
});
const telosOf = (r: Row) => side(r.rounds.map((x) => x.telos));
const luaOf = (r: Row) => side(r.rounds.map((x) => x.lua));

const ms = (ns: number) => (ns / 1e6).toFixed(3);
const pct = (f: number) => `${(f * 100).toFixed(1)}%`;
const ratioOf = (r: Row) => telosOf(r).medianNs / luaOf(r).medianNs;
/**
 * The spread of the ratio: the lowest and highest ratio of a single round (each pairs
 * sides measured back to back); with one round, the ratio with each median moved by
 * its MAD toward, then away from, the other.
 */
const ratioRange = (r: Row): [number, number] => {
  if (r.rounds.length > 1) {
    const ratios = r.rounds.map((x) => x.telos.medianNs / x.lua.medianNs);
    return [Math.min(...ratios), Math.max(...ratios)];
  }
  const t = telosOf(r);
  const l = luaOf(r);
  return [
    (t.medianNs * (1 - t.mad)) / (l.medianNs * (1 + l.mad)),
    (t.medianNs * (1 + t.mad)) / (l.medianNs * Math.max(1e-9, 1 - l.mad)),
  ];
};
const verdict = (ratio: number) =>
  ratio >= 1 ? `Lua ${ratio.toFixed(2)}× faster` : `Telos ${(1 / ratio).toFixed(2)}× faster`;

const table = (rows: ReadonlyArray<Row>) => {
  const head = [
    "workload".padEnd(15),
    "match".padEnd(7),
    "telos ms".padStart(10),
    "±mad".padStart(7),
    "lua ms".padStart(10),
    "±mad".padStart(7),
    "runs t/l".padStart(9),
    "telos÷lua".padStart(10),
    "range".padStart(14),
    "  verdict",
  ].join("");
  const lines = rows.map((r) => {
    const [lo, hi] = ratioRange(r);
    const t = telosOf(r);
    const l = luaOf(r);
    return [
      r.workload.name.padEnd(15),
      r.match.padEnd(7),
      ms(t.medianNs).padStart(10),
      pct(t.mad).padStart(7),
      ms(l.medianNs).padStart(10),
      pct(l.mad).padStart(7),
      `${t.runs}/${l.runs}`.padStart(9),
      `${ratioOf(r).toFixed(2)}×`.padStart(10),
      `${lo.toFixed(2)}–${hi.toFixed(2)}`.padStart(14),
      `  ${verdict(ratioOf(r))}`,
    ].join("");
  });
  return [head, ...lines].join("\n");
};

const summaries = (rows: ReadonlyArray<Row>) =>
  (["same", "ported", "approx"] as const).flatMap((match) => {
    const of = rows.filter((r) => r.match === match);
    if (of.length === 0) return [];
    const g = geomean(of.map(ratioOf));
    return [
      `  ${match.padEnd(7)} geometric mean telos÷lua ${g.toFixed(2)}× over ${of.length} (${verdict(g)})`,
    ];
  });

// --- main -------------------------------------------------------------------------

const program = Effect.gen(function* () {
  const o = yield* parseOptions(process.argv.slice(2));
  const workloads = yield* readWorkloads(o.only);
  const version = yield* luaVersion(o);
  console.log(`bench-lua: ${version}`);
  if (o.check) return yield* checkPorts(o, workloads);

  if (!existsSync(TELOS_BENCH))
    return yield* fail(`${TELOS_BENCH} is missing; run through \`mise run bench:lua\``);
  mkdirSync(dirname(o.json), { recursive: true });
  const scratch = join(dirname(o.json), `telos-${process.pid}.json`);
  const loadBefore = loadavg();
  const ported = workloads.flatMap((w) => ("path" in w.port ? [{ w, port: w.port }] : []));
  for (const w of workloads) {
    if ("missing" in w.port) console.log(`${w.name}: skipped, ${w.port.missing}`);
  }
  const rounds = new Map<string, Array<Round>>();
  let telosDoc: TelosRun | undefined;
  for (let round = 1; round <= o.rounds; round++) {
    for (const { w, port } of ported) {
      process.stderr.write(`round ${round}/${o.rounds} ${w.name}: Telos… `);
      const telos = yield* telosSide(o, w, scratch);
      telosDoc ??= telos.doc;
      process.stderr.write(`Lua… `);
      const lua = yield* luaSide(o, w, port.path);
      process.stderr.write(`done\n`);
      rounds.set(w.name, [
        ...(rounds.get(w.name) ?? []),
        {
          telos: telos.stats,
          lua: lua.stats,
          telosWarmupRuns: telos.warmupRuns,
          luaWarmupRuns: lua.warmupRuns,
        },
      ]);
    }
  }
  const rows: Array<Row> = ported.map(({ w, port }) => ({
    workload: w,
    match: port.match,
    rounds: rounds.get(w.name) ?? [],
  }));
  const loadAfter = loadavg();
  if (telosDoc === undefined) return yield* fail("no workload with a Lua port was selected");

  const m = telosDoc.machine;
  const load = (l: ReadonlyArray<number>) => l.map((x) => x.toFixed(2)).join(" ");
  console.log(
    `telos commit ${telosDoc.commit.slice(0, 12)}${telosDoc.dirty ? " (with uncommitted changes)" : ""}; ` +
      `${m.cpu} (${m.cores} cores, ${m.os}); load average ${load(loadBefore)} before, ${load(loadAfter)} after`,
  );
  if ((loadBefore[0] ?? 0) > cpus().length / 2 || (loadAfter[0] ?? 0) > cpus().length / 2) {
    console.log(
      "warning: 1-minute load average above half the cores; other work competed with the run",
    );
  }
  console.log(
    `Telos engine: ${o.reference ? "reference tree walker" : "fast path"}.\n` +
      `CPU time (user + system) per execution, median of warm samples; compile and load excluded on both sides.\n` +
      `${o.rounds} round(s); ms and ±mad: median over rounds of each round's median and MAD; runs: samples over all rounds.\n` +
      `telos÷lua = Telos median ÷ Lua median: above 1 means Telos is slower. ` +
      (o.rounds > 1
        ? `range: lowest and highest ratio of a single round.\n`
        : `range: each median moved by its MAD.\n`),
  );
  console.log(table(rows));
  console.log("");
  for (const line of summaries(rows)) console.log(line);
  console.log("");
  for (const match of ["same", "ported", "approx"] as const)
    console.log(`  ${match.padEnd(7)} ${MATCH_MEANING[match]}`);

  const doc = {
    format: "telos-bench-lua/1",
    lua: version,
    telos_commit: telosDoc.commit,
    telos_engine: o.reference ? "reference" : "fast",
    dirty: telosDoc.dirty,
    machine: { cpu: m.cpu, cores: m.cores, os: m.os },
    load_average_before: loadBefore,
    load_average_after: loadAfter,
    settings: {
      rounds: o.rounds,
      time_s: o.time,
      warmup_s: o.warmup,
      min_runs: o.minRuns,
      max_runs: o.maxRuns,
    },
    metric: "process CPU time (user + system) per execution, ns",
    ratio: "telos_median / lua_median (above 1: Telos slower)",
    workloads: rows.map((r) => ({
      name: r.workload.name,
      kind: r.workload.kind,
      match: r.match,
      result: r.workload.expect,
      telos: telosOf(r),
      lua: luaOf(r),
      rounds: r.rounds,
      ratio: ratioOf(r),
      ratio_range: ratioRange(r),
    })),
    excluded: workloads.flatMap((w) =>
      "missing" in w.port ? [{ name: w.name, reason: w.port.missing }] : [],
    ),
  };
  writeFileSync(o.json, `${JSON.stringify(doc, null, 2)}\n`);
  console.log(`\nresults: ${o.json}`);
});

const exit = await Effect.runPromise(
  program.pipe(
    Effect.as(0),
    Effect.catchTag("BenchLua.BenchError", (e) =>
      Effect.sync(() => {
        console.error(`bench-lua: ${e.message}`);
        return 1;
      }),
    ),
  ),
);
process.exitCode = exit;
