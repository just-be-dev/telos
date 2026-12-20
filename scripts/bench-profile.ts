// Attribute a Time Profiler trace of telos-bench (macOS, `xctrace`) to functions:
// self time (the leaf frame), inclusive time (anywhere on the stack), and self time by
// module path and by allocator / Rc / copying buckets.
//   mise run bench:vm:profile WORKLOAD [SECONDS]     (records, then runs this)
//   node scripts/bench-profile.ts TRACE_OR_XML [--top N] [--lines]
// A trace is exported with `xctrace export` first; an .xml export is read as is.

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

type Sample = {
  readonly frames: ReadonlyArray<string>;
  readonly weight: number;
  /** The leaf frame's address and binary (`path@load-addr`), for line attribution. */
  readonly leaf: { readonly addr: string; readonly binary: string } | undefined;
};

type Frame = { readonly name: string; readonly addr: string; readonly binary: string };

const decode = (s: string): string =>
  s
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&amp;/g, "&");

const exportXml = (trace: string): string =>
  execFileSync(
    "xctrace",
    [
      "export",
      "--input",
      trace,
      "--xpath",
      '/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]',
    ],
    { maxBuffer: 1 << 30, encoding: "utf8" },
  );

/** The samples of the profiled process's threads in state Running. */
const parse = (xml: string, process: string): Array<Sample> => {
  const frames = new Map<string, Frame>();
  const binaries = new Map<string, string>();
  const backtraces = new Map<string, ReadonlyArray<Frame>>();
  const threads = new Map<string, string>();
  const states = new Map<string, string>();
  const weights = new Map<string, number>();
  const samples: Array<Sample> = [];
  for (const row of xml.split("<row>").slice(1)) {
    const thread = row.match(/<thread (?:id="(\d+)" fmt="([^"]*)"|ref="(\d+)")/);
    let threadName = "";
    if (thread?.[1] !== undefined) threads.set(thread[1], (threadName = decode(thread[2] ?? "")));
    else if (thread?.[3] !== undefined) threadName = threads.get(thread[3]) ?? "";
    const state = row.match(/<thread-state (?:id="(\d+)" fmt="([^"]*)"|ref="(\d+)")/);
    let stateName = "";
    if (state?.[1] !== undefined) states.set(state[1], (stateName = state[2] ?? ""));
    else if (state?.[3] !== undefined) stateName = states.get(state[3]) ?? "";
    const weight = row.match(/<weight (?:id="(\d+)"[^>]*>(\d+)<|ref="(\d+)")/);
    let w = 1;
    if (weight?.[1] !== undefined) weights.set(weight[1], (w = Number(weight[2])));
    else if (weight?.[3] !== undefined) w = weights.get(weight[3]) ?? 1;
    // A backtrace is defined once and referenced afterwards.
    const bt = row.match(/<(?:tagged-)?backtrace (?:id="(\d+)"|ref="(\d+)")/);
    let stack: ReadonlyArray<Frame> = [];
    if (bt?.[2] !== undefined) stack = backtraces.get(bt[2]) ?? [];
    else if (bt?.[1] !== undefined) {
      const list: Array<Frame> = [];
      const frameRe =
        /<frame (?:id="(\d+)" name="([^"]*)" addr="([^"]*)">(?:<binary (?:id="(\d+)"[^>]*load-addr="([^"]*)" path="([^"]*)"|ref="(\d+)"))?|ref="(\d+)")/g;
      for (const f of row.matchAll(frameRe)) {
        if (f[1] !== undefined) {
          if (f[4] !== undefined) binaries.set(f[4], `${f[6] ?? ""}@${f[5] ?? ""}`);
          const binary =
            f[4] !== undefined ? (binaries.get(f[4]) ?? "") : (binaries.get(f[7] ?? "") ?? "");
          const frame = { name: decode(f[2] ?? "?"), addr: f[3] ?? "", binary };
          frames.set(f[1], frame);
          list.push(frame);
        } else list.push(frames.get(f[8] ?? "") ?? { name: "?", addr: "", binary: "" });
      }
      backtraces.set(bt[1], (stack = list));
    }
    if (!threadName.includes(process) || stateName !== "Running" || stack.length === 0) continue;
    const leaf = stack[0];
    samples.push({
      frames: stack.map((f) => f.name),
      weight: w,
      leaf: leaf === undefined ? undefined : { addr: leaf.addr, binary: leaf.binary },
    });
  }
  return samples;
};

/** Demangle what xctrace left of a legacy Rust symbol and drop its hash:
 * `_$LT$telos_runtime..value..Value$u20$as$u20$...` → `<telos_runtime::value::Value as ...`. */
