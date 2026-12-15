// Regenerate the evaluation corpus shared with the Rust runtime (see test/runtime-corpus.ts).
//   node scripts/runtime-corpus.ts
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { RUNTIME_FIXTURE_PATH, runtimeFixture } from "../test/runtime-corpus.ts";

mkdirSync(dirname(RUNTIME_FIXTURE_PATH), { recursive: true });
writeFileSync(RUNTIME_FIXTURE_PATH, runtimeFixture());
console.log(`wrote ${RUNTIME_FIXTURE_PATH}`);
