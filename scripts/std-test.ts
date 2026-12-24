// Checks and runs the standard library (lib/std/) through the real module loader, in both
// hosts: the native CLI (blood/out/telos) and the JS/Wasm API (src/wasm, the module
// readWasm() picks: $TELOS_WASM, target/wasm/telos.wasm or artifacts/telos.wasm). Both
// answer `import std/...` from the sources built into blood/modules; nothing here
// supplies them.
//
//   node scripts/std-test.ts                 lib/std, test/std, test/lang and examples/std
//   node scripts/std-test.ts option list     only files whose name contains a filter
//
// A test file is an ordinary Telos program. Each zero-argument function preceded by
//
//   // expect: VALUE            `telos run --entry NAME` prints exactly VALUE (and
//                               exits 0, or 3 for a VALUE starting with `Err(`)
//   // expect-defect: CODE      the run ends in a defect whose diagnostic is [CODE]
//
// is one case. A file under test/std/reject must be rejected by the checker with every
// code its `// expect-error: CODE "MESSAGE"` comments name. Their lines and messages are
// checked by `telos test` in the Blood port, not here. Every other file, the lib/std modules
// themselves included, must check as `verified` (not `incomplete`). The Wasm host must
// load the same files, reject the same ones with the same codes, and produce the same
// values and defects.
//
// test/lang holds language-behaviour suites written with std/test: each file's `main`
// runs its cases and is one `// expect: Ok("N passed, 0 failed, 0 skipped, N total")`
// entry, so a failing case shows as `Err(TestsFailed(...))` with one line per failed
// check, and a lost or added case changes the count. The summary line adds up those
// std/test cases.
//
// Uses blood/out/telos; the mise task builds it first. Exit status 1 on any failure.

import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import * as Effect from "effect/Effect";
import {
  TelosWasm,
  TelosWasmError,
  formatValue,
  moduleFailed,
  type SyncModuleLoader,
} from "../src/wasm/index.ts";
import { readWasm } from "../src/wasm/node.ts";
import { TELOS } from "./telos-command.ts";

const ROOT = resolve(import.meta.dirname, "..");

interface Outcome {
  readonly status: number;
  readonly out: string;
}

const telos = (args: ReadonlyArray<string>): Outcome => {
  const r = spawnSync(TELOS, args, { encoding: "utf8", timeout: 60_000 });
  return { status: r.status ?? -1, out: `${r.stdout}${r.stderr}`.trim() };
};

const files = (dir: string) => {
  try {
    return readdirSync(join(ROOT, dir))
      .filter((f) => f.endsWith(".telos"))
      .sort()
      .map((f) => join(ROOT, dir, f));
  } catch {
    return [];
  }
};

interface Case {
  readonly entry: string;
  readonly kind: "value" | "defect";
  readonly expected: string;
}

const cases = (text: string): Case[] => {
  const lines = text.split("\n");
  const found: Case[] = [];
  lines.forEach((line, i) => {
    const f = /^(?:pub\s+)?fn\s+([A-Za-z_]\w*)\s*\(\s*\)/.exec(line);
    if (!f) return;
    const above = lines[i - 1] ?? "";
    const value = /^\s*\/\/ expect: (.*)$/.exec(above);
    const defect = /^\s*\/\/ expect-defect: (\S+)\s*$/.exec(above);
    if (value) found.push({ entry: f[1] ?? "", kind: "value", expected: (value[1] ?? "").trim() });
    else if (defect) found.push({ entry: f[1] ?? "", kind: "defect", expected: defect[1] ?? "" });
  });
  return found;
};

// --- the Wasm host ----------------------------------------------------------------

/** std/test cases run inside entries that expect `Ok("N passed, ...")`. */
let suiteCases = 0;

const wasm = TelosWasm.instantiateSync(new WebAssembly.Module(readWasm()));

/**
 * The loader a file is tested with: the entry is the file; every other path fails.
 * `std/...` never reaches it: the core answers those.
 */
const entryOnly = (file: string): SyncModuleLoader => ({
  resolve: ({ importer, specifier }) => (importer === null ? specifier : moduleFailed("no files")),
  load: () => ({ origin: file, text: readFileSync(file, "utf8") }),
});

type WasmOutcome =
  | { readonly kind: "value"; readonly text: string }
  | { readonly kind: "error"; readonly codes: ReadonlyArray<string>; readonly message: string };

const wasmError = (e: unknown): WasmOutcome => {
  if (!(e instanceof TelosWasmError)) throw e;
  const codes = [e.code, ...e.diagnostics.map((d) => d.code)];
  return { kind: "error", codes, message: e.message };
};

/**
 * `expected` as `formatValue` prints it. `telos run` prints a literal that reads back, with a
 * string's braces as `\{`, and the runtime writes strings as JSON does.
 */
const inJavaScript = (expected: string): string =>
  expected.replace(/\\(.)/g, (escape, c) => (c === "{" ? c : escape));

