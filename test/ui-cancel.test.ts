// Stopping work beside a view (lib/ui, `mount_with`): what still starts, what is told to stop, and that nothing is heard of
// it. The work holds something open, so that its cleanup shows. The host is a small one, for a component without a browser.
import { readFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { beforeAll, describe, expect, it } from "vitest";
import { compiled, type CompiledModule } from "../src/compiled.ts";
import { finished, Stops, toPlain, type DomEvent } from "../lib/ui/host/nodes.ts";
import {
  memoryModules,
  RecordValue,
  TelosWasm,
  UNIT,
  type HostFunctions,
} from "../src/wasm/index.ts";
import { loadTelosWasm } from "../src/wasm/node.ts";
import { COMPILER, evaluate } from "./support/compiler.ts";

/** Its messages are what it's told and what its work gives, and it shows them all. */
const COMPONENT = `import std/list
import std/string
import ui
import ui {Queue, Replace, Start, Step, Stop, View, Work}

effect Files =
    | Open(name: String) -> Unit
    | Read(name: String) -> String
    | Close(name: String) -> Unit

fn asked(order: String) -> Work<String> {
    match string.split_once(order, " ") {
        Some(("start", name)) => Start(name)
        Some(("replace", name)) => Replace("file", name)
        Some(("queue", name)) => Queue("file", name)
        Some(("other", name)) => Replace("other", name)
        _ => Stop("file")
    }
}

fn update(heard: List<String>, message: String) -> Step<List<String>, Work<String>> {
    match string.split_once(message, ": ") {
        Some(("do", orders)) => {
            mut step = ui.set([..heard, "> {orders}"])
            for order in string.split(orders, ", ") {
                step = step |> ui.emit(asked(order))
            }
            step
        }
        _ => ui.set([..heard, message])
    }
}

fn view(heard: List<String>) -> Unit requires View<String> {
    ui.input {
        ui.on_input fn(orders) {
            "do: {orders}"
        }
    }
    for message in heard {
        ui.text(message)
    }
}

fn work(name: String) -> String requires Files {
    bracket(fn { Files.Open(name) }, fn(_) { Files.Close(name) }, fn(_) { Files.Read(name) })
}

fn main() {
    ui.mount_with(ui.set([]), update, view, work)
}
`;

type Run = (entry: string, args: ReadonlyArray<unknown>, host: HostFunctions) => Promise<unknown>;

const tick = () => sleep(2);

class Component {
  /** What the work has asked for, and what it was told to stop reading. */
  readonly #log: Array<string> = [];
  readonly #answers = new Map<string, () => void>();
  readonly #events: Array<DomEvent> = [];
  readonly #stops = new Stops();
  #next: { give(event: unknown): void; fail(error: Error): void } | undefined;
  #nodes: unknown = [];
  readonly #over: Promise<unknown>;
  /** The operations that wait for `answer`. The others are done at once. */
  slow = new Set(["read"]);

  constructor(run: Run) {
    const ask = async (what: string, signal?: AbortSignal): Promise<void> => {
      this.#log.push(what);
      signal?.addEventListener("abort", () => this.#log.push(`${what} dropped`));
      if (this.slow.has(what.split(" ")[0] ?? ""))
        await new Promise<void>((resolve) => this.#answers.set(what, resolve));
    };
    this.#over = run("main", [], {
      "Dom@ui": {
        Render: (nodes: unknown) => {
          this.#nodes = toPlain(nodes);
          return UNIT;
        },
        Next: () => {
          const event = this.#events.shift();
          if (event !== undefined) return this.#value(event);
          return new Promise((give, fail) => (this.#next = { give, fail }));
        },
        Finished: (work: unknown) => {
          this.#report(finished(work));
          return UNIT;
        },
        Stopped: async (work: unknown) => {
          await this.#stops.of(work).asked;
          return UNIT;
        },
        Stop: (work: unknown) => {
          this.#stops.of(work).ask();
          return UNIT;
        },
      },
      Files: {
        Open: async (name: string) => {
          await ask(`open ${name}`);
          return UNIT;
        },
        Read: async (name: string, { signal }: { signal: AbortSignal }) => {
          await ask(`read ${name}`, signal);
          return `${name} is read`;
        },
        Close: async (name: string) => {
          await ask(`close ${name}`);
          return UNIT;
        },
      },
    }).catch((error: unknown) => error);
  }

  #value(event: DomEvent): unknown {
    this.#stops.heard(event);
    return new RecordValue({ ...event, handler: BigInt(event.handler) });
  }

  #report(event: DomEvent): void {
    const next = this.#next;
    this.#next = undefined;
    if (next === undefined) this.#events.push(event);
    else next.give(this.#value(event));
  }

  // The component above draws an input and then texts.
  get #tree(): ReadonlyArray<ReturnType<typeof JSON.parse>> {
    return Array.isArray(this.#nodes) ? this.#nodes : [];
  }

  /** What `update` was told, and what it heard of the work, in the order that it did. */
  get all(): ReadonlyArray<string> {
    return this.#tree.slice(1).map((text) => text.value);
  }

  get heard(): ReadonlyArray<string> {
    return this.all.filter((text) => !text.startsWith("> "));
  }

  /** What was asked for since the last time. */
  log(): string {
    return this.#log.splice(0).join(", ");
  }

  /** Has `update` ask for `orders` in one step. */
  tell(orders: string): void {
    const input = (): number => this.#tree[0].value.listeners[0].handler;
    // The number that the input has once the program asks, as the renderer does it.
    this.#report({
      value: orders,
      key: "",
      checked: false,
      get handler() {
        return input();
      },
    });
  }

  async does(orders: string): Promise<string> {
    this.tell(orders);
    await tick();
    return this.log();
  }

  answer(what: string): void {
    this.#answers.get(what)?.();
  }

  async answered(what: string): Promise<string> {
    this.answer(what);
    await tick();
    return this.log();
  }

  /** Takes it away, as an island that is taken out of its page. */
  async end(): Promise<unknown> {
    this.#next?.fail(new Error("taken away"));
    return this.#over;
  }
}

