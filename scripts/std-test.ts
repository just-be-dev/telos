// Checks and runs the standard library (std/) through scripts/std-link.ts, until the
// module loader can import `std/...` itself.
//
//   node scripts/std-test.ts                 every test in test/std and example in examples/std
//   node scripts/std-test.ts option list     only files whose name contains a filter
//   node scripts/std-test.ts --run FILE      link FILE and run its `main` (prints the result)
//   node scripts/std-test.ts --print FILE    print the linked single-file program
//
// A test file is an ordinary Telos program. Each zero-argument function preceded by
//
//   // expect: VALUE            `telos run --entry NAME` prints exactly VALUE (and
//                               exits 0, or 3 for a VALUE starting with `Err(`)
//   // expect-defect: CODE      the run ends in a defect whose diagnostic is [CODE]
//
// is one case. A file under test/std/reject must be rejected by the checker with every
// code its `// expect-rejected: CODE` lines name. Every other file must check as
// `verified` (not `incomplete`).
//
// Uses target/debug/telos; the mise task builds it first. Exit status 1 on any failure.

import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import * as Effect from "effect/Effect";
import { LinkError, link, type Linked } from "./std-link.ts";

const ROOT = resolve(import.meta.dirname, "..");
const TELOS = join(ROOT, "target/debug/telos");
const SCRATCH = mkdtempSync(join(tmpdir(), "telos-std-"));

interface Outcome {
  readonly status: number;
  readonly out: string;
}

const telos = (args: ReadonlyArray<string>, linked: Linked): Outcome => {
  const r = spawnSync(TELOS, args, { encoding: "utf8", timeout: 60_000 });
  // Point diagnostics at the module or test line they came from.
  const map = (s: string) =>
    s.replace(
      /[^\s:]+\.linked\.telos:(\d+):(\d+)/g,
      (_, l: string, c: string) => `${linked.origin(Number(l))}:${c}`,
    );
  return { status: r.status ?? -1, out: map(`${r.stdout}${r.stderr}`).trim() };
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

const writeLinked = (file: string): { linked: Linked; path: string } => {
  const linked = link(ROOT, file);
  const path = join(SCRATCH, `${basename(file, ".telos")}.linked.telos`);
  writeFileSync(path, linked.text);
  return { linked, path };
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

/** Checks one file and runs its cases; returns the failures. */
const testFile = (file: string, reject: boolean) =>
  Effect.sync(() => {
    const name = file.slice(ROOT.length + 1);
    const failures: string[] = [];
    let ran = 0;
    let linked: { linked: Linked; path: string };
    try {
      linked = writeLinked(file);
    } catch (e) {
      if (e instanceof LinkError) return { ran: 1, failures: [`${name}: link: ${e.message}`] };
      throw e;
    }
    const check = telos(["check", linked.path], linked.linked);
    if (reject) {
      const codes = [
        ...readFileSync(file, "utf8").matchAll(/^\/\/ expect-rejected: (\S+)\s*$/gm),
      ].map((m) => m[1] ?? "");
      ran++;
      if (codes.length === 0) failures.push(`${name}: no // expect-rejected: CODE line`);
      if (check.status !== 1)
        failures.push(`${name}: expected rejection, got exit ${check.status}\n${check.out}`);
      for (const code of codes) {
        if (!check.out.includes(`[${code}]`))
          failures.push(`${name}: expected [${code}]\n${check.out}`);
      }
      return { ran, failures };
    }
    ran++;
    if (check.status !== 0) {
      failures.push(`${name}: does not check as verified\n${check.out}`);
      return { ran, failures };
    }
    for (const c of cases(readFileSync(file, "utf8"))) {
      ran++;
      const run = telos(["run", "--entry", c.entry, linked.path], linked.linked);
      if (c.kind === "value") {
        // An entry that returns Err(...) exits with 3.
        const status = c.expected.startsWith("Err(") ? 3 : 0;
        if (run.status !== status || run.out !== c.expected) {
          failures.push(
            `${name} ${c.entry}: expected ${c.expected}\n     got (exit ${run.status}) ${run.out}`,
          );
        }
      } else if (run.status !== 4 || !run.out.includes(`[${c.expected}]`)) {
        failures.push(
          `${name} ${c.entry}: expected defect [${c.expected}]\n     got (exit ${run.status}) ${run.out}`,
        );
      }
    }
    return { ran, failures };
  });

const argv = process.argv.slice(2);

const program = Effect.gen(function* () {
  if (argv[0] === "--print" || argv[0] === "--run") {
    const file = argv[1];
    if (file === undefined) {
      yield* Effect.logError(`usage: ${argv[0]} FILE`);
      return 64;
    }
    let linked: { linked: Linked; path: string };
    try {
      linked = writeLinked(resolve(process.cwd(), file));
    } catch (e) {
      if (!(e instanceof LinkError)) throw e;
      yield* Effect.logError(e.message);
      return 1;
    }
    if (argv[0] === "--print") {
      process.stdout.write(linked.linked.text);
      return 0;
    }
    const r = telos(["run", linked.path, ...argv.slice(2)], linked.linked);
    console.log(r.out);
    return r.status;
  }
  const filters = argv;
  const keep = (f: string) => filters.length === 0 || filters.some((p) => basename(f).includes(p));
  const plan = [
    ...files("test/std").map((f) => ({ f, reject: false })),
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
  console.log(`${ran - failed}/${ran} std checks passed (${plan.length} files)`);
  return failed === 0 && plan.length > 0 ? 0 : 1;
});

process.exitCode = await Effect.runPromise(program);
