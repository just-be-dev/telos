// The devtools (docs/devtools.md) on the real Wasm module: what a recorder keeps of the runs of
// programs that know nothing of it, the page's server, and `telos debug --replay` on a recording.

import { assert, describe, it } from "@effect/vitest";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { afterEach, vi } from "vitest";
import { compiled } from "telos-js/compiled";
import { TelosWasm, formatValue, type Program, type TracedSpan } from "telos-js/wasm";
import { readWasm } from "telos-js/wasm/node";
import { devtools } from "../src/devtools/node.ts";
import { mount, outline, waits } from "../src/devtools/page.js";
import { Recorder, type TimelineRun } from "../src/devtools/recorder.ts";

const SOURCE = `effect Prices =
    | Of(name: String) -> Int
effect Limit =
    | Most -> Int
impl Ten for Limit {
    Most => Prices.Of("limit")
}
fn total(names: List<String>) -> Int requires Prices {
    mut sum = 0
    for name in names { sum += 100 / Prices.Of(name) }
    sum
}
fn both() requires Prices {
    Task.scope(fn {
        let a = Task.Fork(fn { total(["a"]) })
        let b = Task.Fork(fn { total(["b"]) })
        (a.Join, b.Join)
    })
}
fn limited() requires Prices { Limit.Most given Ten }
`;

const TELOS = fileURLToPath(new URL("../blood/out/telos", import.meta.url));
const telos = TelosWasm.instantiate(readWasm(process.env["TELOS_WASM"]));
const load = async () => (await telos).load(SOURCE, { name: "shop.telos" });
const later = <A>(ms: number, value: A) =>
  new Promise<A>((resolve) => {
    setTimeout(resolve, ms, value);
  });

/** Record what `use` does with the program. */
async function recorded(use: (program: Program) => Promise<unknown>): Promise<Recorder> {
  const recorder = new Recorder().start();
  try {
    await use(await load());
  } finally {
    recorder.stop();
  }
  return recorder;
}
const only = (recorder: Recorder): TimelineRun => {
  const [run] = recorder.runs;
  assert.strictEqual(recorder.runs.length, 1);
  if (run === undefined) throw new Error("nothing was recorded");
  return run;
};
const tree = (run: TimelineRun): Array<string> =>
  outline(run).map(
    ({ span, depth }) =>
      `${"  ".repeat(depth)}${span.name}(${span.args}) ${span.by || span.task} = ${span.value ?? ""}`,
  );

/** What the debugger says of a recording. */
function replayed(recording: unknown, ...lines: Array<string>): string {
  const folder = mkdtempSync(join(tmpdir(), "telos-devtools-"));
  try {
    const file = join(folder, "run.json");
    writeFileSync(file, JSON.stringify(recording));
    const input = `${lines.join("\n")}\n`;
    const { stdout, stderr } = spawnSync(TELOS, ["debug", "--replay", file], {
      input,
      encoding: "utf8",
    });
    assert.strictEqual(stderr, "");
    return stdout;
  } finally {
    rmSync(folder, { recursive: true });
  }
}

