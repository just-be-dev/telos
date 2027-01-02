// The UI lessons of the tour: their programs as the live view runs them (site/tour/live/program.ts), and then the page
// itself in Chrome, with the headers that the site has.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { DomEvent, HostElement, HostNode } from "../lib/ui/host/nodes.ts";
import { attrOf, elements, textOf } from "../lib/ui/host/testing.ts";
import { ReplEngine, type Outcome } from "../repl/engine.ts";
import { headersFor, parseHeaders } from "../repl/headers.ts";
import { uiLibrarySources } from "../repl/libraries.ts";
import { runLive } from "../site/tour/live/program.ts";
import { ui } from "../site/tour/ui.ts";
import { memoryModules, TelosWasm } from "../src/wasm/index.ts";
import { readWasm } from "../src/wasm/node.ts";
import { CHROME, openChrome, type Chrome } from "./support/chrome.ts";
import { COMPILER, COMPILER_PATH, evaluate } from "./support/compiler.ts";

const lesson = (slug: string): string => {
  const source = ui.find((l) => l.slug === slug)?.source;
  if (source === undefined) throw new Error(`no lesson ${slug}`);
  return source;
};

/** `source` with an edit that a lesson suggests. */
const edited = (source: string, ...edits: ReadonlyArray<readonly [from: string, to: string]>) =>
  edits.reduce((text, [from, to]) => {
    expect(text).toContain(from);
    return text.replace(from, to);
  }, source);

/** A program of the live view without a browser. */
class Live {
  tree: ReadonlyArray<HostNode> = [];
  focused = "";
  outcome: Outcome | undefined;
  readonly #events: Array<DomEvent> = [];
  #take: ((event: DomEvent) => void) | undefined;
  #waiting: (() => void) | undefined;

  /** Runs `source` until it waits for its first event, or is over. */
  static async open(source: string): Promise<Live> {
    const live = new Live();
    const engine = ReplEngine.fromModule(COMPILER, evaluate, uiLibrarySources());
    const waits = live.#settled();
    const ended = runLive(engine, source, {
      started: () => {},
      render: async (nodes) => void (live.tree = nodes),
      next: () =>
        new Promise((resolve) => {
          live.#take = resolve;
          live.#give();
          if (live.#take !== undefined) live.#waiting?.();
        }),
      focus: (id) => void (live.focused = id),
      report: (event) => live.#report(event),
    }).then((outcome) => {
      live.outcome = outcome;
      live.#waiting?.();
    });
    await Promise.race([waits, ended]);
    return live;
  }

  get text(): string {
    return textOf(this.tree);
  }

  /** The lines of the list, without its buttons. */
  get items(): ReadonlyArray<string> {
    return elements(this.tree).flatMap((e) =>
      e.tag === "li"
        ? [textOf(e.children.filter((c) => c._tag === "HostText" || c.value.tag !== "button"))]
        : [],
    );
  }

  button(text: string): HostElement {
    const found = elements(this.tree).find(
      (e) => e.tag === "button" && textOf(e.children) === text,
    );
    if (found === undefined) throw new Error(`no button "${text}" in "${this.text}"`);
    return found;
  }

  click(text: string): Promise<void> {
    return this.#fire(this.button(text), "click");
  }

  type(id: string, value: string): Promise<void> {
    const field = elements(this.tree).find((e) => attrOf(e, "id") === id);
    return this.#fire(field, "input", value);
  }

  submit(): Promise<void> {
    return this.#fire(
      elements(this.tree).find((e) => e.tag === "form"),
      "submit",
    );
  }

  async #fire(element: HostElement | undefined, event: string, value = ""): Promise<void> {
    const listener = element?.listeners.find((l) => l.event === event);
    if (listener === undefined) throw new Error(`nothing takes ${event}`);
    const settled = this.#settled();
    this.#report({ handler: listener.handler, value, key: "", checked: false });
    await settled;
  }

  #settled(): Promise<void> {
    return new Promise((resolve) => (this.#waiting = resolve));
  }

  #report(event: DomEvent): void {
    this.#events.push(event);
    this.#give();
  }

  #give(): void {
    const take = this.#take;
    if (take === undefined) return;
    const event = this.#events.shift();
    if (event === undefined) return;
    this.#take = undefined;
    take(event);
  }
}

const disabled = (e: HostElement): boolean => e.props.some((p) => p._tag === "Disabled" && p.value);