const clean = (name: string): string =>
  name
    .replace(/::h[0-9a-f]{16}$/, "")
    .replace(/^_\$/, "$")
    .replace(/\$LT\$/g, "<")
    .replace(/\$GT\$/g, ">")
    .replace(/\$RF\$/g, "&")
    .replace(/\$BP\$/g, "*")
    .replace(/\$C\$/g, ",")
    .replace(/\$u20\$/g, " ")
    .replace(/\$u7b\$/g, "{")
    .replace(/\$u7d\$/g, "}")
    .replace(/\$u27\$/g, "'")
    .replace(/\$u5b\$/g, "[")
    .replace(/\$u5d\$/g, "]")
    .replace(/\.\./g, "::");

/** Self time by source line of the leaf address in the profiled binary (needs a
 * dSYM next to it: `dsymutil BINARY`), via `atos`. */
const lines = (samples: ReadonlyArray<Sample>): Map<string, number> => {
  const byAddr = new Map<string, Map<string, number>>();
  for (const s of samples) {
    if (s.leaf === undefined || !s.leaf.binary.includes("telos-bench")) continue;
    const addrs = byAddr.get(s.leaf.binary) ?? new Map<string, number>();
    addrs.set(s.leaf.addr, (addrs.get(s.leaf.addr) ?? 0) + s.weight);
    byAddr.set(s.leaf.binary, addrs);
  }
  const out = new Map<string, number>();
  for (const [binary, addrs] of byAddr) {
    const [path = "", load = ""] = binary.split("@");
    const keys = [...addrs.keys()];
    const text = execFileSync("atos", ["-o", path, "-l", load, ...keys], {
      encoding: "utf8",
      maxBuffer: 1 << 28,
    });
    text
      .trim()
      .split("\n")
      .forEach((line, i) => {
        const at = line.match(/\(([^()]+:\d+)\)\s*$/)?.[1] ?? "(no line)";
        const fn = clean(line.replace(/ \(in [^)]*\).*$/, "")).replace(
          /^.*::([^:]+::[^:]+)$/,
          "$1",
        );
        add(out, `${at}  ${fn}`, addrs.get(keys[i] ?? "") ?? 0);
      });
  }
  return out;
};

/** The module path of a Rust symbol, or the library bucket of a system one. */
const area = (name: string): string => {
  if (
    /^_?(malloc|free|realloc|calloc|_malloc|_free|_nanov2|nanov2|szone|tiny_|small_|mvm_)|_xzm_|xzm_/.test(
      name,
    )
  )
    return "[allocator: malloc/free]";
  if (/^_?(platform_)?mem(cpy|move|set|cmp)|bzero/.test(name)) return "[memcpy/memset/memcmp]";
  const m = name.match(/^<?([a-z_][a-z0-9_]*(?:::[a-z_][a-z0-9_]*)*)::/);
  return m?.[1] ?? name;
};

/** Cost buckets: a sample goes to the first bucket (in this order) that matches a
 * frame, searching from the leaf up, so `malloc` under `Heap::alloc` is allocation and
 * `memcmp` under a lookup is the lookup's string compare. */
const BUCKETS: ReadonlyArray<readonly [string, RegExp]> = [
  [
    "allocation (malloc/free)",
    /^_?(malloc|free|realloc|calloc)|_xzm_|xzm_|nanov2|szone|_malloc_zone/,
  ],
  [
    "hashing (SipHash maps/sets)",
    /hash_one|sip::Hasher|make_hash|find_or_find_insert_slot|hashbrown|HashMap|HashSet|insert<usize/,
  ],
  ["name compare (memcmp)", /^_?(platform_)?memcmp|DYLD-STUB\$\$memcmp/],
  ["garbage collection", /Heap::collect|Machine::collect|trace_clause|heap::.*mark|Heap::sweep/],
  ["list/record copy on update", /build_place|to_vec|Tuple::into_items|Record::into_fields/],
  [
    "value drop/clone (Rc)",
    /drop_in_place<.*(Value|Repr|Binding|Tuple|Frame|Control)|value::drain|Value as core::clone::Clone|Rc<.*>::drop|Rc<.*>::clone/,
  ],
  [
    "variable lookup/assign",
    /Heap::lookup|Machine::lookup|assign_target|Heap::binding|Heap::set|Heap::get/,
  ],
  ["scope alloc/bind", /Heap::alloc|Heap::push|Machine::bind/],
  [
    "frame stack push/pop",
    /Stack::push|Stack::pop|write<telos_runtime::machine::Frame>|Machine::push/,
  ],
  ["effects/handlers", /telos_runtime::handlers|telos_runtime::stack::.*segment|continuation/i],
  ["patterns/match", /telos_runtime::patterns/],
  ["builtins/lists/strings", /telos_runtime::(builtins|lists|views|data)/],
  ["Int arithmetic", /telos_runtime::int::|num_bigint/],
  [
    "call setup (apply/call_args)",
    /Machine::apply|Machine::call_args|Machine::enter|Machine::call/,
  ],
  [
    "interpreter dispatch (transition/eval/resume)",
    /telos_runtime::machine::Machine|telos_runtime::Run::step|eval$|transition|is_some<telos_runtime::machine::Control>|replace<usize>/,
  ],
  ["host boundary (telos-embed, harness)", /telos_embed|telos_bench/],
];