describe("a recorder", () => {
  it("keeps the operations of a run, whoever handles them, with their values", async () => {
    const run = only(
      await recorded((program) =>
        program.run("limited", [], { Prices: { Of: () => later(1, 7n) } }),
      ),
    );
    assert.deepStrictEqual(
      [run.entry, run.file, run.status, run.value],
      ["limited", "shop.telos", "done", "7"],
    );
    assert.deepStrictEqual(tree(run), [
      "Limit.Most() impl Ten = 7",
      '  Prices.Of("limit") host = 7',
    ]);
    assert.isAtLeast(run.duration ?? 0, run.spans[1]?.end ?? Infinity);
  });

  it("keeps runs that fail, with the way to the defect", async () => {
    const recorder = await recorded((program) =>
      program
        .run("total", [["a", "b"]], { Prices: { Of: (n: unknown) => (n === "a" ? 5n : 0n) } })
        .then(
          () => assert.fail("it divides by zero"),
          () => undefined,
        ),
    );
    const run = only(recorder);
    assert.strictEqual(run.status, "failed");
    assert.strictEqual(run.args, '["a", "b"]');
    assert.include(run.error, "shop.telos:10:36: error[division-by-zero]");
    assert.include(
      replayed(recorder.recording(run.id), "continue", "vars"),
      '    names = ["a", "b"]\n    sum = 20\n    name = "b"\n',
    );
  });

  it("records what a handler that throws did to the run", async () => {
    const recorder = await recorded((program) =>
      program
        .run("total", [["a"]], {
          Prices: {
            Of: () => {
              throw new Error("no net");
            },
          },
        })
        .then(
          () => assert.fail("nothing answered it"),
          () => undefined,
        ),
    );
    const run = only(recorder);
    assert.deepStrictEqual(recorder.recording(run.id)?.deliveries, [{ cancel: 0, failed: true }]);
    assert.include(
      replayed(recorder.recording(run.id), "continue"),
      `because the host couldn't answer Prices.Of("a")`,
    );
  });

  it("records in which order the answers came", async () => {
    const recorder = await recorded((program) =>
      program.run("both", [], {
        Prices: { Of: (name: unknown) => (name === "a" ? later(20, 5n) : later(1, 4n)) },
      }),
    );
    const run = only(recorder);
    const recording = recorder.recording(run.id);
    assert.deepStrictEqual(recording?.deliveries, [
      { answers: [{ request: 1, op: "Prices.Of", answer: { t: "int", v: "4" } }] },
      { answers: [{ request: 0, op: "Prices.Of", answer: { t: "int", v: "5" } }] },
    ]);
    assert.include(replayed(recording, "continue"), `returns ${run.value}\n`);
  });

  it("tells the app's own tracer exactly what it asked for", async () => {
    const told = async (traced: { values?: boolean; skip?: ReadonlyArray<string> }) => {
      const lines: Array<unknown> = [];
      const program = (await load()).traceWith({
        ...traced,
        start: (span: TracedSpan, parent: string | undefined) => {
          lines.push(["start", { ...span }, parent]);
          return `${span.name}#${span.id}`;
        },
        end: (span, end) => lines.push(["end", span, { ...end }]),
        within: (span, handler) => {
          lines.push(["within", span]);
          return handler();
        },
      });
      await program.run("limited", [], { Prices: { Of: () => 7n } });
      await program.run("both", [], { Prices: { Of: () => 5n } });
      return lines;
    };
    for (const traced of [{}, { values: true }, { skip: ["Limit"] }, { skip: ["Prices"] }]) {
      const alone = await told(traced);
      let watched: unknown;
      const recorder = await recorded(async () => (watched = await told(traced)));
      assert.deepStrictEqual(watched, alone);
      assert.deepStrictEqual(recorder.runs.map(tree), [
        ["Limit.Most() impl Ten = 7", '  Prices.Of("limit") host = 7'],
        [
          "task 0.0() 0.0 = 20",
          '  Prices.Of("a") host = 5',
          "task 0.1() 0.1 = 20",
          '  Prices.Of("b") host = 5',
        ],
      ]);
    }
  });

  it("sees what a run waits for", async () => {
    const program = await load();
    let answer = (_: bigint): void => undefined;
    const recorder = new Recorder().start();
    const run = program.run("limited", [], {
      Prices: { Of: () => new Promise<bigint>((resolve) => (answer = resolve)) },
    });
    await later(1, undefined);
    recorder.stop();
    assert.deepStrictEqual(
      waits(only(recorder)).map((s) => s.name),
      ["Prices.Of"],
    );
    // It goes on being recorded: only new runs aren't.
    answer(3n);
    assert.strictEqual(formatValue(await run), "3");
    assert.deepStrictEqual(waits(only(recorder)), []);
    await program.run("limited", [], { Prices: { Of: () => 1n } });
    assert.strictEqual(only(recorder).value, "3");
  });
});

