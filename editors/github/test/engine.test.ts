// The extension's engine (src/textmate.ts, browser RegExp) against vscode-textmate on
// Oniguruma, the pair VS Code uses, on every Telos sample in the repository: each line
// must get the same scopes on the same columns.
import { describe, expect, it, layer } from "@effect/vitest";
import * as Effect from "effect/Effect";
import { collect } from "../../../syntaxes/src/corpus.ts";
import { layer as referenceLayer, TextMate, type Token as RefToken } from "../../../syntaxes/src/textmate.ts";
import grammarJson from "../../../syntaxes/telos.tmLanguage.json" with { type: "json" };
import {
  compile,
  initialStack,
  rulesOf,
  tokenizeLine,
  tokenizeLines,
  type RawGrammar,
  UnsupportedGrammar,
} from "../src/textmate.ts";

const grammar = compile(grammarJson as RawGrammar);

/** A line as `start-end scopes` runs, merging neighbours with the same scopes. */
const runs = (tokens: ReadonlyArray<{ start: number; end: number; scopes: ReadonlyArray<string> }>) => {
  const out: Array<string> = [];
  let last: { start: number; end: number; key: string } | undefined;
  for (const t of tokens) {
    if (t.end <= t.start) continue;
    const key = t.scopes.join(" ");
    if (last !== undefined && last.key === key && last.end === t.start) {
      last.end = t.end;
      continue;
    }
    if (last !== undefined) out.push(`${last.start}-${last.end} ${last.key}`);
    last = { start: t.start, end: t.end, key };
  }
  if (last !== undefined) out.push(`${last.start}-${last.end} ${last.key}`);
  return out;
};

const ours = (text: string) => {
  const lines = text.split("\n").map((l) => (l.endsWith("\r") ? l.slice(0, -1) : l));
  return tokenizeLines(grammar, lines).lines.map((l) => runs(l.tokens));
};

const reference = (tokens: ReadonlyArray<RefToken>, lineCount: number) => {
  const byLine: Array<Array<RefToken>> = Array.from({ length: lineCount }, () => []);
  for (const t of tokens) byLine[t.line]?.push(t);
  return byLine.map((ts) => runs(ts));
};

describe("compile", () => {
  it("compiles the grammar", () => {
    expect(grammar.scopeName).toBe("source.telos");
    expect(rulesOf(grammar.root).length).toBeGreaterThan(5);
  });

  it("rejects what the engine does not implement", () => {
    const bad = (rule: object) => () =>
      compile({ scopeName: "x", patterns: [rule] } as RawGrammar);
    expect(bad({ begin: "a", while: "b" })).toThrow(UnsupportedGrammar);
    expect(bad({ include: "source.other" })).toThrow(UnsupportedGrammar);
    expect(bad({ include: "#missing" })).toThrow(UnsupportedGrammar);
    expect(bad({ begin: "a" })).toThrow(UnsupportedGrammar);
    expect(bad({ match: "(?<x" })).toThrow(UnsupportedGrammar);
  });

  it("carries a region across lines and resolves back-references in end", () => {
    const g = compile({
      scopeName: "t",
      patterns: [{ begin: "<<(\\w+)", end: "^\\1$", name: "heredoc", contentName: "body" }],
    });
    const { lines } = tokenizeLines(g, ["x <<EOF", "a+b", "EOF", "y"]);
    expect(lines.map((l) => runs(l.tokens))).toEqual([
      ["0-2 t", "2-7 t heredoc"],
      ["0-3 t heredoc body"],
      ["0-3 t heredoc"],
      ["0-1 t"],
    ]);
  });

  it("stops at the step budget and keeps the line's text covered", () => {
    const g = compile({ scopeName: "t", patterns: [{ match: "a", name: "a" }] });
    const r = tokenizeLine("a".repeat(100), initialStack(g), { stepsPerLine: 10 });
    expect(r.stoppedEarly).toBe(true);
    expect(r.tokens.at(-1)?.end).toBe(100);
  });

  it("survives a grammar that matches empty", () => {
    const g = compile({ scopeName: "t", patterns: [{ match: "(?=a)", name: "e" }, { begin: "(?=b)", end: "(?=c)" }] });
    expect(tokenizeLine("xabc", initialStack(g)).tokens.at(-1)?.end).toBe(4);
  });
});

layer(referenceLayer)("against vscode-textmate", (it) => {
  it.effect(
    "gives every corpus line the same scopes",
    () =>
      Effect.gen(function* () {
        const tm = yield* TextMate;
        const samples = yield* collect();
        expect(samples.length).toBeGreaterThan(500);
        let lines = 0;
        const diffs: Array<string> = [];
        for (const sample of samples) {
          const ref = yield* tm.tokenize(sample.text);
          const count = sample.text.split("\n").length;
          const expected = reference(ref.tokens, count);
          const actual = ours(sample.text);
          lines += count;
          for (let i = 0; i < count; i++) {
            const a = JSON.stringify(actual[i] ?? []);
            const e = JSON.stringify(expected[i] ?? []);
            if (a !== e && diffs.length < 10) {
              diffs.push(`${sample.label} line ${i + 1}\n  ours: ${a}\n  ref:  ${e}`);
            }
          }
        }
        expect(diffs).toEqual([]);
        expect(lines).toBeGreaterThan(10_000);
      }),
    120_000,
  );
});