/** Load `file` through the Wasm module; run each entry, or report the rejection. */
const throughWasm = (file: string, entries: ReadonlyArray<string>) => {
  let program: ReturnType<TelosWasm["loadModulesSync"]>;
  try {
    program = wasm.loadModulesSync(basename(file, ".telos"), entryOnly(file));
  } catch (e) {
    return { load: wasmError(e), runs: new Map<string, WasmOutcome>() };
  }
  const runs = new Map<string, WasmOutcome>();
  try {
    for (const entry of entries) {
      try {
        runs.set(entry, { kind: "value", text: formatValue(program.call(entry)) });
      } catch (e) {
        runs.set(entry, wasmError(e));
      }
    }
  } finally {
    program.dispose();
  }
  return { load: null, runs };
};

// --- one file ---------------------------------------------------------------------

/** Checks one file and runs its cases in both hosts; returns the failures. */
const testFile = (file: string, reject: boolean) =>
  Effect.sync(() => {
    const name = file.slice(ROOT.length + 1);
    const failures: string[] = [];
    let ran = 0;
    const text = readFileSync(file, "utf8");
    const check = telos(["check", file]);
    if (reject) {
      const codes = [...text.matchAll(/^\s*\/\/ expect-error: (\S+)/gm)].map((m) => m[1] ?? "");
      ran++;
      if (codes.length === 0) failures.push(`${name}: no // expect-error: CODE comment`);
      if (check.status !== 1)
        failures.push(`${name}: expected rejection, got exit ${check.status}\n${check.out}`);
      const js = throughWasm(file, []).load;
      for (const code of codes) {
        if (!check.out.includes(`[${code}]`))
          failures.push(`${name}: expected [${code}]\n${check.out}`);
        if (js?.kind !== "error" || !js.codes.includes(code))
          failures.push(`${name}: Wasm: expected [${code}], got ${JSON.stringify(js)}`);
      }
      return { ran, failures };
    }
    ran++;
    if (check.status !== 0 || !check.out.endsWith(": verified")) {
      failures.push(`${name}: does not check as verified\n${check.out}`);
      return { ran, failures };
    }
    const found = cases(text);
    const js = throughWasm(
      file,
      found.map((c) => c.entry),
    );
    if (js.load !== null) failures.push(`${name}: Wasm: does not load: ${JSON.stringify(js.load)}`);
    for (const c of found) {
      ran++;
      const suite = /^Ok\("(\d+) passed, 0 failed, (\d+) skipped, \d+ total"\)$/.exec(c.expected);
      if (suite) suiteCases += Number(suite[1]) + Number(suite[2]);
      const run = telos(["run", "--entry", c.entry, file]);
      const inWasm = js.runs.get(c.entry);
      if (c.kind === "value") {
        // An entry that returns Err(...) exits with 3.
        const status = c.expected.startsWith("Err(") ? 3 : 0;
        if (run.status !== status || run.out !== c.expected) {
          failures.push(
            `${name} ${c.entry}: expected ${c.expected}\n     got (exit ${run.status}) ${run.out}`,
          );
        }
        const inJs = inJavaScript(c.expected);
        if (js.load === null && (inWasm?.kind !== "value" || inWasm.text !== inJs)) {
          failures.push(
            `${name} ${c.entry}: Wasm: expected ${inJs}\n     got ${JSON.stringify(inWasm)}`,
          );
        }
      } else {
        if (run.status !== 4 || !run.out.includes(`[${c.expected}]`)) {
          failures.push(
            `${name} ${c.entry}: expected defect [${c.expected}]\n     got (exit ${run.status}) ${run.out}`,
          );
        }
        if (js.load === null && (inWasm?.kind !== "error" || !inWasm.codes.includes(c.expected))) {
          failures.push(
            `${name} ${c.entry}: Wasm: expected defect [${c.expected}]\n     got ${JSON.stringify(inWasm)}`,
          );
        }
      }
    }
    return { ran, failures };
  });

const program = Effect.gen(function* () {
  const filters = process.argv.slice(2);
  const keep = (f: string) => filters.length === 0 || filters.some((p) => basename(f).includes(p));
  const plan = [
    ...files("lib/std").map((f) => ({ f, reject: false })),
    ...files("test/std").map((f) => ({ f, reject: false })),
    ...files("test/lang").map((f) => ({ f, reject: false })),
    ...files("examples/std").map((f) => ({ f, reject: false })),
    ...files("test/std/reject").map((f) => ({ f, reject: true })),
  ].filter(({ f }) => keep(f));
  let ran = 0;
  let failed = 0;
  for (const { f, reject } of plan) {
    const r = yield* testFile(f, reject);
    ran += r.ran;
    failed += r.failures.length;
    for (const failure of r.failures) console.log(`FAIL ${failure}`);
  }
  console.log(
    `${ran - failed}/${ran} std checks passed (${plan.length} files, ${suiteCases} std/test cases; native CLI and Wasm)`,
  );
  return failed === 0 && plan.length > 0 ? 0 : 1;
});

process.exitCode = await Effect.runPromise(program);
