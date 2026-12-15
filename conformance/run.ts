// Reference runner for the portable conformance corpus.
//
//   node conformance/run.ts                 verify every case against the TS reference
//   node conformance/run.ts calls/ machines verify cases whose id starts with a filter
//   node conformance/run.ts --capture ids   (re)write expectations of the named cases
//   node conformance/run.ts --schema        regenerate conformance/case.schema.json
//   node conformance/run.ts --spec [ids]    the same for the spec-mode split fixtures
//                                           (conformance/spec/cases), with or without --capture
//
// Exit status 1 when a case does not match or cannot run.

import { writeFileSync } from "node:fs";
import * as Effect from "effect/Effect";
import {
  CASES,
  SCHEMA_FILE,
  SPEC_CASES,
  capture,
  jsonSchema,
  listCases,
  verify,
} from "./runner/corpus.ts";

const argv = process.argv.slice(2);
const flags = new Set(argv.filter((a) => a.startsWith("--")));
const filters = argv.filter((a) => !a.startsWith("--"));

const program = Effect.gen(function* () {
  if (flags.has("--schema")) {
    writeFileSync(SCHEMA_FILE, jsonSchema());
    yield* Effect.log(`wrote ${SCHEMA_FILE}`);
    return 0;
  }
  const files = listCases(flags.has("--spec") ? SPEC_CASES : CASES).filter(
    (f) => filters.length === 0 || filters.some((p) => f.id.startsWith(p)),
  );
  if (flags.has("--capture")) {
    if (filters.length === 0) {
      yield* Effect.logError("--capture needs at least one case id or prefix");
      return 1;
    }
    let failed = 0;
    for (const file of files) {
      const done = yield* capture(file).pipe(
        Effect.as(true),
        Effect.catchTag("HarnessError", (e) =>
          Effect.sync(() => {
            console.log(`FAIL ${file.id}\n     ${e.message}`);
            return false;
          }),
        ),
      );
      if (done) console.log(`captured ${file.id}`);
      else failed++;
    }
    return failed === 0 ? 0 : 1;
  }
  let failed = 0;
  const tiers = { normative: 0, legacy: 0 };
  for (const file of files) {
    const outcome = yield* verify(file).pipe(
      Effect.map((v) => ({ ok: v.mismatches.length === 0, v, problems: v.mismatches })),
      Effect.catchTag("HarnessError", (e) =>
        Effect.succeed({ ok: false, v: null, problems: [e.message] }),
      ),
    );
    if (outcome.v !== null) {
      for (const run of outcome.v.case.runs) tiers[run.tier ?? outcome.v.case.tier]++;
    }
    console.log(`${outcome.ok ? "ok  " : "FAIL"} ${file.id}`);
    for (const p of outcome.problems) console.log(`     ${p}`);
    if (!outcome.ok) failed++;
  }
  console.log(
    `\n${files.length - failed}/${files.length} cases match; runs: ${tiers.normative} normative, ${tiers.legacy} legacy`,
  );
  return failed === 0 ? 0 : 1;
});

process.exitCode = await Effect.runPromise(program);