describe("UI lessons", () => {
  const telos = TelosWasm.instantiateSync(new WebAssembly.Module(readWasm()));
  for (const { slug, source } of ui) {
    it(`${slug} passes the static checker`, () => {
      const modules = { ...Object.fromEntries(uiLibrarySources()), "main.telos": source };
      expect(telos.loadModulesSync("main.telos", memoryModules(modules)).diagnostics).toEqual([]);
    });
  }

  it("ui: counts loaves, and another button can empty the basket", async () => {
    const live = await Live.open(lesson("ui"));
    expect(live.text).toContain("Nothing in the basket yet.");
    await live.click("Add a loaf");
    expect(live.text).toContain("1 loaf in the basket.");
    await live.click("Add a loaf");
    expect(live.text).toContain("2 loaves in the basket.");
    const more = edited(lesson("ui"), [
      `            ui.text("Add a loaf")\n        }\n`,
      `            ui.text("Add a loaf")\n        }\n        ui.button {\n            ui.on_click(0)\n            ui.text("Empty it")\n        }\n`,
    ]);
    const both = await Live.open(more);
    await both.click("Add a loaf");
    await both.click("Empty it");
    expect(both.text).toContain("Nothing in the basket yet.");
  });

  it("messages: keeps to its rules, and asks for an arm for a new message", async () => {
    const live = await Live.open(lesson("messages"));
    await live.click("One fewer");
    expect(live.text).toContain("A table for 1");
    expect(disabled(live.button("One fewer"))).toBe(true);
    await live.click("One more");
    await live.click("Book it");
    expect(live.text).toBe("A table for 2It's yours. See you tonight!");
    const more = await Live.open(
      edited(lesson("messages"), ["    | Booked\n", "    | Booked\n    | Cancelled\n"]),
    );
    expect(more.outcome).toMatchObject({
      type: "error",
      error: { kind: "check", message: expect.stringContaining("does not cover Cancelled") },
    });
  });

  it("forms: refuses a blank name, and a long one once there's an arm for it", async () => {
    const live = await Live.open(lesson("forms"));
    await live.submit();
    expect(live.text).toContain("Write a name first.");
    expect(live.focused).toBe("guest");
    await live.type("guest", " Bo ");
    expect(live.text).not.toContain("Write a name first.");
    await live.submit();
    expect(live.items).toEqual(["Ada", "Bo"]);
    const strict = await Live.open(
      edited(lesson("forms"), [
        `        _ => ui.set({ name: ""`,
        `        String.length(guest) > 12 => ui.set({ ..model, problem: "Too long." })\n        _ => ui.set({ name: ""`,
      ]),
    );
    await strict.type("guest", "Wilhelmina of Orange");
    await strict.submit();
    expect(strict.text).toContain("Too long.");
    expect(strict.items).toEqual(["Ada"]);
  });

  it("components: each guest keeps what is theirs when the table turns", async () => {
    const live = await Live.open(lesson("components"));
    await live.click("Serve Bo");
    await live.click("Serve Bo");
    await live.click("Turn the table");
    expect(live.items).toEqual(["Bo, plates: 2", "Cy, plates: 0", "Ada, plates: 0"]);
    await live.click("Bo is full");
    expect(disabled(live.button("Serve Bo"))).toBe(true);
    expect(disabled(live.button("Serve Cy"))).toBe(false);
    const more = await Live.open(
      edited(lesson("components"), [`"Cy"]`, `"Cy", "Di"]`], ["plates: 0", "plates: 1"]),
    );
    expect(more.items.at(-1)).toBe("Di, plates: 1");
  });

  describe("waiting", () => {
    afterEach(() => void vi.useRealTimers());

    /** What the list shows, second by second, after somebody types `pea` at once. */
    const typed = async (source: string): Promise<ReadonlyArray<ReadonlyArray<string>>> => {
      const live = await Live.open(source);
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
      for (const word of ["p", "pe", "pea"]) await live.type("word", word);
      const seen: Array<ReadonlyArray<string>> = [];
      for (let second = 1; second <= 5; second++) {
        await vi.advanceTimersByTimeAsync(1_000);
        seen.push(live.items);
      }
      return seen;
    };

    it("never shows an old answer", async () => {
      const soup = ["pea soup"];
      expect(await typed(lesson("waiting"))).toEqual([soup, soup, soup, soup, soup]);
    });

    it("shows one last without `Replace`, as the lesson says", async () => {
      const source = edited(lesson("waiting"), [
        `ui.Replace("search", Look(word))`,
        `ui.Start(Look(word))`,
      ]);
      const seen = await typed(source);
      expect(seen[0]).toEqual(["pea soup"]);
      expect(seen[4]).toEqual(["penne", "pea soup", "pepper stew"]);
    });

    it("can be cancelled", async () => {
      const live = await Live.open(lesson("waiting"));
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
      await live.type("word", "apple");
      expect(live.text).toContain("Looking it up…");
      await live.click("Cancel");
      await vi.advanceTimersByTimeAsync(5_000);
      expect(live.items).toEqual([]);
      expect(live.text).not.toContain("Looking it up…");
    });
  });

  it("takes other programs as the other lessons do", async () => {
    const outcome = async (source: string) => (await Live.open(source)).outcome;
    expect(await outcome("")).toEqual({ type: "empty" });
    expect(await outcome("fn main() { 3 }")).toEqual({ type: "value", text: "3" });
    expect(await outcome("fn two() { 2 }")).toEqual({ type: "defined", names: ["two"] });
  });

  it("says what it can't do", async () => {
    const message = async (source: string) => {
      const { outcome } = await Live.open(source);
      return outcome?.type === "error" ? outcome.error.message : outcome;
    };
    const asks = `import ui\n\neffect Host =\n    | Name -> String\n\nfn main() {\n    let name = Host.Name\n    ui.local(name) |name| {\n        ui.text(name)\n    }\n}`;
    expect(await message(asks)).toMatch(/^Nothing answers Host here\./);
    const many = `import ui\n\nfn main() {\n    ui.local(0) |_| {\n        for _ in 0..6000 {\n            ui.text("a")\n        }\n    }\n}`;
    expect(await message(many)).toMatch(/draws up to 5000 elements/);
  });
});

