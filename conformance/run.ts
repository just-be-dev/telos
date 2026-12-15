// Structural check of the portable conformance corpus, and the schema generator.
//
//   node conformance/run.ts                 decode every case strictly against runner/fixture.ts
//   node conformance/run.ts calls/ machines only cases whose id starts with a filter
//   node conformance/run.ts --spec [ids]    the spec-mode split fixtures (conformance/spec/cases)
//   node conformance/run.ts --schema        regenerate conformance/case.schema.json
//
// It never runs a case. The expectations were recorded from the TypeScript
// reference interpreter, which has since been removed; the Rust runner
// (`cargo run -p telos-conformance`) executes them against the Rust crates.
//
// Exit status 1 when a case is malformed or its source is missing.

import { writeFileSync } from "node:fs";
import * as Effect from "effect/Effect";
import {
  CASES,
  SCHEMA_FILE,
  SPEC_CASES,
  jsonSchema,
  listCases,
  validate,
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
  if (flags.has("--capture")) {
    yield* Effect.logError(
      "--capture recorded expectations from the TypeScript reference, which is gone; write expectations by hand",
    );
    return 1;
  }
  const files = listCases(flags.has("--spec") ? SPEC_CASES : CASES).filter(
    (f) => filters.length === 0 || filters.some((p) => f.id.startsWith(p)),
  );
  let failed = 0;
  const tiers = { normative: 0, legacy: 0 };
  for (const file of files) {
    const problem = yield* validate(file).pipe(
      Effect.map((c) => {
        for (const run of c.runs) tiers[run.tier ?? c.tier]++;
        return null;
      }),
      Effect.catchTag("HarnessError", (e) => Effect.succeed(e.message)),
    );
    if (problem !== null) {
      console.log(`FAIL ${file.id}\n     ${problem}`);
      failed++;
    }
  }
  console.log(
    `${files.length - failed}/${files.length} cases well-formed; runs: ${tiers.normative} normative, ${tiers.legacy} legacy`,
  );
  return failed === 0 && files.length > 0 ? 0 : 1;
});

process.exitCode = await Effect.runPromise(program);
