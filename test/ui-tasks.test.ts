// The Telos UI prototype (lib/ui/): the task list demo driven through its `Dom`
// effect with a headless port. Everything under test (views, state, handlers,
// component wiring) is Telos; the port only records trees and replays events.
import { readFileSync } from "node:fs";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { memoryModules, type Program } from "../src/wasm/index.ts";
import { loadTelosWasm } from "../src/wasm/node.ts";
import { ENTRY, MODULES, fileOf } from "../lib/ui/host/modules.ts";
import { audit, UnsafeTree } from "../lib/ui/host/renderer.ts";
import { HostNodeSchema } from "../lib/ui/host/protocol.ts";
import { Page, attrOf, elements, textOf } from "../lib/ui/host/testing.ts";

const sources = (overrides: Record<string, string> = {}): Record<string, string> => ({
  ...Object.fromEntries(
    MODULES.map((m) => [
      m,
      readFileSync(new URL(`../lib/ui/telos/${fileOf(m)}`, import.meta.url), "utf8"),
    ]),
  ),
  ...overrides,
});

let telos: Awaited<ReturnType<typeof loadTelosWasm>>;
let program: Program;
const open: Array<Page> = [];

beforeAll(async () => {
  telos = await loadTelosWasm();
  program = telos.loadModulesSync(ENTRY, memoryModules(sources()));
});

afterEach(async () => {
  for (const page of open.splice(0)) await page.close();
});

const start = async (): Promise<Page> => {
  const page = await Page.open(program, "main");
  open.push(page);
  return page;
};

/** The titles of the visible task rows, in order, with ✓ for done ones. */
const rows = (page: Page): Array<string> =>
  page
    .all((e) => e.tag === "li")
    .map(({ element }) => {
      const box = elements(element.children).find((e) => attrOf(e, "type") === "checkbox");
      const done = box?.props.some((p) => p._tag === "Checked" && p.value) ?? false;
      const title = elements(element.children).find((e) => attrOf(e, "class") === "title");
      const text = title === undefined ? "(editing)" : textOf(title.children);
      return done ? `✓ ${text}` : text;
    });

const add = async (page: Page, title: string): Promise<void> => {
  await page.type("new-task-title", title);
  await page.submit((e) => attrOf(e, "class") === "composer");
};