describe("a program compiled to JavaScript", () => {
  it("is watched too, and its recording goes with the source", async () => {
    const folder = mkdtempSync(join(tmpdir(), "telos-devtools-"));
    try {
      const file = join(folder, "shop.telos");
      const out = join(folder, "shop.mjs");
      const recording = join(folder, "run.json");
      writeFileSync(file, SOURCE);
      execFileSync(TELOS, ["compile", "--js", "--out", out, file]);
      const program = compiled(await import(pathToFileURL(out).href));
      const recorder = await recorded(() =>
        program.run("limited", [], { Prices: { Of: () => 7n } }),
      );
      const run = only(recorder);
      assert.deepStrictEqual(tree(run), [
        "Limit.Most() impl Ten = 7",
        '  Prices.Of("limit") host = 7',
      ]);
      writeFileSync(recording, JSON.stringify(recorder.recording(run.id)));
      const { stdout } = spawnSync(TELOS, ["debug", "--replay", recording, file], {
        input: "continue\n",
        encoding: "utf8",
      });
      assert.include(stdout, "returns 7\n");
    } finally {
      rmSync(folder, { recursive: true });
    }
  });
});

/** GET, as a browser that thinks this computer is called `host`. */
const get = (url: string, path: string, host: string) =>
  new Promise<{ status: number | undefined; body: string }>((resolve, reject) => {
    const asked = request(new URL(path, url), { headers: { host }, agent: false }, (response) => {
      let body = "";
      response.setEncoding("utf8");
      response.on("data", (text: string) => {
        body += text;
        if (path === "/events") {
          asked.destroy();
          resolve({ status: response.statusCode, body });
        }
      });
      response.on("end", () => resolve({ status: response.statusCode, body }));
    });
    asked.on("error", reject);
    asked.end();
  });

describe("the devtools of a server", () => {
  it("serves the page, its runs and their recordings, and saves them", async () => {
    const program = await load();
    const folder = mkdtempSync(join(tmpdir(), "telos-devtools-"));
    const { url, recorder, stop } = await devtools({ port: 0, save: folder });
    try {
      await program.run("total", [["a"]], { Prices: { Of: () => 5n } });
      const local = new URL(url).host;
      assert.include((await get(url, "/", local)).body, "page.js");
      assert.include((await get(url, "/page.js", local)).body, "export function mount");
      const [first = ""] = (await get(url, "/events", local)).body.split("\n");
      assert.strictEqual(JSON.parse(first.slice("data: ".length)).value, "20");
      const recording = JSON.parse((await get(url, "/runs/1.json", local)).body);
      assert.deepStrictEqual(recording, JSON.parse(JSON.stringify(recorder.recording(1))));
      assert.strictEqual((await get(url, "/runs/2.json", local)).status, 404);
      assert.strictEqual((await get(url, "/runs/1.json", "evil.example")).status, 403);
      assert.deepStrictEqual(readdirSync(folder), ["total-1.telos-run.json"]);
      const saved = readFileSync(join(folder, "total-1.telos-run.json"), "utf8");
      assert.deepStrictEqual(JSON.parse(saved), recording);
    } finally {
      await stop();
      rmSync(folder, { recursive: true });
    }
  });
});

describe("the recordings in a folder", () => {
  it("stay when another process saves its runs there", async () => {
    const folder = mkdtempSync(join(tmpdir(), "telos-devtools-"));
    try {
      for (const price of [5n, 4n]) {
        // oxlint-disable-next-line no-await-in-loop -- one process after the other
        const program = await load();
        // oxlint-disable-next-line no-await-in-loop
        const { stop } = await devtools({ port: 0, save: folder });
        // oxlint-disable-next-line no-await-in-loop
        await program.run("total", [["a"]], { Prices: { Of: () => price } });
        // oxlint-disable-next-line no-await-in-loop
        await stop();
      }
      const names = ["total-1.telos-run.json", "total-2.telos-run.json"];
      assert.deepStrictEqual(readdirSync(folder).toSorted(), names);
      const [first, second] = names.map((n) => readFileSync(join(folder, n), "utf8"));
      assert.include(first, '"v": "5"');
      assert.include(second, '"v": "4"');
    } finally {
      rmSync(folder, { recursive: true });
    }
  });
});

