import { readFileSync } from "node:fs";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { memoryModules, type Program } from "../src/wasm/index.ts";
import { loadTelosWasm } from "../src/wasm/node.ts";
import { Page, attrOf } from "../lib/ui/host/testing.ts";

const modules = ["ui", "component", "component_test", "independent", "tasks/composer"];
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

// A child in a child: a die in a cup, and two cups on the table.
const EMBEDDED = `import ui
import ui {Step, View}

type DieMessage =
    | Typed(String)
    | Rolled

fn die(name: String) -> Unit requires View<DieMessage> {
    ui.key(name)
    ui.class("holds-a-die")
    ui.on_key |key| {
        Rolled ?> key == "r"
    }
    ui.input {
        ui.id(name)
        ui.value(name)
        ui.on_input(Typed)
    }
    ui.button {
        ui.on_click(Rolled)
        ui.text("Roll {name}")
    }
}

type CupMessage =
    | Shaken
    | ToDie(DieMessage)

fn cup(name: String) -> Unit requires View<CupMessage> {
    ui.li {
        ui.embed(ToDie) {
            die(name)
        }
        ui.button {
            ui.on_click(Shaken)
            ui.text("Shake {name}")
        }
    }
}

type Message =
    | Cleared
    | ToCup(name: String, message: CupMessage)

fn update(heard: String, message: Message) -> Step<String, Never> {
    ui.set(match message {
        Cleared => "nothing"
        ToCup(name, Shaken) => "{name} shaken"
        ToCup(name, ToDie(Rolled)) => "{name} rolled"
        ToCup(name, ToDie(Typed(text))) => "{name} typed {text}"
    })
}

fn view(heard: String) -> Unit requires View<Message> {
    ui.p {
        ui.text("Heard: {heard}")
    }
    ui.ul {
        for name in ["red", "blue"] {
            ui.embed(ToCup(name, _)) {
                cup(name)
            }
        }
    }
    ui.button {
        ui.on_click(Cleared)
        ui.text("Clear")
    }
}

fn main() {
    ui.mount(ui.set("nothing"), update, view)
}
`;

describe("ui.embed", () => {
  const load = (main: string): Program =>
    telos.loadModulesSync("main", memoryModules({ ...files, main }));

  it("makes each message of a child one of the parent's, however deep it is", async () => {
    const program = load(EMBEDDED);
    try {
      page = await Page.open(program, "main");
      await page.click("Roll blue");
      expect(page.text).toContain("Heard: blue rolled");
      await page.click("Shake red");
      expect(page.text).toContain("Heard: red shaken");
      await page.type("red", "six");
      expect(page.text).toContain("Heard: red typed six");
      await page.click("Clear");
      expect(page.text).toContain("Heard: nothing");
      await page.close();
      page = undefined;
    } finally {
      program.dispose();
    }
  });

  it("has what a child says outside an element go to the one around it", async () => {
    const program = load(EMBEDDED);
    try {
      page = await Page.open(program, "main");
      const red = page.one((e) => e.key === "red", "the red cup");
      expect(red.tag).toBe("li");
      expect(attrOf(red, "class")).toBe("holds-a-die");
      const before = page.renders;
      await page.fire(red, "keydown", { key: "x" });
      expect(page.renders).toBe(before);
      await page.fire(red, "keydown", { key: "r" });
      expect(page.text).toContain("Heard: red rolled");
      await page.close();
      page = undefined;
    } finally {
      program.dispose();
    }
  });

  it("is needed for a child with messages of its own", () => {
    const bare = EMBEDDED.replace(/ui\.embed\(ToDie\) \{\s+die\(name\)\s+\}/, "die(name)");
    expect(bare).not.toBe(EMBEDDED);
    expect(() => load(bare)).toThrow(/ui\.View<DieMessage>/);
  });
});