describe("task list demo", () => {
  it("needs the Dom effect as its only host capability", () => {
    // `View` (how views are written) is declared too, but answered inside Telos.
    expect(program.signature("main").requirements).toEqual(["Dom@ui"]);
  });

  it("draws the seeded tasks, counts and an empty status", async () => {
    const page = await start();
    expect(rows(page)).toEqual([
      "✓ Read the Effect UI docs",
      "Write the view in Telos",
      "Check focus and labels",
    ]);
    expect(page.text).toContain("2 tasks left");
    expect(page.text).toContain("Clear done (1)");
  });

  it("adds a trimmed task, clears the field, keeps focus there and announces it", async () => {
    const page = await start();
    await add(page, "   Ship the prototype  ");
    expect(rows(page).at(-1)).toBe("Ship the prototype");
    expect(page.byId("new-task-title").props).toContainEqual({ _tag: "Value", value: "" });
    expect(page.commands).toEqual([{ _tag: "Focus", value: "new-task-title" }]);
    expect(page.one((e) => attrOf(e, "role") === "status", "status").children).toEqual([
      { _tag: "HostText", value: "Added “Ship the prototype”." },
    ]);
  });

  it("refuses a blank title with an associated error message", async () => {
    const page = await start();
    await add(page, "   ");
    expect(rows(page)).toHaveLength(3);
    const field = page.byId("new-task-title");
    expect(attrOf(field, "aria-invalid")).toBe("true");
    expect(attrOf(field, "aria-describedby")).toBe("new-task-error");
    expect(page.byId("new-task-error").children).toEqual([
      { _tag: "HostText", value: "Write a title first." },
    ]);
    await page.type("new-task-title", "x");
    expect(attrOf(page.byId("new-task-title"), "aria-invalid")).toBeUndefined();
  });

  it("toggles a task through its checkbox and updates the counts", async () => {
    const page = await start();
    await page.fire(page.byId("task-2-done"), "change", { checked: true });
    expect(rows(page)).toEqual([
      "✓ Read the Effect UI docs",
      "✓ Write the view in Telos",
      "Check focus and labels",
    ]);
    expect(page.text).toContain("1 task left");
    expect(page.text).toContain("Clear done (2)");
  });

  it("filters by state and by a case-insensitive search together", async () => {
    const page = await start();
    await page.click("Active 2");
    expect(rows(page)).toEqual(["Write the view in Telos", "Check focus and labels"]);
    expect(attrOf(page.button("Active 2"), "aria-pressed")).toBe("true");
    expect(attrOf(page.button("All 3"), "aria-pressed")).toBe("false");
    await page.type("task-search", "  FOCUS ");
    expect(rows(page)).toEqual(["Check focus and labels"]);
    await page.click("Done 1");
    expect(rows(page)).toEqual([]);
    expect(page.text).toContain("No task matches this filter.");
  });

  it("renames in place: Escape cancels, a blank title is refused, Save keeps the new one", async () => {
    const page = await start();
    await page.click("Edit “Write the view in Telos”");
    expect(page.commands).toEqual([{ _tag: "Focus", value: "task-2-title" }]);
    await page.type("task-2-title", "Draft");
    await page.fire(page.byId("task-2-title"), "keydown", { key: "Escape" });
    expect(rows(page)[1]).toBe("Write the view in Telos");
    expect(page.commands).toEqual([{ _tag: "Focus", value: "task-2-edit" }]);

    await page.click("Edit “Write the view in Telos”");
    await page.type("task-2-title", "  ");
    await page.submit((e) => attrOf(e, "aria-label") === "Edit task");
    expect(rows(page)[1]).toBe("(editing)");

    await page.type("task-2-title", "Write the view, in Telos ");
    await page.submit((e) => attrOf(e, "aria-label") === "Edit task");
    expect(rows(page)[1]).toBe("Write the view, in Telos");
    expect(page.text).toContain("Renamed to “Write the view, in Telos”.");
  });

  it("keeps a row's half-typed edit while a filter hides it", async () => {
    const page = await start();
    await page.click("Edit “Check focus and labels”");
    await page.type("task-3-title", "Check focus");
    await page.click("Done 1");
    expect(rows(page)).toEqual(["✓ Read the Effect UI docs"]);
    await page.click("All 3");
    expect(page.byId("task-3-title").props).toContainEqual({ _tag: "Value", value: "Check focus" });
  });

  it("deletes a task and clears done ones, moving focus somewhere that exists", async () => {
    const page = await start();
    await page.click("Delete “Write the view in Telos”");
    expect(rows(page)).toEqual(["✓ Read the Effect UI docs", "Check focus and labels"]);
    expect(page.commands).toEqual([{ _tag: "Focus", value: "new-task-title" }]);
    await page.click("Clear done (1)");
    expect(rows(page)).toEqual(["Check focus and labels"]);
    const clear = page.button("Clear done (0)");
    expect(clear.props).toContainEqual({ _tag: "Disabled", value: true });
  });

  it("ignores events for handler numbers it did not draw", async () => {
    const page = await start();
    const before = page.renders;
    await page.sendRaw({ handler: 9999, value: "", key: "", checked: false });
    await page.sendRaw({ handler: -1, value: "", key: "", checked: false });
    // Unhandled keys in the edit field are ignored too.
    await page.click("Edit “Check focus and labels”");
    const editing = page.renders;
    await page.fire(page.byId("task-3-title"), "keydown", { key: "a" });
    expect(page.renders).toBe(editing);
    expect(editing).toBe(before + 1);
  });

  it("ignores a click that waited while its button went away", async () => {
    const list = telos.loadModulesSync(
      "list",
      memoryModules(
        sources({
          list: `import std/list {partition}
import ui
fn main() {
    let first = { model: ["a", "b", "c"], events: [], commands: [] }
    ui.mount(first, fn(items: List<String>, gone: String) {
        let (kept, _) = partition(items, fn(i: String) { i != gone })
        ui.set(kept)
    }) fn(items: List<String>) {
        for item in items {
            ui.button { ui.text(item)
             ui.on_click(item) }
        }
    }
}`,
        }),
      ),
    );
    const page = await Page.open(list, "main");
    open.push(page);
    const click = { handler: 0, value: "", key: "", checked: false };
    await page.sendRaw(click);
    await page.sendRaw(click);
    expect(page.text).toBe("bc");
    await page.click("b");
    expect(page.text).toBe("c");
  });

  it("keeps markup in titles as text", async () => {
    const page = await start();
    const title = `<img src=x onerror="alert(1)">`;
    await add(page, title);
    expect(rows(page).at(-1)).toBe(title);
    expect(page.all((e) => e.tag === "img")).toEqual([]);
  });

  it("labels every control", async () => {
    const page = await start();
    await page.click("Edit “Check focus and labels”");
    const all = elements(page.tree);
    const labelled = new Set(all.filter((e) => e.tag === "label").map((e) => attrOf(e, "for")));
    for (const input of all.filter((e) => e.tag === "input")) {
      expect(labelled.has(attrOf(input, "id")), attrOf(input, "id")).toBe(true);
    }
    for (const button of all.filter((e) => e.tag === "button")) {
      const name = attrOf(button, "aria-label") ?? textOf(button.children);
      expect(name.trim(), JSON.stringify(button.attrs)).not.toBe("");
    }
    expect(all.filter((e) => e.tag === "h1")).toHaveLength(1);
  });

  it("draws only trees the renderer accepts", async () => {
    const page = await start();
    expect(() => audit(page.tree)).not.toThrow();
  });
});

