// The Rust runtime (crates/telos-runtime) is checked against an evaluation corpus
// recorded from this interpreter. This side proves the recording is current: if it
// fails, the interpreter or a corpus program changed; run
// `node scripts/runtime-corpus.ts` and commit the fixture, then
// `cargo test -p telos-runtime` shows whether the Rust runtime still agrees.

import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import { RUNTIME_FIXTURE_PATH, runtimeFixture } from "./runtime-corpus.ts";

describe("evaluation corpus shared with the Rust runtime", () => {
  it("is current", () => {
    const recorded = readFileSync(new URL(`../${RUNTIME_FIXTURE_PATH}`, import.meta.url), "utf8");
    assert.isTrue(
      recorded === runtimeFixture(),
      `${RUNTIME_FIXTURE_PATH} is stale: run \`node scripts/runtime-corpus.ts\``,
    );
  });
});
