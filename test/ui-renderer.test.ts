// The browser's renderer of lib/ui, on trees that a program could send: what it does to the focus, to fields and to dialogs, which
// only a browser has.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { CHROME, openChrome, type Chrome } from "./support/chrome.ts";

const RENDERER = fileURLToPath(new URL("../lib/ui/host/renderer.ts", import.meta.url));

/**
 * Draws with `draw(p("..."), field, row("a"))` and keeps what the renderer reports in `events`. `adopt` is `draw` for what
 * a server printed, and `h` makes any element: a listener has the place of its event as its number.
 */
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
const h = (tag, { attrs = {}, on = "", ...props } = {}, ...children) => ({
  _tag: "HostEl",
  value: {
    tag, key: "", children,
    attrs: Object.entries(attrs).map(([name, value]) => ({ name, value })),
    props: Object.entries(props).map(([_tag, value]) => ({ _tag, value })),
    listeners: on.split(" ").filter(Boolean).map((event, handler) => ({ event, handler })),
  },
});
const events = [];
const main = document.querySelector("main");
const renderer = new Renderer(main, (event) => events.push(event));
Object.assign(window, {
  events,
  renderer,
  h,
  adopt: (html, ...nodes) => {
    main.replaceChildren();
    main.innerHTML = html;
    return (change) => {
      change?.();
      const adopting = new Renderer(main, () => {}, { adopt: true });
      adopting.render(nodes);
      return adopting.edited.map(([type, field]) => type + " " + (field.id || field.value));
    };
  },
  select: (value, options) =>
    h("select", { Value: value, on: "change" }, ...options.map((o) => h("option", { attrs: { value: o } }, text(o)))),
  radios: (chosen) =>
    h("fieldset", { on: "change" }, ...["yes", "no"].map((value) =>
      h("input", { attrs: { type: "radio", name: "again", id: value }, Value: value, Checked: chosen === value }))),
  modal: (key, handler) => {
    const node = h("dialog", {}, h("button", { attrs: { id: key } }), h("input", { attrs: { id: key + "-edit" } }));
    node.value.key = key;
    node.value.listeners = [{ event: "close", handler }];
    return node;
  },
  dialog: h("dialog", { on: "close" }, h("button", { attrs: { id: "inside" } })),
  opener: h("button", { attrs: { id: "opener" } }),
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

  it("drops a click on a button that's disabled by the time the program hears of it", async () => {
    await chrome.page(`window.send = (off) => h("button", { on: "click", Disabled: off });
      draw(p("one"), send(false)); window.button = document.querySelector("button")`);
    await chrome.page("button.click(); draw(p('two'), send(true))");
    expect(await chrome.page("events.map((e) => e.handler)")).toEqual([0]);
    // An island gives the clicks from before it was awake again with `tell`, one after another.
    expect(await chrome.page("renderer.tell('click', button)")).toBe(false);
    await chrome.page("draw(p('three'), send(false))");
    expect(await chrome.page("renderer.tell('click', button)")).toBe(true);
    expect(await chrome.page("events.length")).toBe(2);
  });

  it("has a select hold a value that came with its option", async () => {
    const value = () => chrome.page("document.querySelector('select').value");
    await chrome.page(
      `draw(select("b", ["a", "b"])); window.first = document.querySelector("select")`,
    );
    expect(await value()).toBe("b");
    await chrome.page(`draw(select("d", ["c", "d"]))`);
    expect(await value()).toBe("d");
    // Nothing is chosen then, rather than something the program doesn't know of.
    await chrome.page(`draw(select("e", ["c", "d"]))`);
    expect(await value()).toBe("");
    expect(await chrome.page("window.first === document.querySelector('select')")).toBe(true);
  });

  it("tells what's around radio buttons which one was chosen", async () => {
    await chrome.page(`draw(radios("yes"))`);
    await chrome.click("#no");
    expect(await chrome.page("events.map((e) => [e.value, e.checked])")).toEqual([["no", true]]);
    await chrome.page(`draw(radios("yes"))`);
    expect(await chrome.page("document.querySelector('#yes').checked")).toBe(true);
  });

  it("keeps an edit that the program hasn't heard of", async () => {
    await chrome.page(`window.fields = (name, again) => [
      h("input", { attrs: { id: "name" }, on: "input", Value: name }), radios(again)];
      draw(...fields("", "yes")); document.querySelector("#name").focus()`);
    await chrome.type("ab");
    await chrome.click("#no");
    // What it draws for the `a`, while it still has to hear of the rest.
    await chrome.page(
      `renderer.render(fields("a", "yes"), { ahead: [document.querySelector("#name"), document.querySelector("#no")] })`,
    );
    const held = () =>
      chrome.page("[document.querySelector('#name').value, document.querySelector('#no').checked]");
    expect(await held()).toEqual(["ab", true]);
    await chrome.page(`draw(...fields("a", "yes"))`);
    expect(await held()).toEqual(["a", false]);
  });

  it("opens a dialog in front of the page, and gives the focus back after", async () => {
    await chrome.page(
      `draw(opener); document.querySelector("#opener").focus(); draw(opener, dialog)`,
    );
    expect(await chrome.page("document.querySelector('dialog').matches(':modal')")).toBe(true);
    expect(await focused()).toBe("inside");
    await chrome.key("Escape", "Escape", 27);
    await chrome.until("events.length > 0", "the wish to close it");
    // It's up to the program, so a view that still has it shows it.
    await chrome.page("draw(opener, dialog)");
    expect(await chrome.page("document.querySelector('dialog').matches(':modal')")).toBe(true);
    await chrome.page("draw(opener)");
    expect(await chrome.page("document.querySelector('dialog')")).toBe(null);
    expect(await focused()).toBe("opener");
    expect(await chrome.page("events.length")).toBe(1);
    expect(chrome.problems).toEqual([]);
  });

  it("keeps the last dialog in front even when an earlier one appears later", async () => {
    await chrome.page(`
      draw(opener);
      document.querySelector("#opener").focus();
      draw(opener, modal("b", 2));
      draw(opener, modal("a", 1), modal("b", 2));
    `);
    expect(await focused()).toBe("b");
    await chrome.key("Escape", "Escape", 27);
    await chrome.until("events.length > 0", "the front dialog's close request");
    expect(await chrome.page("events.map(e => e.handler)")).toEqual([2]);
    await chrome.page('draw(opener, modal("a", 1))');
    expect(await focused()).toBe("a");
    await chrome.page("draw(opener)");
    expect(await focused()).toBe("opener");
    expect(chrome.problems).toEqual([]);
  });

  it("keeps a focused field when a dialog behind it goes away", async () => {
    await chrome.page(`
      draw(opener);
      document.querySelector("#opener").focus();
      draw(opener, modal("a", 1), modal("b", 2));
      document.querySelector("#b-edit").focus();
    `);
    await chrome.type("draft");
    await chrome.page('draw(opener, modal("b", 2))');
    expect(await focused()).toBe("b-edit");
    expect(await chrome.page("document.querySelector('#b-edit').value")).toBe("draft");
    expect(await chrome.page("events.length")).toBe(0);
    await chrome.page("draw(opener)");
    expect(await focused()).toBe("opener");
  });

  it("goes on from the fields that a server drew, with what was done to them", async () => {
    const HTML =
      `<select><option value="a">a</option><option value="b" selected>b</option></select>` +
      `<textarea id="t">\n\n one</textarea>` +
      `<fieldset><input type="radio" name="again" id="yes" value="yes" checked><input type="radio" name="again" id="no" value="no"></fieldset>`;
    const wake = (change: string) =>
      chrome.page(
        `adopt(${JSON.stringify(HTML)}, select("b", ["a", "b"]), h("textarea", { attrs: { id: "t" }, Value: "\\n one" }), radios("yes"))(${change})`,
      );
    expect(await wake("")).toEqual([]);
    expect(await chrome.page("document.querySelector('textarea').value")).toBe("\n one");
    const change = `document.querySelector("select").value = "a"; document.querySelector("#t").value = "two"; document.querySelector("#no").checked = true`;
    expect(await wake(`() => { ${change} }`)).toEqual([
      "change a",
      "input t",
      "change yes",
      "change no",
    ]);
    expect(await chrome.page("document.querySelector('textarea').value")).toBe("two");
  });
});
