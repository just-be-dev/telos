// Structural check of the extension corpus (acceptance cases for features the
// original TypeScript prototype did not implement). It never runs a case: the expectations
// come from the spec, not from an implementation.
//
//   node conformance/extensions/check.ts               validate cases, pending files and index.json
//   node conformance/extensions/check.ts --readme      also compare the bullets with README.md "Not implemented" at the index's rev (needs git);
//                                                      entries marked `added` come after them and are not compared
//
// Exit status 1 when anything is malformed or the index disagrees with the files.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as Fixture from "../runner/fixture.ts";

const ROOT = dirname(fileURLToPath(import.meta.url));
const CASES = join(ROOT, "cases");
const PENDING = join(ROOT, "pending");

const PendingEntry = Schema.Struct({
  id: Schema.String,
  needs: Schema.Literals(["host-protocol", "spec-decision"]),
  gap: Schema.String,
});

const Bullet = Schema.Struct({
  id: Schema.String,
  readme: Schema.String,
  /** A feature added after the README's rev: the commit that specified it. */
  added: Schema.optionalKey(Schema.String.check(Schema.isPattern(/^[0-9a-f]{7,40}$/))),
  spec: Schema.Array(Schema.String),
  positive: Schema.Array(Schema.String),
  negative: Schema.Array(Schema.String),
  pending: Schema.Array(PendingEntry),
});

const Index = Schema.Struct({
  format: Schema.Literal("telos-conformance-index/1"),
  readme: Schema.Struct({ rev: Schema.String, path: Schema.String, section: Schema.String }),
  provisional: Schema.Record(Schema.String, Schema.String),
  bullets: Schema.Array(Bullet),
});

const strict = { onExcessProperty: "error" } as const;

/** Ids (paths without extension) of the files below `dir` ending in `ext`. */
const list = (dir: string, ext: string): Array<string> => {
  const out: Array<string> = [];
  const walk = (d: string): void => {
    for (const entry of readdirSync(d, { withFileTypes: true })) {
      const path = join(d, entry.name);
      if (entry.isDirectory()) walk(path);
      else if (entry.name.endsWith(ext)) out.push(relative(dir, path).slice(0, -ext.length));
    }
  };
  if (existsSync(dir)) walk(dir);
  return out.sort();
};

const readJson = (path: string): unknown => JSON.parse(readFileSync(path, "utf8"));

/** The top-level bullets of a markdown section, continuation lines joined with one space. */
const sectionBullets = (markdown: string, section: string): Array<string> => {
  const start = markdown.indexOf(`\n## ${section}\n`);
  if (start < 0) return [];
  const body = markdown.slice(start + section.length + 5);
  const end = body.indexOf("\n## ");
  const items: Array<string> = [];
  for (const line of (end < 0 ? body : body.slice(0, end)).split("\n")) {
    if (line.startsWith("- ")) items.push(line.slice(2));
    else if (line.trim() !== "" && items.length > 0) items[items.length - 1] += ` ${line.trim()}`;
  }
  return items;
};

/** Problems in one decoded case that the schema cannot express. */
const caseProblems = (id: string, c: Fixture.Case): Array<string> => {
  const out: Array<string> = [];
  if (c.source !== `${id.split("/").at(-1)}.telos`)
    out.push(`source should be ${id.split("/").at(-1)}.telos`);
  if (!existsSync(join(CASES, dirname(id), c.source))) out.push(`missing source ${c.source}`);
  const name = id.split("/").at(-1);
  for (const [path, file] of Object.entries(c.modules ?? {})) {
    const plain = /^[a-z_][A-Za-z0-9_]*(\/[a-z_][A-Za-z0-9_]*)*$/.test(path);
    if (plain ? file !== `${name}/${path}.telos` : !file.startsWith(`${name}/`))
      out.push(`module ${path} should be ${name}/${plain ? path : "..."}.telos`);
    if (!existsSync(join(CASES, dirname(id), file))) out.push(`missing module ${file}`);
  }
  if (c.tier !== "normative") out.push("extension cases are normative");
  if ((c.spec ?? []).length === 0) out.push("no spec reference");
  if (c.check !== undefined && c.load === "ok")
    out.push("check reports are pinned only for negative extension cases");
  if (c.check !== undefined && c.load !== "ok" && c.load.failure.kind === "syntax")
    out.push("a syntax rejection has no check report (it does not parse)");
  if (c.check !== undefined && c.check.status !== "rejected")
    out.push("a negative case's check report is rejected");
  if (c.load !== "ok") {
    if (c.runs.length > 0) out.push("a program that fails to load has no runs");
    if (c.load.failure.loc !== null)
      out.push("load failure locations are not pinned for extensions");
    if (c.load.failure.message !== undefined)
      out.push("load failure messages are not pinned for extensions");
  } else if (c.runs.length === 0) out.push("a positive case needs at least one run");
  for (const run of c.runs) {
    const at = `run "${run.name}"`;
    if (run.mode === "call" && (run.capabilities !== undefined || run.script !== undefined))
      out.push(`${at}: call runs take no capabilities or script`);
    if (run.mode === "start") {
      const caps = new Set(run.capabilities ?? []);
      if (run.script === undefined) out.push(`${at}: start runs need a script`);
      for (const step of run.script ?? []) {
        if ("request" in step && !caps.has(step.request.effect))
          out.push(`${at}: request to ${step.request.effect}, which is not granted`);
      }
    }
  }
  return out;
};

