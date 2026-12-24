#!/usr/bin/env node
// Times the programs of bench/vm in the WebAssembly runtime and compiled to JavaScript, in this process: the first call,
// the median of the later ones, and the size of the compiled module with gzip.
//   blood build telos.main -o out/telos; tools/build-wasm.sh runtime
//   node tools/bench-js.mjs [NAME...]
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { gzipSync, brotliCompressSync } from "node:zlib";
const B = fileURLToPath(new URL("../", import.meta.url));
const programs = B + "../bench/vm";
const W = mkdtempSync(tmpdir() + "/bench-js-") + "/";
const bytes = readFileSync(B + "out/telos-runtime.wasm");
const wasm = new WebAssembly.Module(bytes);
const engine = (artifact) => {
  const e = new WebAssembly.Instance(wasm).exports;
  const raw = (op, req) => {
    const at = e.telos_input(req.length) >>> 0;
    new Uint8Array(e.memory.buffer, at, req.length).set(req);
    const n = e["telos_" + op](req.length) >>> 0;
    return JSON.parse(Buffer.from(e.memory.buffer, e.telos_output() >>> 0, n).toString());
  };
  const p = raw("load_artifact", artifact);
  if (!p.ok) throw new Error(JSON.stringify(p));
  return (op, r) => {
    const a = raw(op, Buffer.from(JSON.stringify({ program: 1, ...r })));
    if (a.error) throw new Error(a.error.message);
    return a.ok;
  };
};
const med = (f, budget = 700) => {
  const ts = [];
  const t0 = performance.now();
  let first;
  do {
    const t = performance.now();
    f();
    const d = performance.now() - t;
    first ??= d;
    ts.push(d);
  } while ((performance.now() - t0 < budget && ts.length < 300) || ts.length < 3);
  const s = ts.slice(Math.floor(ts.length / 3)).sort((a, b) => a - b);
  return [first, s[s.length >> 1]];
};
const names =
  process.argv.length > 2
    ? process.argv.slice(2)
    : readdirSync(programs)
        .filter((f) => f.endsWith(".telos"))
        .map((f) => f.slice(0, -6));
const f1 = (x) => x.toFixed(x < 1 ? 3 : 1).padStart(9);
console.log(
  "program".padEnd(16),
  "wasm 1st",
  "  wasm ms",
  "   js 1st",
  "    js ms",
  "   wasm/js",
  " js KB gz",
);
for (const n of names) {
  const src = `${programs}/${n}.telos`;
  for (const [flag, out] of [
    [[], n + ".telosc"],
    [["--js"], n + ".mjs"],
  ]) {
    const q = spawnSync(B + "out/telos", ["compile", ...flag, "--out", W + out, src], {
      encoding: "utf8",
    });
    if (q.status) throw new Error(q.stderr);
  }
  const w = engine(readFileSync(W + n + ".telosc")),
    m = await import(W + n + ".mjs");
  const p = m.default,
    needs = p.signature("main").requirements;
  let a, b;
  if (needs.length === 0) {
    a = () => w("call", { entry: "main" });
    b = () => p.call("main");
  } else {
    a = () => {
      const x = w("start", { entry: "main", capabilities: needs }).execution;
      let i = 0;
      for (;;) {
        const s = w("step", { execution: x });
        if (s.status !== "suspended") return s;
        w("complete", { execution: x, token: s.token, answer: { t: "int", v: String(i++ % 7) } });
      }
    };
    b = () => {
      const x = p.execution(p.start("main", [], { capabilities: needs }));
      let i = 0;
      for (;;) {
        const s = x.step();
        if (s.status !== "suspended") return s;
        x.complete(s.token, BigInt(i++ % 7));
      }
    };
  }
  const [wf, wm] = med(a),
    [jf, jm] = med(b);
  console.log(
    n.padEnd(16),
    f1(wf).slice(1),
    f1(wm),
    f1(jf),
    f1(jm),
    (wm / jm).toFixed(1).padStart(10) + "x",
    (gzipSync(readFileSync(W + n + ".mjs")).length / 1024).toFixed(1).padStart(8),
  );
}
console.log(
  "wasm",
  bytes.length,
  "gz",
  gzipSync(bytes).length,
  "br",
  brotliCompressSync(bytes).length,
);
rmSync(W, { recursive: true });