describe("renderer audit", () => {
  const el = (tag: string, attrs: Array<[string, string]> = [], events: Array<string> = []) => ({
    _tag: "HostEl" as const,
    value: {
      tag,
      key: "",
      attrs: attrs.map(([name, value]) => ({ name, value })),
      props: [],
      listeners: events.map((event, handler) => ({ event, handler })),
      children: [],
    },
  });

  it("refuses scripts, inline handlers, URL attributes and unknown events", () => {
    for (const node of [
      el("script"),
      el("iframe"),
      el("div", [["onclick", "alert(1)"]]),
      el("a", [["href", "javascript:alert(1)"]]),
      el("div", [["style", "x"]]),
      el("input", [["type", "file"]]),
      el("div", [], ["mouseover"]),
    ]) {
      expect(() => audit([node]), node.value.tag).toThrow(UnsafeTree);
    }
  });

  it("accepts aria attributes and the demo's events", () => {
    expect(() =>
      audit([
        el(
          "button",
          [
            ["aria-pressed", "true"],
            ["type", "button"],
          ],
          ["click", "keydown"],
        ),
      ]),
    ).not.toThrow();
  });

  it("decodes a nested tree with the protocol schema", async () => {
    const { Schema } = await import("effect");
    const decoded = Schema.decodeSync(HostNodeSchema)({
      _tag: "HostEl",
      value: { ...el("ul").value, children: [{ _tag: "HostText", value: "x" }] },
    });
    expect(decoded._tag).toBe("HostEl");
  });
});

describe("ui library", () => {
  it("reports a type error in a component at load, before anything is drawn", () => {
    const broken = sources({
      "tasks/filter_bar": (sources()["tasks/filter_bar"] ?? "").replace(
        "ui.on_click(picked(filter))",
        "ui.on_click(filter)",
      ),
    });
    expect(() => telos.loadModulesSync(ENTRY, memoryModules(broken))).toThrow(
      /ui\.View<task\.Filter>/,
    );
  });
});