const program = Effect.gen(function* () {
  const readme = process.argv.includes("--readme");
  const problems: Array<string> = [];
  const loads = new Map<string, boolean>();
  let runs = 0;
  // A case's other modules (`modules`) are sources without a JSON of their own.
  const moduleIds = new Set<string>();

  const caseIds = list(CASES, ".json");
  for (const id of caseIds) {
    const decoded = yield* Schema.decodeUnknownEffect(
      Fixture.Case,
      strict,
    )(readJson(join(CASES, `${id}.json`))).pipe(
      Effect.map((c) => ({ ok: c }) as const),
      Effect.catch((e) => Effect.succeed({ error: e.message } as const)),
    );
    if ("error" in decoded) {
      problems.push(`${id}: ${decoded.error}`);
      continue;
    }
    problems.push(...caseProblems(id, decoded.ok).map((p) => `${id}: ${p}`));
    loads.set(id, decoded.ok.load === "ok");
    for (const file of Object.values(decoded.ok.modules ?? {}))
      moduleIds.add(join(dirname(id), file).replace(/\.telos$/, ""));
    runs += decoded.ok.runs.length;
  }
  const strayTelos = list(CASES, ".telos").filter(
    (id) => !caseIds.includes(id) && !moduleIds.has(id),
  );
  problems.push(...strayTelos.map((id) => `cases/${id}.telos has no JSON`));

  const pendingIds = list(PENDING, ".telos");
  const index = yield* Schema.decodeUnknownEffect(
    Index,
    strict,
  )(readJson(join(ROOT, "index.json")));
  const seen = new Map<string, string>();
  const claim = (id: string, bullet: string): void => {
    const prior = seen.get(id);
    if (prior !== undefined) problems.push(`index: ${id} listed under ${prior} and ${bullet}`);
    seen.set(id, bullet);
  };
  const firstAdded = index.bullets.findIndex((b) => b.added !== undefined);
  if (firstAdded >= 0 && index.bullets.slice(firstAdded).some((b) => b.added === undefined))
    problems.push("index: README bullets must come before added features");
  for (const b of index.bullets) {
    if (b.positive.length + b.negative.length + b.pending.length === 0)
      problems.push(`index: bullet ${b.id} has no cases`);
    if (
      b.positive.length + b.negative.length > 0 &&
      (b.positive.length === 0 || b.negative.length === 0)
    )
      problems.push(`index: bullet ${b.id} needs both positive and negative cases`);
    for (const id of b.positive) {
      claim(id, b.id);
      if (loads.get(id) !== true)
        problems.push(`index: ${id} is not a loadable case (listed positive)`);
    }
    for (const id of b.negative) {
      claim(id, b.id);
      if (loads.get(id) !== false)
        problems.push(`index: ${id} is not a load rejection (listed negative)`);
    }
    for (const p of b.pending) {
      claim(p.id, b.id);
      if (!pendingIds.includes(p.id)) problems.push(`index: missing pending/${p.id}.telos`);
    }
  }
  for (const id of [...caseIds, ...pendingIds])
    if (!seen.has(id)) problems.push(`index: ${id} is not listed under any bullet`);

  if (readme) {
    const { rev, path, section } = index.readme;
    const text = execFileSync("git", ["show", `${rev}:${path}`], { cwd: ROOT, encoding: "utf8" });
    const bullets = sectionBullets(text, section);
    const listed = index.bullets.filter((b) => b.added === undefined);
    if (bullets.length !== listed.length)
      problems.push(
        `readme: ${path} at ${rev} has ${bullets.length} bullets under "${section}", the index ${listed.length}`,
      );
    bullets.forEach((text, n) => {
      if (listed[n]?.readme !== text)
        problems.push(`readme: bullet ${n + 1} differs from index entry ${listed[n]?.id}`);
    });
    console.log(`readme: ${bullets.length} bullets under "${section}" in ${path} at ${rev}`);
  }

  for (const p of problems) console.log(`FAIL ${p}`);
  console.log(
    `${caseIds.length} cases (${runs} runs), ${pendingIds.length} pending, ${index.bullets.length} bullets: ${
      problems.length === 0 ? "ok" : `${problems.length} problems`
    }`,
  );

  return problems.length === 0 ? 0 : 1;
});

process.exitCode = await Effect.runPromise(program);
