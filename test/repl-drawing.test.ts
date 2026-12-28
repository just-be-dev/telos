// The REPL's errors as the page draws them (repl/drawing.ts, repl/DrawingOut.ts). How the compiler
// draws is tested in blood/draw/; here the places must be where the reader typed them.
import { describe, expect, it } from "vitest";
import { DrawingOut } from "../repl/DrawingOut.ts";
import { NARROW, WIDE, pieces } from "../repl/drawing.ts";
import type { ReplError } from "../repl/engine.ts";
import { newEngine } from "./support/compiler.ts";
import { h, htmlOf } from "./support/html.ts";

/** The error of the last input, after the others. */
const errorOf = async (...inputs: ReadonlyArray<string>): Promise<ReplError> => {
  const repl = newEngine();
  let last = await repl.submit("");
  for (const input of inputs) last = await repl.submit(input);
  if (last.type !== "error") throw new Error(`expected an error, got ${JSON.stringify(last)}`);
  return last.error;
};
const plain = (drawn: string): string =>
  pieces(drawn)
    .map((p) => p.text)
    .join("");
const drawn = async (...inputs: ReadonlyArray<string>): Promise<string> => {
  const { drawing } = await errorOf(...inputs);
  if (drawing === undefined) throw new Error("not drawn");
  return `\n${plain(drawing.wide)}\n`;
};

describe("the REPL's drawn errors", () => {
  it("show the input as it was typed", async () => {
    expect(await drawn("let n = 2\nn + b")).toBe(`
Error: unknown-name

  × Unknown name b
   ╭─[<input>:2:5]
 1 │ let n = 2
 2 │ n + b
   ·     ─
   ╰────
`);
  });

  it("find a place on the first line, after wide characters", async () => {
    expect(await drawn('("数é😀", nope)')).toContain(`
 1 │ ("数é😀", nope)
   ·           ────
`);
  });

  it("say that an input ends too soon, where it ends", async () => {
    expect(await drawn("(1 +")).toContain(`
  × Unexpected end of input
   ╭─[<input>:1:5]
 1 │ (1 +
`);
  });

  it("find a place below an import", async () => {
    // An import is taken out before the rest is parsed. Its lines and its characters still count.
    const first = "// Sorts é.\nimport std/list {\n    sort,\n}\n\nfn top() { sort([2, 1]) }";
    expect(await drawn(`${first}\n\ntop()`)).toContain(`
   ╭─[<input>:8:1]
 8 │ top()
   · ───
   ╰────
`);
    expect(await drawn(`${first}\nimport std/option\nfn rest() { 1 + }`)).toContain(`
   ╭─[<input>:8:17]
 7 │ import std/option
 8 │ fn rest() { 1 + }
   ·                 ─
   ╰────
`);
  });

  it("show definitions by their names, with the lines of each", async () => {
    const defined = [
      "effect Clock =\n    | Now -> Int",
      "import std/list {map}",
      "// Asks.\nfn stamp() requires Clock {\n    Clock.Now\n}",
      "fn third(xs: List<Int>) -> Int { xs[3] }",
    ];
    const input = "fn a() -> Int { 1 }\n\n// Next.\nfn go() -> Int requires {} {\n    stamp()\n}";
    expect(await drawn(...defined, input)).toBe(`
Error: requirements

  × go needs Clock, which its signature doesn't list
   ╭─[<input>:5:5]
 4 │ fn go() -> Int requires {} {
 5 │     stamp()
   ·     ━━━┯━━━
   ·        ╰── needs Clock
 6 │ }
   ├─[stamp:3:5]
 2 │ fn stamp() requires Clock {
 3 │     Clock.Now
   ·     ────┬────
   ·         ╰── asks for it
 4 │ }
   ╰────
  help: write \`requires { Clock }\`, or handle Clock inside go
`);
    // While a program runs, too.
    expect(await drawn(...defined, "1\nthird([1])")).toContain(`
   ╭─[third:1:36]
 1 │ fn third(xs: List<Int>) -> Int { xs[3] }
   ·                                    ─
`);
  });

  it("fit the page, a phone's too", async () => {
    const { drawing } = await errorOf(
      "fn add(first: Int, second: Int, third: Int) -> Int { first + second + third }",
      'let result = add(1, add(1, 2, 3), "an argument that is a String and quite a long one too")',
    );
    for (const [text, width] of [
      [drawing?.wide, WIDE],
      [drawing?.narrow, NARROW],
    ] as const) {
      const longest = Math.max(
        ...plain(text ?? "")
          .split("\n")
          .map((line) => line.length),
      );
      expect(longest).toBeGreaterThan(width / 2);
      expect(longest).toBeLessThanOrEqual(width);
    }
  });

  it("are left out where there is no place, or only a wall of text", async () => {
    const repl = newEngine();
    expect(repl.answer("1")).toEqual({
      type: "error",
      error: { kind: "host", message: "Nothing is waiting for an answer" },
    });
    const error = await errorOf("a".repeat(5_000));
    expect(error.drawing).toBeUndefined();
  });

  it("keep hostile source text, and out of the colors", async () => {
    const { drawing } = await errorOf('"<img src=x>\u001b[31m\u202e" + nope');
    const all = pieces(drawing?.wide ?? "");
    expect(all.map((p) => p.text).join("")).toContain('"<img src=x>␛[31m�" + nope');
    // Every color is one that the page knows.
    expect(all.filter((p) => "ink" in p && p.ink === undefined)).toEqual([]);
  });
});

describe("a drawing on the page", () => {
  it("is for the eyes, and in words for a screen reader", async () => {
    const error = await errorOf(
      "effect Clock = | Now -> Int",
      "fn stamp() requires Clock { Clock.Now }",
      "fn go() -> Int requires {} { stamp() }",
    );
    if (error.drawing === undefined) throw new Error("not drawn");
    const html = htmlOf(DrawingOut(h, error, error.drawing));
    const [words = "", pictures = ""] = html.split('<div class="drawings" aria-hidden="true">');
    expect(words).toBe(
      '<div class="drawn"><div class="in-words">' +
        "<p>check error: go needs Clock, which its signature doesn't list</p>" +
        "<p>line 1, column 30</p>" +
        "<p>line 1, column 30: stamp() needs Clock</p>" +
        "<p>in the definition of stamp, line 1, column 29: Clock.Now asks for it</p>" +
        "<p>help: write `requires { Clock }`, or handle Clock inside go</p>" +
        "</div>",
    );
    expect(pictures).toMatch(/^<pre class="drawing wide">.*<\/pre><pre class="drawing narrow">/s);
    expect(pictures).toContain('<span class="ink-error">━━━┯━━━</span>');
  });

  it("gives a character of another font the columns that the drawing counts", async () => {
    const { drawing } = await errorOf('("数😀", nope)');
    const other = pieces(drawing?.wide ?? "").filter((p) => p.columns !== undefined);
    expect(other).toEqual([
      { text: "数", columns: 2 },
      { text: "😀", columns: 2 },
    ]);
  });
});
