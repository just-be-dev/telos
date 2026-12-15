// Development aid: run the static checker over every Telos snippet embedded
// in the test suites and compare with what `load` accepts.
//   node scripts/check-corpus.ts [--all]
import { readFileSync, readdirSync } from "node:fs";
import { checkProgram } from "../src/check/checker.ts";
import { formatDiagnostic } from "../src/check/diagnostics.ts";
import { parse } from "../src/parser.ts";
import { load } from "../src/program.ts";

const all = process.argv.includes("--all");
const counts: Record<string, number> = {};
for (const file of readdirSync("test").filter((f) => /\.test\.(js|ts)$/.test(f))) {
  const text = readFileSync(`test/${file}`, "utf8");
  for (const m of text.matchAll(/`([^`]*)`/g)) {
    const src = m[1] ?? "";
    if (src.includes("${") || !/\b(fn|effect|machine|impl|error)\s/.test(src)) continue;
    let ast;
    try {
      ast = parse(src);
    } catch {
      continue;
    }
    let loads = true;
    let loadErr = "";
    try {
      load(src);
    } catch (e) {
      loads = false;
      loadErr = e instanceof Error ? e.message : String(e);
    }
    const report = checkProgram(ast);
    const key = `${loads ? "loads" : "load-fails"}/${report.status}`;
    counts[key] = (counts[key] ?? 0) + 1;
    const line = text.slice(0, m.index).split("\n").length;
    const interesting =
      all || (loads && report.status !== "verified") || (!loads && report.status === "verified");
    if (!interesting) continue;
    console.log(`--- ${file}:${line} [${key}] ${loadErr}`);
    for (const d of report.diagnostics) console.log("   " + formatDiagnostic(d));
  }
}
console.log(counts);