const ui = readFileSync(new URL("../lib/ui/telos/ui.telos", import.meta.url), "utf8");
const modules = memoryModules({ main: COMPONENT, ui });
const runs = new Map<string, Run>();
beforeAll(async () => {
  const wasm = (await loadTelosWasm()).loadModulesSync("main", modules);
  const module: CompiledModule = await evaluate(
    TelosWasm.instantiateSync(COMPILER).loadModulesSync("main", modules).compile(),
  );
  const program = compiled(module);
  runs.set("on the runtime", (...given) => wasm.run(...given));
  runs.set("as JavaScript", (...given) => program.run(...given));
});

describe.each(["on the runtime", "as JavaScript"])("work that is stopped, %s", (way) => {
  const component = async (): Promise<Component> => {
    const run = runs.get(way);
    if (run === undefined) throw new Error(way);
    const made = new Component(run);
    await tick();
    return made;
  };

  it("lets go of what it held, and `update` hears nothing of it", async () => {
    const part = await component();
    expect(await part.does("replace a, start b")).toBe("open a, open b, read a, read b");
    expect(await part.does("stop")).toBe("read a dropped, close a");
    expect(await part.answered("read a")).toBe("");
    expect(await part.answered("read b")).toBe("close b");
    expect(part.heard).toEqual(["b is read"]);
    // There is nothing left to stop.
    expect(await part.does("stop, stop")).toBe("");
  });

  it("makes way for what replaces it, and others go on", async () => {
    const part = await component();
    await part.does("replace a, other x");
    part.log();
    expect(await part.does("replace b")).toBe("read a dropped, close a, open b, read b");
    expect(await part.does("replace c, replace d")).toBe("read b dropped, close b, open d, read d");
    await part.answered("read d");
    await part.answered("read x");
    expect(part.heard).toEqual(["d is read", "x is read"]);
  });

  it("is over before the next one with its key starts", async () => {
    const part = await component();
    await part.does("replace a");
    part.slow.add("close");
    part.log();
    expect(await part.does("replace b")).toBe("read a dropped, close a");
    expect(await part.does("replace c")).toBe("");
    expect(await part.does("queue d")).toBe("");
    part.slow.delete("close");
    expect(await part.answered("close a")).toBe("open c, read c");
    expect(await part.answered("read c")).toBe("close c, open d, read d");
  });

  it("can be in a queue, which does one after another", async () => {
    const part = await component();
    expect(await part.does("queue a, queue b, queue c")).toBe("open a, read a");
    expect(await part.answered("read a")).toBe("close a, open b, read b");
    expect(await part.does("stop, queue d")).toBe("read b dropped, close b, open d, read d");
    await part.answered("read d");
    expect(part.heard).toEqual(["a is read", "d is read"]);
  });

  it("finishes what it had begun to open, and closes that", async () => {
    const part = await component();
    part.slow.add("open");
    await part.does("replace a");
    expect(await part.does("stop")).toBe("");
    expect(await part.answered("open a")).toBe("close a");
    expect(part.heard).toEqual([]);
  });

  it("says nothing if its answer comes at the same moment, unless `update` heard that first", async () => {
    // The answer goes `turns` of the event loop's smallest steps ahead of the order to stop, or behind it.
    for (let turns = -12; turns <= 12; turns++) {
      const part = await component();
      await part.does("replace a");
      part.log();
      const steps = [() => part.answer("read a"), () => part.tell("replace b")];
      if (turns < 0) steps.reverse();
      steps[0]?.();
      for (let i = 0; i < Math.abs(turns); i++) await Promise.resolve();
      steps[1]?.();
      await tick();
      const log = part.log();
      expect(log.replace("read a dropped, ", "")).toBe("close a, open b, read b");
      // Once it has said that it doesn't want it, it's too late, also if `a` was done by then.
      expect(["> replace a > replace b", "> replace a a is read > replace b"]).toContain(
        part.all.join(" "),
      );
      if (log.includes("dropped")) expect(part.heard).toEqual([]);
      const before = part.all;
      await part.answered("read b");
      expect(part.all).toEqual([...before, "b is read"]);
    }
  });

  it("is everything when the component goes, and what is in a queue never starts", async () => {
    const part = await component();
    await part.does("start a, replace b, queue c");
    part.log();
    expect(String(await part.end())).toBe("Error: taken away");
    expect(part.log().split(", ").toSorted()).toEqual([
      "close a",
      "close b",
      "read a dropped",
      "read b dropped",
    ]);
  });
});