const TYPES: Readonly<Record<string, string>> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
};

const SPIN = `import ui

fn spin(n: Int) -> Int {
    mut i = n
    while i >= 0 {
        i += 1
    }
    i
}

fn main() {
    ui.local(0) |n| {
        ui.text("{n}")
        ui.button {
            ui.on("click") |_| {
                Some(spin(n))
            }
            ui.text("Spin")
        }
    }
}
`;

const DIALOG = `import ui

fn main() {
    ui.local(false) |open| {
        ui.button {
            ui.on_click(true)
            ui.text("Open")
        }
        open ? ui.dialog(false) {
            ui.aria("label", "Hello")
            ui.text("In front")
        }
    }
}
`;

describe.skipIf(CHROME === undefined)("the live view in a browser", () => {
  const out = mkdtempSync(join(tmpdir(), "telos-tour-"));
  let server: Server;
  let origin: string;
  let chrome: Chrome;

  beforeAll(async () => {
    const root = fileURLToPath(new URL("..", import.meta.url));
    const sha256 = createHash("sha256").update(readFileSync(COMPILER_PATH)).digest("hex");
    execFileSync("bun", ["site/tour/build.ts", out, sha256], { cwd: root });
    mkdirSync(join(out, "repl"));
    cpSync(COMPILER_PATH, join(out, "repl", `telos-compiler.${sha256.slice(0, 16)}.wasm`));
    cpSync(join(root, "site/site.css"), join(out, "site.css"));
    const rules = parseHeaders(readFileSync(join(root, "repl/_headers"), "utf8"));
    server = createServer((request, response) => {
      const { pathname } = new URL(request.url ?? "/", "http://localhost");
      const file = join(out, pathname.endsWith("/") ? `${pathname}index.html` : pathname);
      if (!existsSync(file)) return void response.writeHead(404).end();
      response
        .writeHead(200, {
          ...headersFor(rules, pathname),
          "content-type": TYPES[extname(file)] ?? "application/octet-stream",
        })
        .end(readFileSync(file));
    });
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    if (address === null || typeof address === "string") throw new Error("no port");
    origin = `http://127.0.0.1:${address.port}`;
    chrome = await openChrome();
  }, 120_000);

  afterAll(async () => {
    await chrome?.close();
    server?.close();
    rmSync(out, { recursive: true });
  });

  /** An expression for the document that the program draws. */
  const inside = `document.querySelector("iframe").contentDocument`;
  const drawn = () => chrome.page<string>(`${inside}.querySelector("#view").textContent`);
  const state = `document.querySelector(".status").textContent`;

  /** Waits for longer than `chrome.until`: every program has a worker of its own, which starts the compiler. */
  const until = async (expression: string, what: string): Promise<void> => {
    const end = performance.now() + 20_000;
    while (!(await chrome.page<boolean>(`!!(${expression})`))) {
      if (performance.now() > end)
        throw new Error(`no ${what}: ${await chrome.page(state)}, ${await drawn()}`);
      await sleep(30);
    }
  };
  const status = (text: string) => until(`${state} === "${text}"`, text);
  const shows = (text: string) =>
    until(`${inside}.body.textContent.includes(${JSON.stringify(text)})`, text);
  /** What has the focus, in the editor or in the live view. */
  const focused = () => chrome.page<string>(`document.activeElement.className`);

  const open = async (slug: string): Promise<void> => {
    await chrome.goto(`${origin}/tour/${slug}/`);
    await status("Live");
  };

  /** Clicks the button with `text` in the live view. */
  const click = async (text: string): Promise<void> => {
    const at = await chrome.page<{ x: number; y: number }>(`(() => {
      const frame = document.querySelector("iframe");
      const button = [...frame.contentDocument.querySelectorAll("button")]
        .find((b) => b.textContent === ${JSON.stringify(text)});
      button.scrollIntoViewIfNeeded();
      frame.scrollIntoViewIfNeeded();
      const [f, b] = [frame, button].map((e) => e.getBoundingClientRect());
      return { x: f.x + b.x + b.width / 2, y: f.y + b.y + b.height / 2 };
    })()`);
    for (const type of ["mousePressed", "mouseReleased"])
      await chrome.send("Input.dispatchMouseEvent", { type, ...at, button: "left", clickCount: 1 });
  };

  /** Puts `source` in the editor in place of what's there. */
  const write = async (source: string): Promise<void> => {
    await chrome.page(
      `document.querySelector(".editor").shadowRoot.querySelector(".cm-content").focus()`,
    );
    // The editor's own "select all": the browser's is heard of a moment later, which can be too late.
    const modifiers = process.platform === "darwin" ? 4 : 2;
    const all = { key: "a", code: "KeyA", windowsVirtualKeyCode: 65, modifiers };
    await chrome.send("Input.dispatchKeyEvent", { type: "keyDown", ...all });
    await chrome.send("Input.dispatchKeyEvent", { type: "keyUp", ...all });
    await chrome.send("Input.insertText", { text: source });
  };

  it("keeps lesson progress clear of Contents on a phone", async () => {
    const viewport = await chrome.page<{ width: number; height: number }>(
      "({ width: innerWidth, height: innerHeight })",
    );
    await chrome.send("Emulation.setDeviceMetricsOverride", {
      width: 412,
      height: 850,
      deviceScaleFactor: 1,
      mobile: true,
    });
    try {
      await open("ui");
      const right = await chrome.page<number>(
        'document.querySelector(".progress > span > :last-child").getBoundingClientRect().right',
      );
      const left = await chrome.page<number>(
        'document.querySelector(".toggle").getBoundingClientRect().left',
      );
      expect(right).toBeLessThan(left);
      await chrome.click(".toggle");
      await chrome.until('document.querySelector("#lessons").offsetHeight > 0', "tour contents");
    } finally {
      await chrome.send("Emulation.setDeviceMetricsOverride", {
        ...viewport,
        deviceScaleFactor: 1,
        mobile: false,
      });
    }
  }, 60_000);

  it("draws every lesson, and nothing is refused on the way", async () => {
    for (const { slug } of ui) {
      await open(slug);
      expect(await drawn(), slug).not.toBe("");
    }
    expect(chrome.problems).toEqual([]);
  }, 60_000);

  it("redraws with an edit, and keeps the last version that worked when there's an error", async () => {
    await open("ui");
    await click("Add a loaf");
    await shows("1 loaf");
    await write(lesson("ui").replace("Bread", "Rolls"));
    await shows("Rolls");
    expect(await drawn()).toContain("Nothing in the basket");
    await click("Add a loaf");
    await shows("1 loaf");

    await write(lesson("ui").replace("loaves + 1", "loave + 1"));
    await status("Error");
    expect(await chrome.page(`document.querySelector(".problem").textContent`)).toContain("loave");
    await click("Add a loaf");
    await shows("2 loaves");

    await write(lesson("ui"));
    await status("Live");
    expect(await chrome.page(`document.querySelector(".problem")`)).toBe(null);
    expect(await drawn()).toContain("Nothing in the basket");
  }, 60_000);

  it("leaves the cursor in the editor", async () => {
    await open("forms");
    await write(
      lesson("forms").replace(
        `ui.mount(ui.set({ name: "", problem: "", guests: ["Ada"] }), update, view)`,
        `let start = ui.set({ name: "", problem: "", guests: ["Bo"] })\n    ui.mount(start |> ui.focus("guest"), update, view)`,
      ),
    );
    await shows("Bo");
    await sleep(300);
    expect(await focused()).toBe("editor");
    // One that opens by itself would take it, and take it again when the next program comes.
    await write(DIALOG.replace("ui.local(false)", "ui.local(true)"));
    await shows("In front");
    await sleep(300);
    expect(await focused()).toBe("editor");
    await write(lesson("ui"));
    await shows("Bread");
    expect(await focused()).toBe("editor");
    expect(await chrome.page(state)).toBe("Live");
  }, 60_000);

  it("keeps up with fast typing", async () => {
    await open("waiting");
    await chrome.page(`${inside}.querySelector("input").focus()`);
    const text = "the quick brown fox jumps over the lazy dog";
    await Promise.all(
      Array.from(text, (character) => chrome.send("Input.insertText", { text: character })),
    );
    await sleep(500);
    expect(await chrome.page(`${inside}.querySelector("input").value`)).toBe(text);
  }, 60_000);

  it("works from the keyboard", async () => {
    await open("forms");
    await chrome.page(`${inside}.querySelector("input").focus()`);
    await chrome.type("Bo");
    await chrome.key("Enter", "Enter", 13, "\r");
    await shows("Bo");
    expect(await chrome.page(`${inside}.activeElement.id`)).toBe("guest");
    expect(await chrome.page(`${inside}.querySelector("input").value`)).toBe("");
  }, 60_000);

  it("stops a program that never pauses, and the page goes on", async () => {
    await open("ui");
    await write(SPIN);
    await shows("Spin");
    await click("Spin");
    // The worker is busy and the page isn't.
    await chrome.click(".restore");
    await shows("Bread");
    await write(SPIN);
    await shows("Spin");
    await click("Spin");
    await sleep(5_500);
    await status("Error");
    expect(await chrome.page(`document.querySelector(".problem").textContent`)).toContain(
      "Stopped after 5 seconds",
    );
    expect(await chrome.page(`${inside}.querySelector("#view > div").inert`)).toBe(true);
    await chrome.click(".run");
    await status("Live");
  }, 60_000);

  it("keeps what worked while a new one is stuck from the start", async () => {
    await open("ui");
    await write(SPIN.replace("ui.local(0)", "ui.local(spin(0))"));
    await sleep(1_000);
    await status("Starting");
    await click("Add a loaf");
    await shows("1 loaf");
    await sleep(6_000);
    await status("Error");
    await click("Add a loaf");
    await shows("2 loaves");
  }, 60_000);

  it("has nothing of the program before it once one is over without drawing", async () => {
    await open("ui");
    await write("fn main() {\n    3\n}");
    await status("Finished");
    expect(await chrome.page(`document.querySelector(".value").textContent`)).toBe("3");
    expect(await drawn()).toBe("");
    await write("fn main() {\n    three\n}");
    await status("Error");
    expect(await chrome.page(`document.querySelector(".response").innerText`)).not.toContain(
      "Below",
    );
  }, 60_000);

  it("keeps a dialog in its frame, and out of the way once it's over", async () => {
    await open("ui");
    await write(DIALOG);
    await shows("Open");
    await click("Open");
    await shows("In front");
    const modal = () => chrome.page(`${inside}.querySelector("dialog").matches(":modal")`);
    expect(await modal()).toBe(true);
    await chrome.page(
      `[...document.querySelectorAll("button")].find((b) => b.textContent === "Stop").click()`,
    );
    await status("Stopped");
    expect(await modal()).toBe(false);
    await chrome.click(".restore");
    await shows("Bread");
  }, 60_000);

  it("is only loaded by the lessons that use it", async () => {
    await chrome.goto(`${origin}/tour/values/`);
    await chrome.until(`document.querySelector(".editor")`, "the page");
    await chrome.until(
      `document.querySelector(".editor").shadowRoot?.querySelector(".cm-content")`,
      "the editor",
    );
    expect(chrome.requests.filter((url) => url.includes("/live/"))).toEqual([]);
    expect(await chrome.page(`document.querySelector("iframe")`)).toBe(null);
  });
});