/** As much of a browser's element as the page uses, below a shadow root that knows what has the focus. */
class StandIn {
  readonly tag: string;
  readonly shadow: { activeElement: StandIn | null };
  readonly attributes = new Map<string, string>();
  children: Array<StandIn | string> = [];
  hidden = false;
  scrollTop = 0;
  textContent = "";
  constructor(tag: string, shadow: { activeElement: StandIn | null }) {
    this.tag = tag;
    this.shadow = shadow;
  }
  getRootNode() {
    return this.shadow;
  }
  setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }
  getAttribute(name: string): string | null {
    return this.attributes.get(name) ?? null;
  }
  addEventListener(): void {}
  append(...children: ReadonlyArray<StandIn | string>): void {
    this.children.push(...children);
  }
  /** As in a browser, the focus is gone with the element that had it. */
  replaceChildren(...children: ReadonlyArray<StandIn | string>): void {
    if (this.contains(this.shadow.activeElement)) this.shadow.activeElement = null;
    this.children = [...children];
  }
  get all(): Array<StandIn> {
    return this.children.flatMap((c) => (typeof c === "string" ? [] : [c, ...c.all]));
  }
  get texts(): Array<string> {
    return this.children.flatMap((c) => (typeof c === "string" ? [c] : c.texts));
  }
  contains(other: StandIn | null): boolean {
    return other !== null && this.all.includes(other);
  }
  querySelector(selector: string): StandIn | undefined {
    const [, name = "", value] = /^\[([a-z-]+)="(.*)"\]$/.exec(selector) ?? [];
    return this.all.find((e) => e.getAttribute(name) === value);
  }
  focus(): void {
    this.shadow.activeElement = this;
  }
}

describe("the page inside an app", () => {
  /** Mounts it, and draws at once in place of at the next frame. */
  const mounted = (runs: ReadonlyArray<TimelineRun>) => {
    const shadow: { activeElement: StandIn | null } = { activeElement: null };
    vi.stubGlobal("document", {
      createElement: (tag: string) => new StandIn(tag, shadow),
      activeElement: new StandIn("telos-devtools", { activeElement: null }),
    });
    vi.stubGlobal("requestAnimationFrame", (draw: () => void) => frames.push(draw));
    vi.stubGlobal("CSS", { escape: (text: string) => text });
    const frames: Array<() => void> = [];
    let tell = (_: TimelineRun): void => undefined;
    const root = new StandIn("div", shadow);
    // Untyped: it is no HTMLElement.
    const element: ReturnType<typeof JSON.parse> = root;
    const unmount = mount(element, {
      runs,
      subscribe: (listener) => {
        tell = listener;
        return () => undefined;
      },
      recording: () => undefined,
    });
    const frame = (): void => frames.splice(0).forEach((draw) => draw());
    frame();
    return {
      root,
      shadow,
      unmount,
      again: (run: TimelineRun) => {
        tell(run);
        frame();
      },
    };
  };
  afterEach(() => vi.unstubAllGlobals());

  it("keeps the focus on an operation, and on a run, when it draws again", async () => {
    const run = only(
      await recorded((program) => program.run("limited", [], { Prices: { Of: () => 7n } })),
    );
    const page = mounted([run]);
    try {
      const button = (text: string) =>
        page.root.all.find((e) => e.tag === "button" && e.texts.join("").includes(text));
      for (const text of ["Prices.Of", "#1 done"]) {
        const before = button(text) ?? assert.fail(`no ${text}`);
        before.focus();
        page.again(run);
        assert.notStrictEqual(button(text), before);
        assert.strictEqual(page.shadow.activeElement, button(text));
      }
    } finally {
      page.unmount();
    }
  });

  it("hides the tools while there is no run", () => {
    const page = mounted([]);
    const tools = page.root.all.find((e) => e.getAttribute("class") === "tools");
    assert.strictEqual(tools?.hidden, true);
    // Without this rule, the `display` of the tools wins over what `hidden` does.
    assert.include(page.root.texts.join(""), ".telos-dev .tools[hidden] { display: none; }");
    page.unmount();
  });
});