/** Subsystems by inclusive time: a sample counts for each one with a frame on its stack. */
const SUBSYSTEMS: ReadonlyArray<readonly [string, RegExp]> = [
  // Inlined frames come with bare names (`collect`, `lookup`), hence `(^|::)`.
  ["garbage collection (Machine::collect)", /(^|::)(collect|trace_clause)$/],
  ["function calls (Machine::apply, call_args)", /(^|::)(apply|call_args)$/],
  ["effect dispatch (handlers::dispatch)", /(^|::)dispatch(_at)?$/],
  ["place update (data::build_place)", /build_place/],
  ["name lookup (Machine::lookup, assign_target)", /(^|::)(lookup|assign_target)$/],
  ["scope allocation (Heap::alloc)", /Heap::alloc/],
  [
    "host boundary (telos_embed::Execution, outside Run::step)",
    /telos_embed::execution::Execution::(complete|sync|pending|step)$/,
  ],
];

const bucket = (frames: ReadonlyArray<string>): string => {
  for (const f of frames) {
    const name = clean(f);
    for (const [label, re] of BUCKETS) if (re.test(name)) return label;
  }
  return "other";
};

const table = (title: string, counts: Map<string, number>, total: number, top: number): string => {
  const rows = [...counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, top);
  return [
    title,
    ...rows.map(([k, v]) => `${((100 * v) / total).toFixed(1).padStart(6)}%  ${k}`),
  ].join("\n");
};

const add = (m: Map<string, number>, k: string, w: number): void => {
  m.set(k, (m.get(k) ?? 0) + w);
};

if (import.meta.main ?? process.argv[1]?.endsWith("bench-profile.ts")) {
  const input = process.argv[2];
  if (input === undefined) {
    console.error("usage: node scripts/bench-profile.ts TRACE_OR_XML [--top N] [--lines]");
    process.exit(2);
  }
  const topAt = process.argv.indexOf("--top");
  const top = topAt > 0 ? Number(process.argv[topAt + 1]) : 30;
  const xml = input.endsWith(".xml") ? readFileSync(input, "utf8") : exportXml(input);
  const samples = parse(xml, "telos-bench");
  const total = samples.reduce((s, x) => s + x.weight, 0);
  const self = new Map<string, number>();
  const inclusive = new Map<string, number>();
  const areas = new Map<string, number>();
  const buckets = new Map<string, number>();
  const subsystems = new Map<string, number>();
  for (const { frames, weight } of samples) {
    const names = frames.map(clean);
    for (const [label, re] of SUBSYSTEMS) {
      // The host boundary counts only work outside the runtime's own stepping.
      const hit = label.startsWith("host")
        ? names.some((n) => re.test(n)) && !names.some((n) => /telos_runtime::Run::step/.test(n))
        : names.some((n) => re.test(n));
      if (hit) add(subsystems, label, weight);
    }
    add(buckets, bucket(frames), weight);
    const leaf = clean(frames[0] ?? "?");
    add(self, leaf, weight);
    add(areas, area(leaf), weight);
    for (const f of new Set(frames.map(clean))) add(inclusive, f, weight);
  }
  console.log(`${samples.length} running samples of telos-bench\n`);
  console.log(table("self time by cost bucket (first match from the leaf up)", buckets, total, 40));
  console.log();
  console.log(table("inclusive time by subsystem (overlapping)", subsystems, total, 40));
  console.log();
  console.log(table("self time by function", self, total, top));
  console.log();
  console.log(table("self time by module / bucket", areas, total, top));
  console.log();
  console.log(table("inclusive time by function", inclusive, total, top));
  if (process.argv.includes("--lines")) {
    console.log();
    console.log(table("self time by source line (atos)", lines(samples), total, top));
  }
}
