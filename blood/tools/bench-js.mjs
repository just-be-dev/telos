#!/usr/bin/env node
// Times the programs of bench/vm in the WebAssembly runtime and compiled to JavaScript, in this process: the first call,
// the median of the later ones, and the size of the compiled module with gzip.
//   blood build telos.main -o out/telos; tools/build-wasm.sh runtime
//   node tools/bench-js.mjs [NAME...]
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { gzipSync } from "node:zlib";
import { TelosWasm } from "../../src/wasm/runtime.ts";
const B = fileURLToPath(new URL("../", import.meta.url));
const programs = B + "../bench/vm";
const W = mkdtempSync(tmpdir() + "/bench-js-") + "/";
const wasm = TelosWasm.instantiateSync(readFileSync(B + "out/telos-runtime.wasm"));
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
  const p = (await import(W + n + ".mjs")).default;
  const needs = p.signature("main").requirements;
  const w = wasm.loadArtifact(readFileSync(W + n + ".telosc"));
  const answered = (start) => () => {
    const x = start("main", [], { capabilities: needs });
    let i = 0;
    for (;;) {
      const s = x.step();
      if (s.status !== "suspended") return s;
      x.complete(s.token, BigInt(i++ % 7));
    }
  };
  const [a, b] =
    needs.length === 0
      ? [() => w.call("main"), () => p.call("main")]
      : [answered((...run) => w.open(...run)), answered((...run) => p.execution(p.start(...run)))];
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
rmSync(W, { recursive: true });
