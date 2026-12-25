import { readFileSync } from "node:fs";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { memoryModules, type Program } from "../src/wasm/index.ts";
import { loadTelosWasm } from "../src/wasm/node.ts";
import { Page, attrOf } from "../lib/ui/host/testing.ts";

const modules = [
  "ui",
  "component",
  "component_test",
  "independent",
  "tasks/composer",
  "tasks/search",
];
const files = Object.fromEntries(
  modules.map((m) => [
    m,
    readFileSync(new URL(`../lib/ui/telos/${m}.telos`, import.meta.url), "utf8"),
  ]),
);

let telos: Awaited<ReturnType<typeof loadTelosWasm>>;
let demo: Program;
let lifecycle: Program;
let page: Page | undefined;

beforeAll(async () => {
  telos = await loadTelosWasm();
  const sources = memoryModules(files);
  demo = telos.loadModulesSync("independent", sources);
  lifecycle = telos.loadModulesSync("component_test", sources);
});

afterEach(async () => {
  await page?.close();
  page = undefined;
});

afterAll(() => {
  demo.dispose();
  lifecycle.dispose();
});

describe("independent components", () => {
  it("rejects a report callback with the wrong child event type", () => {
    const invalid = `
      import component
      import tasks/composer
      fn bad() {
          component.create("form", composer.init(), composer.update, composer.view, fn(n: Int) {})
      }
    `;
    expect(() => telos.loadModulesSync("invalid", memoryModules({ ...files, invalid }))).toThrow(
      /expected composer\.ComposerEvent, found Int/,
    );
  });

  it("updates only the targeted counter and reports explicit events", async () => {
    expect(demo.signature("main").requirements).toEqual(["Dom@ui"]);
    page = await Page.open(demo, "main");
    await page.click("Add to Left");
    await page.click("Add to Right");
    await page.click("Add to Left");
    expect(page.text).toContain("Left = 2");
    expect(page.text).toContain("Right = 1");
    expect(page.text).not.toContain("Published");
    await page.click("Publish Right");
    expect(page.text).toContain("Published 1");
    await page.click("Publish Left");
    expect(page.text).toContain("Published 2");
  });

  it("keeps the existing composer private and forwards post-render commands", async () => {
    page = await Page.open(demo, "main");
    await page.type("new-task-title", "  ship it  ");
    await page.click("Add to Left");
    expect(page.text).not.toContain("Submitted");
    await page.submit((e) => attrOf(e, "class") === "composer");
    expect(page.text).toContain("Submitted ship it");
    expect(page.text).toContain("Left = 1");
    expect(page.byId("new-task-title").props).toContainEqual({ _tag: "Value", value: "" });
    expect(page.commands).toEqual([{ _tag: "Focus", value: "new-task-title" }]);
  });

  it("ignores an old listener even when a replacement occupies the same position", async () => {
    page = await Page.open(demo, "main");
    await page.click("Add to Right");
    await page.click("Add to Left");
    const removed = page.button("Add to Left");
    await page.click("Replace left");
    const before = page.renders;
    await page.fire(removed, "click");
    expect(page.renders).toBe(before);
    expect(page.text).toContain("Left = 0");
    expect(page.text).toContain("Right = 1");
    await page.click("Add to Left");
    expect(page.text).toContain("Left = 1");
  });

  it("releases the live instance when the host cancels a pending Dom.Next", async () => {
    page = await Page.open(lifecycle, "until_cancelled");
    expect(page.commands).toEqual([]);
    await page.close();
    const released = page.commands;
    page = undefined;
    expect(released).toEqual([{ _tag: "Focus", value: "released" }]);
  });

  it("ignores saved actions from superseded revisions and generations", () => {
    expect(lifecycle.call("stale_actions")).toBe(true);
  });

  it("disconnects before cancellation and drops pending reports, commands and saved actions", () => {
    expect(lifecycle.call("disconnect_during_delivery")).toBe(true);
  });
});
