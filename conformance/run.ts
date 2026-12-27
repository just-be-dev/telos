// Structural check of the portable conformance corpora.
//
//   node conformance/run.ts                 decode every case strictly against runner/fixture.ts
//   node conformance/run.ts calls/ machines only cases whose id starts with a filter
//
// It never runs a case: the runner in blood/conformance does (`mise run conformance`).
//
// Exit status 1 when a case is malformed or its source is missing.

import * as Effect from "effect/Effect";
import { listCases, validate } from "./runner/corpus.ts";

const filters = process.argv.slice(2);

const program = Effect.gen(function* () {
  const files = listCases().filter(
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
