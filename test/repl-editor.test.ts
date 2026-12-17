// The REPL editor's Telos tokenizer (a CodeMirror stream parser).
import { StringStream } from "@codemirror/language";
import { describe, expect, it } from "vitest";
import { telosTokenizer as parser } from "../repl/Editor.ts";

/** The non-blank tokens of one line, as `text:style` pairs. */
const tokens = (line: string): Array<string> => {
  const state = parser.startState?.(4) ?? null;
  const stream = new StringStream(line, 4, 4);
  const out: Array<string> = [];
  while (!stream.eol()) {
    const style = parser.token(stream, state);
    const text = stream.current();
    if (text.trim() !== "") out.push(`${text}:${style ?? ""}`);
    stream.start = stream.pos;
  }
  return out;
};

describe("REPL editor tokenizer", () => {
  it("reads inclusive ranges as integer, operator, integer", () => {
    expect(tokens("1..3")).toEqual(["1:number", "..:operator", "3:number"]);
    expect(tokens("-5..-1")).toEqual(["-:", "5:number", "..:operator", "-:", "1:number"]);
    expect(tokens("lo + 1..hi")).toEqual([
      "lo:variableName",
      "+:",
      "1:number",
      "..:operator",
      "hi:variableName",
    ]);
  });

  it("highlights for and in in a loop over a range", () => {
    expect(tokens("for n in 1..3 {")).toEqual([
      "for:keyword",
      "n:variableName",
      "in:keyword",
      "1:number",
      "..:operator",
      "3:number",
      "{:",
    ]);
  });

  it("keeps field access and spreads apart from ranges", () => {
    expect(tokens("game.row..game.row")).toEqual([
      "game:variableName",
      ".:",
      "row:variableName",
      "..:operator",
      "game:variableName",
      ".:",
      "row:variableName",
    ]);
    expect(tokens("requires ..R")).toEqual(["requires:keyword", "..:operator", "R:typeName"]);
    expect(tokens("input")).toEqual(["input:variableName"]);
  });
});

describe("homepage highlighting", () => {
  it("keeps the source text, newlines and indentation, and colors keywords", async () => {
    const { tokenize } = await import("../site/highlight.ts");
    const { LANDING_SOURCE } = await import("../site/source.ts");
    const toks = tokenize(LANDING_SOURCE);
    expect(toks.map((t) => t.text).join("")).toBe(LANDING_SOURCE);
    expect(toks).toContainEqual({ text: "effect", style: "keyword" });
    expect(toks).toContainEqual({ text: "Counter", style: "typeName" });
  });
});
