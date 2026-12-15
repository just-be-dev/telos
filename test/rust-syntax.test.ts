// The Rust parser (crates/telos-syntax) is checked against a corpus recorded from
// this parser. This side proves the recording is current: if it fails, the parser or
// a corpus program changed; run `node scripts/syntax-corpus.ts` and commit the fixture,
// then `cargo test -p telos-syntax` shows whether the Rust parser still agrees.

import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import { corpusFixture, FIXTURE_PATH } from "./syntax-corpus.ts";

describe("syntax corpus shared with the Rust parser", () => {
  it("is current", () => {
    const recorded = readFileSync(new URL(`../${FIXTURE_PATH}`, import.meta.url), "utf8");
    const fresh = corpusFixture();
    assert.isTrue(
      recorded === fresh,
      `${FIXTURE_PATH} is stale: run \`node scripts/syntax-corpus.ts\``,
    );
  });
});
