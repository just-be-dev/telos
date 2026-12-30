// Pages of the UI library (lib/ui) as a server gives them: `ui.page` and `ui.local`.
import { readFileSync } from "node:fs";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { pages } from "telos-js/ui";
import { compiled } from "../src/compiled.ts";
import { memoryModules, TelosWasm, type Program } from "../src/wasm/index.ts";
import { loadTelosWasm } from "../src/wasm/node.ts";
import { printNodes } from "../lib/ui/host/html.ts";
import { UnsafeTree, type HostNode } from "../lib/ui/host/nodes.ts";
import { Page } from "../lib/ui/host/testing.ts";
import { COMPILER, evaluate } from "./support/compiler.ts";

const PROGRAM = `import ui
import ui {Page}

fn site(title: String, words: String, address: String) -> String requires Page {
    let head = { title, description: words, language: "en", styles: ["/a.css?b=1&c"] }
    ui.page(head) {
        ui.h1 {
            ui.text(title)
        }
        ui.link(address) {
            ui.class(words)
            ui.text(words)
        }
        ui.image(address, words)
    }
}

fn form() -> String requires Page {
    ui.page({ title: "", description: "", language: "en", styles: [] }) {
        ui.input {
            ui.attr("type", "checkbox")
            ui.checked(true)
        }
        ui.input {
            ui.value("a \\"b\\"")
            ui.disabled(true)
        }
        ui.input {
            ui.checked(false)
            ui.disabled(false)
        }
        ui.el("pre") {
            ui.text("\\n x")
        }
    }
}

fn choosing(chosen: String, note: String) -> String requires Page {
    ui.page({ title: "", description: "", language: "en", styles: [] }) {
        ui.select {
            ui.value(chosen)
            ui.option("a", "A")
            ui.option("b\\"", "B")
            ui.option("b\\"", "B again")
        }
        ui.textarea {
            ui.attr("rows", "2")
            ui.value(note)
        }
    }
}

fn wrong() -> String requires Page {
    ui.page({ title: "", description: "", language: "en", styles: [] }) {
        ui.el("script") {
            ui.text("alert(1)")
        }
    }
}
`;

const ui = readFileSync(new URL("../lib/ui/telos/ui.telos", import.meta.url), "utf8");
const modules = memoryModules({ main: PROGRAM, ui });
let interpreted: Program;
let javascript: Program;
beforeAll(async () => {
  interpreted = (await loadTelosWasm()).loadModulesSync("main", modules);
  const compiler = TelosWasm.instantiateSync(COMPILER);
  javascript = compiled(await evaluate(compiler.loadModulesSync("main", modules).compile()));
});

const run = async (program: Program, entry: string, ...args: Array<string>): Promise<string> =>
  String(await program.run(entry, args, pages()));

describe.each([
  ["on the runtime", () => interpreted],
  ["as JavaScript", () => javascript],
])("a page %s", (_, program) => {
  it("is a whole document, with everything in it escaped", async () => {
    const words = `<b a="1">&amp;'`;
    const escaped = `&lt;b a=&quot;1&quot;&gt;&amp;amp;'`;
    expect(await run(program(), "site", "</title><script>", words, "/x?a=1&b")).toBe(
      `<!doctype html>\n<html lang="en"><head><meta charset="utf-8">` +
        `<meta name="viewport" content="width=device-width, initial-scale=1">` +
        `<title>&lt;/title&gt;&lt;script&gt;</title>` +
        `<meta name="description" content="${escaped}">` +
        `<link rel="stylesheet" href="/a.css?b=1&amp;c"></head><body>` +
        `<h1>&lt;/title&gt;&lt;script&gt;</h1>` +
        `<a href="/x?a=1&amp;b" class="${escaped}">${escaped}</a>` +
        `<img src="/x?a=1&amp;b" alt="${escaped}"></body></html>`,
    );
  });

  it("has the state of fields, and the first line break of a pre", async () => {
    expect(await run(program(), "form")).toContain(
      `<body><input type="checkbox" checked><input value="a &quot;b&quot;" disabled><input>` +
        `<pre>\n\n x</pre></body>`,
    );
  });

  it("has the option that is chosen, and the text of a text area", async () => {
    const options = (a: string, b: string) =>
      `<select><option value="a"${a}>A</option><option value="b&quot;"${b}>B</option>` +
      `<option value="b&quot;">B again</option></select>`;
    // The parser drops the first line break of a text area.
    expect(await run(program(), "choosing", 'b"', "\n</textarea>")).toContain(
      `<body>${options("", ' selected=""')}<textarea rows="2">\n\n&lt;/textarea&gt;</textarea></body>`,
    );
    expect(await run(program(), "choosing", "c", "")).toContain(options("", ""));
  });

  it("isn't given if it has something that the browser wouldn't draw", async () => {
    await expect(run(program(), "wrong")).rejects.toThrow("tag <script> is not drawn");
  });
});

describe("an address", () => {
  const link = (href: string): string => {
    const value = { tag: "a", key: "", props: [], listeners: [], children: [] };
    const node: HostNode = {
      _tag: "HostEl",
      value: { ...value, attrs: [{ name: "href", value: href }] },
    };
    return printNodes([node]);
  };

  it.each([
    "/a",
    "a/b:c",
    "?q=a:b",
    "#a:b",
    "",
    "https://a.b/c",
    "MAILTO:a@b.c",
    "tel:+1",
    "//a.b",
  ])("%j is drawn", (href) => {
    expect(link(href)).toBe(`<a href="${href}"></a>`);
  });

  it.each([
    "javascript:alert(1)",
    " JavaScript:alert(1)",
    "java\nscript:alert(1)",
    "\u0001javascript:x",
    "data:text/html,x",
    "vbscript:x",
    "blob:x",
  ])("%j is left out, and the link stays", (href) => {
    expect(link(href)).toBe("<a></a>");
  });

  it("is only for the elements that have one", () => {
    const value = { tag: "p", key: "", props: [], listeners: [], children: [] };
    const attrs = [{ name: "href", value: "/" }];
    expect(() => printNodes([{ _tag: "HostEl", value: { ...value, attrs } }])).toThrow(UnsafeTree);
  });
});

describe("a component", () => {
  let page: Page | undefined;
  afterEach(async () => {
    await page?.close();
    page = undefined;
  });

  it("can have its next state for messages", async () => {
    const counter = `import ui

fn main() {
    ui.local(1) fn(count) {
        ui.button {
            ui.on_click(count + 1)
            ui.text("Add")
        }
        ui.text("{count} so far")
    }
}
`;
    const telos = await loadTelosWasm();
    page = await Page.open(
      telos.loadModulesSync("main", memoryModules({ main: counter, ui })),
      "main",
    );
    await page.click("Add");
    await page.click("Add");
    expect(page.text).toContain("3 so far");
  });
});
