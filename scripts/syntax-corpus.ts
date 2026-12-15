// Regenerate the syntax corpus shared with the Rust parser (see test/syntax-corpus.ts).
//   node scripts/syntax-corpus.ts
import { writeFileSync } from "node:fs";
import { corpusFixture, FIXTURE_PATH } from "../test/syntax-corpus.ts";

writeFileSync(FIXTURE_PATH, corpusFixture());
console.log(`wrote ${FIXTURE_PATH}`);
