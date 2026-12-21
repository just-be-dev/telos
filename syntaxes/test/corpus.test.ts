// Every Telos sample in the repository (.telos files and ```telos fences)
// tokenizes without a runaway regex, closes all regions by the next top-level
// declaration, and marks nothing illegal except the cases that are errors.
import { describe, expect, it, layer } from "@effect/vitest";
import * as Effect from "effect/Effect";
import { collect, fences } from "../src/corpus.ts";
import { layer as textMateLayer, TextMate } from "../src/textmate.ts";

/** Samples that are meant to be rejected and contain the illegal token. */
const EXPECTED_ILLEGAL = new Set([
  "conformance/extensions/cases/interpolation/escape-and-rejection.telos",
]);

/** Appended to every sample: it must open at the root with nothing left over. */
const PROBE = "fn __probe() {}";

describe("fences", () => {
  it("finds telos fences, with info strings, and skips others", () => {
    const md = [
      "```telos",
      "let a = 1",
      "```",
      "```rust",
      "```telos inside rust",
      "```",
      "~~~telos nofmt",
      "let b = 2",
      "~~~",
    ].join("\n");
    expect(fences(md)).toEqual([
      { line: 1, text: "let a = 1" },
      { line: 7, text: "let b = 2" },
    ]);
  });
});

layer(textMateLayer)("corpus", (it) => {
  it.effect(
    "tokenizes every Telos sample in the repository",
    () =>
      Effect.gen(function* () {
        const tm = yield* TextMate;
        const samples = yield* collect();
        expect(samples.filter((s) => s.kind === "file").length).toBeGreaterThan(100);
        expect(samples.filter((s) => s.kind === "fence").length).toBeGreaterThan(50);

        const slow: Array<string> = [];
        const unclosed: Array<string> = [];
        const illegal: Array<string> = [];
        for (const sample of samples) {
          const result = yield* tm.tokenize(`${sample.text}\n${PROBE}`);
          result.lines.forEach((line, i) => {
            if (line.stoppedEarly) slow.push(`${sample.label} line ${i + 1}`);
          });
          const probe = result.tokens.find((t) => t.text === "__probe");
          if (result.finalDepth !== 1 || probe?.scopes.length !== 3) {
            unclosed.push(`${sample.label}: ${probe?.scopes.join(" ")}`);
          }
          if (!EXPECTED_ILLEGAL.has(sample.label)) {
            for (const t of result.tokens) {
              if (t.scopes.some((s) => s.startsWith("invalid."))) {
                illegal.push(
                  `${sample.label}:${t.line + 1}:${t.start + 1} ${JSON.stringify(t.text)}`,
                );
              }
            }
          }
        }
        expect(slow).toEqual([]);
        expect(unclosed).toEqual([]);
        expect(illegal).toEqual([]);
      }),
    60_000,
  );
});
