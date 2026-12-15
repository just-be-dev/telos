// The Rust core (crates/telos-core) reports positions in the same units as this
// lexer: 1-based line, 1-based UTF-16 column. Both sides check one fixture; this
// side proves the TypeScript lexer still produces it.

import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import { tokenize } from "../src/lexer.ts";

const fixture = readFileSync(
  new URL("../crates/telos-core/tests/fixtures/js-positions.txt", import.meta.url),
  "utf8",
);

interface Case {
  readonly source: string;
  readonly tokens: Array<string>;
}

const cases: Array<Case> = [];
for (const line of fixture.split("\n")) {
  if (line.startsWith("source ")) {
    const source: unknown = JSON.parse(line.slice("source ".length));
    if (typeof source !== "string") throw new Error(`bad fixture line ${line}`);
    cases.push({ source, tokens: [] });
  } else if (line.startsWith("token ")) {
    cases.at(-1)?.tokens.push(line.slice("token ".length));
  }
}

/** `byteOffset line col` for each token, end of input included. */
const positions = (source: string): Array<string> => {
  const lines = source.split("\n");
  return tokenize(source).map((t) => {
    let index = t.col - 1;
    for (const text of lines.slice(0, t.line - 1)) index += text.length + 1;
    return `${Buffer.byteLength(source.slice(0, index))} ${t.line} ${t.col}`;
  });
};

describe("positions shared with the Rust core", () => {
  it("has cases", () => {
    assert.isAtLeast(cases.length, 5);
  });

  for (const c of cases) {
    it(`matches the lexer for ${JSON.stringify(c.source)}`, () => {
      assert.deepStrictEqual(positions(c.source), c.tokens);
    });
  }
});
