// The browser's renderer of lib/ui, on trees that a program could send: what it does to the focus, which only a browser has.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { CHROME, openChrome, type Chrome } from "./support/chrome.ts";

const RENDERER = fileURLToPath(new URL("../lib/ui/host/renderer.ts", import.meta.url));

/** Draws with `draw(p("..."), field, row("a"))` and keeps what the renderer reports in `events`. */
const PAGE = `
import { Renderer } from ${JSON.stringify(RENDERER)};
const element = (tag, id, key, children) => ({
  _tag: "HostEl",
  value: {
    tag, key, children, props: [],
    attrs: id === "" ? [] : [{ name: "id", value: id }],
    listeners: ["keydown", "focusout"].map((event, handler) => ({ event, handler })),
  },
});
const text = (value) => ({ _tag: "HostText", value });
const events = [];
const renderer = new Renderer(document.querySelector("main"), (event) => events.push(event));
Object.assign(window, {
  events,
  draw: (...nodes) => renderer.render(nodes),
  field: element("input", "field", "", []),
  p: (line) => element("p", "", "", [text(line)]),
  row: (key) => element("li", "", key, [element("input", key, "", [])]),
});
`;

describe.skipIf(CHROME === undefined)("the renderer", () => {
  let chrome: Chrome;
  let html: string;

  beforeAll(async () => {
    const work = mkdtempSync(join(tmpdir(), "telos-renderer-"));
    try {
      const entry = join(work, "page.ts");
      writeFileSync(entry, PAGE);
      const script = execFileSync("bun", ["build", "--target=browser", "--minify", entry], {
        encoding: "utf8",
      });
      html = `<!doctype html><main></main><script type="module">${script}</script>`;
    } finally {
      rmSync(work, { recursive: true });
    }
    chrome = await openChrome();
  }, 60_000);
  afterAll(() => chrome?.close());
  beforeEach(() => chrome.goto(`data:text/html,${encodeURIComponent(html)}`));

  const focused = () => chrome.page<string>("document.activeElement.id");
  const shown = () =>
    chrome.page<string>(
      "Array.from(document.querySelector('main').children, (e) => e.textContent || e.firstChild?.id || e.id).join(' ')",
    );

  it("leaves a field alone when a line comes or goes around it", async () => {
    await chrome.page(`draw(field, p("hint")); document.querySelector("#field").focus()`);
    await chrome.type("so far");
    for (const [nodes, text] of [
      [`p("error"), field, p("hint")`, "error field hint"],
      [`field, p("hint")`, "field hint"],
      [`p("error"), field`, "error field"],
      [`p("one"), p("two"), field, p("hint")`, "one two field hint"],
    ]) {
      await chrome.page(`draw(${nodes})`);
      expect([await shown(), await focused()]).toEqual([text, "field"]);
    }
    expect(await chrome.page("document.querySelector('#field').value")).toBe("so far");
    expect(await chrome.page("events.length")).toBe(0);
  });

  it("orders rows around the one with the focus", async () => {
    await chrome.page(`draw(..."abcd".split("").map(row)); document.querySelector("#d").focus()`);
    for (const order of ["dabc", "bdca", "ad", "xdya", "abcdefg", "gfedcba"]) {
      await chrome.page(`draw(...${JSON.stringify(Array.from(order))}.map(row))`);
      expect([await shown(), await focused()]).toEqual([Array.from(order).join(" "), "d"]);
    }
    // It was never moved, so nothing says that it lost the focus.
    expect(await chrome.page("events.length")).toBe(0);
  });

  it("leaves the keys of an input method to it", async () => {
    const press = (options: string) =>
      chrome.page(
        `document.querySelector("#field").dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, ${options} }))`,
      );
    await chrome.page("draw(field)");
    await press("isComposing: true");
    await press("keyCode: 229");
    expect(await chrome.page("events.length")).toBe(0);
    await press("");
    expect(await chrome.page("events.length")).toBe(1);
    expect(chrome.problems).toEqual([]);
  });
});
