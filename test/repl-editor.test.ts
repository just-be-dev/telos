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

  it("tells the bars of a trailing closure from the operators with a bar", () => {
    expect(tokens("any(xs) |x| { x } || ys |> f")).toEqual([
      "any:variableName",
      "(:",
      "xs:variableName",
      "):",
      "|:",
      "x:variableName",
      "|:",
      "{:",
      "x:variableName",
      "}:",
      "||:operator",
      "ys:variableName",
      "|>:operator",
      "f:variableName",
    ]);
  });

  it("highlights while and import", () => {
    expect(tokens("while ready {")).toEqual(["while:keyword", "ready:variableName", "{:"]);
    expect(tokens("import std")).toEqual(["import:keyword", "std:variableName"]);
  });

  it("highlights loop, break, continue and return", () => {
    for (const word of ["loop", "break", "continue", "return"]) {
      expect(tokens(word)).toEqual([`${word}:keyword`]);
    }
  });

  it("reads the path of an import as one text", () => {
    expect(tokens("import https://a.b/c-d?e=1 {in as x} // f")).toEqual([
      "import:keyword",
      "https://a.b/c-d?e=1:variableName",
      "{:",
      "in:keyword",
      "as:keyword",
      "x:variableName",
      "}:",
      "// f:comment",
    ]);
    expect(tokens("import std/list.{map}")).toEqual([
      "import:keyword",
      "std/list:variableName",
      ".:",
      "{:",
      "map:variableName",
      "}:",
    ]);
    expect(tokens('import "a // {b}" as c').slice(0, 2)).toEqual([
      "import:keyword",
      '"a // {b}":string',
    ]);
    expect(tokens("import // none")).toEqual(["import:keyword", "// none:comment"]);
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
    expect(toks).toContainEqual({ text: "Shop", style: "typeName" });
  });
});

describe("REPL input history highlighting", () => {
  const render = async (source: string): Promise<string> => {
    const { Html, HtmlServer } = await import("@effect/ui/html");
    const { Effect, Schema } = await import("effect");
    const { highlighted } = await import("../site/highlight.ts");
    const Def = Html.component({ name: "Probe", model: Schema.Struct({}), message: Schema.Never });
    const Probe = Def.make({
      init: () => ({}),
      update: {},
      view: (h) => h.pre.class("code-in").children(...highlighted(h, source)),
    });
    const page = await Effect.runPromise(HtmlServer.renderToHtml(Probe, {}, { static: true }));
    return page.html;
  };
  const textOf = (html: string): string =>
    html
      .replace(/<[^>]*>/g, "")
      .replaceAll("&lt;", "<")
      .replaceAll("&gt;", ">")
      .replaceAll("&quot;", '"')
      .replaceAll("&#39;", "'")
      .replaceAll("&amp;", "&");

  it("colors every submitted example and keeps its exact text", async () => {
    const { EXAMPLES } = await import("../repl/examples.ts");
    const atm = EXAMPLES.find((e) => e.steps.some((i) => i.includes("type Atm")));
    expect(atm).toBeDefined();
    for (const example of EXAMPLES) {
      for (const input of example.steps) {
        const html = await render(input);
        expect(textOf(html)).toBe(input);
      }
    }
    const html = await render(atm?.steps.find((i) => i.includes("type Atm")) ?? "");
    expect(html).toContain('<span class="tok-keyword">effect</span>');
    expect(html).toContain('<span class="tok-keyword">type</span>');
    expect(html).toContain('<span class="tok-type">ATM</span>');
    expect(html).toContain('<span class="tok-operator">=&gt;</span>');
  });

  it("renders malformed code and markup-like text as text, never as HTML", async () => {
    const source = 'let x = "<img src=x onerror=alert(1)> & \\"\n  fn (( <b>bold</b>\n\t// done';
    const html = await render(source);
    expect(textOf(html)).toBe(source);
    expect(html).not.toContain("<img");
    expect(html).not.toContain("<b>");
    expect(html).toContain('<span class="tok-comment">// done</span>');
  });
});
