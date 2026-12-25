// `bracket` under every way to run a program from JavaScript: an acquire that began when the run was
// cancelled is finished, by the call of the handler that is under way, and what it acquired is
// released (spec §9.7). That the runtime does its part is checked in blood/scopes.

import { assert, describe, it } from "@effect/vitest";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Fiber from "effect/Fiber";
import { afterAll } from "vitest";
import { runEntry } from "telos-js/bind";
import { compiled } from "telos-js/compiled";
import { TelosWasm, UNIT, type Program } from "telos-js/wasm";
import * as Telos from "telos-js/wasm/effect";
import { readWasm } from "telos-js/wasm/node";

const SOURCE = `
effect Net = | Ask(what: String) -> Unit

fn hold(name: String) requires Net {
    bracket(fn { Net.Ask("open {name}") }, fn(_) { Net.Ask("close {name}") }, fn(_) { Net.Ask("use {name}") })
}

fn one() requires Net { hold("a") }

fn inside() requires Net {
    bracket(fn { Net.Ask("open pool") }, fn(_) { Net.Ask("close pool") }, fn(_) { hold("a") })
}

fn two() requires Net {
    bracket(fn { Net.Ask("open pool") }, fn(_) { Net.Ask("close pool") }, fn(_) {
        Task.scope(fn {
            let a = Task.Fork(fn { hold("a") })
            let b = Task.Fork(fn { hold("b") })
            (a.Join, b.Join)
        })!
    })
}

effect Pool = | Take(what: String) -> Unit
impl Direct for Pool { Take(what) => Net.Ask(what) }

fn inherited() requires Net {
    boundary(fn(exit) {
        Task.scope(fn {
            Task.Fork(fn {
                bracket(fn { Pool.Take("open") }, fn(_) { Pool.Take("close") }, fn(_) { Pool.Take("use") })
            })
            Net.Ask("wait")
            exit(())
        })!
    }) given Direct
    Net.Ask("end")
}
`;

const folder = mkdtempSync(join(tmpdir(), "telos-bracket-"));
afterAll(() => rmSync(folder, { recursive: true }));
const [source, out] = [join(folder, "app.telos"), join(folder, "app.mjs")];
writeFileSync(source, SOURCE);
const telos = fileURLToPath(new URL("../blood/out/telos", import.meta.url));
execFileSync(telos, ["compile", "--js", "--out", out, source]);
const module = await import(pathToFileURL(out).href);
const wasm = (await TelosWasm.instantiate(readWasm(process.env["TELOS_WASM"]))).load(SOURCE);

/** What the handler of `Net.Ask` does, by argument: how long it takes, or that it ends after the run is
 * stopped, and whether it fails or gives nonsense. */
type Plan = Readonly<
  Record<string, { readonly ms?: number | "after the stop"; readonly gives?: "error" | "nonsense" }>
>;

/** A host that writes down each call and how it ended. */
class Host {
  readonly log: Array<string> = [];
  readonly plan: Plan;
  readonly #stopAt: string | undefined;
  readonly #stop = new AbortController();
  /** Stops the run while it's asked `stopAt`. */
  constructor(plan: Plan, stopAt?: string) {
    this.plan = plan;
    this.#stopAt = stopAt;
  }
  get stop(): AbortSignal | undefined {
    return this.#stopAt === undefined ? undefined : this.#stop.signal;
  }
  readonly ask = async (what: unknown, signal?: AbortSignal): Promise<unknown> => {
    const { ms = 0, gives } = this.plan[String(what)] ?? {};
    this.log.push(String(what));
    signal?.addEventListener("abort", () => this.log.push(`${String(what)} dropped`));
    if (what === this.#stopAt) setTimeout(() => this.#stop.abort());
    if (ms === "after the stop") await once(this.#stop.signal, "abort");
    await new Promise((resolve) => setTimeout(resolve, ms === "after the stop" ? 10 : ms));
    if (gives === "error") throw new Error(`no ${String(what)}`);
    return gives === "nonsense" ? 1n : UNIT;
  };
}

type Way = (entry: string, host: Host, signal?: AbortSignal) => Promise<unknown>;

const asEffect =
  (program: Program): Way =>
  async (entry, host, signal) => {
    const handlers = {
      Net: { Ask: (what: unknown) => Effect.promise((dropped) => host.ask(what, dropped)) },
    };
    const fiber = Effect.runFork(Telos.run(program, entry, [], handlers));
    signal?.addEventListener("abort", () => Effect.runFork(Fiber.interrupt(fiber)));
    const exit = await Effect.runPromise(Fiber.await(fiber));
    if (Exit.isFailure(exit)) throw new Error("failed");
    return exit.value;
  };

const program = compiled(module);
const ways: Readonly<Record<string, Way>> = {
  "Program.run": (entry, host) =>
    wasm.run(entry, [], { Net: { Ask: (x: unknown) => host.ask(x) } }),
  "Program.run, compiled": (entry, host) =>
    program.run(entry, [], { Net: { Ask: (x: unknown) => host.ask(x) } }),
  "the compiled module": (entry, host) =>
    module.default.run(entry, [], { Net: { Ask: (x: unknown) => host.ask(x) } }),
  "generated bindings": (entry, host, signal) =>
    runEntry(
      wasm,
      entry,
      [],
      {
        // The runtime checks the answer.
        Net: async ({ args }, context) => {
          const answer = await host.ask(args[0], context.signal);
          return answer === UNIT ? UNIT : 1n;
        },
      },
      signal === undefined ? {} : { signal },
    ),
  Effect: asEffect(wasm),
  "Effect, compiled": asEffect(program),
};

/** What the handler was asked while `entry` ran, and that the run failed. */
const asked = async (way: Way, entry: string, plan: Plan, stopAt?: string) => {
  const host = new Host(plan, stopAt);
  const failed = await way(entry, host, host.stop).then(
    () => false,
    () => true,
  );
  assert.isTrue(failed);
  return host.log;
};

describe.each(Object.entries(ways))("bracket, run by %s", (name, way) => {
  it("releases a sibling's resource whose acquire was under way when a handler failed", async () => {
    const log = await asked(way, "two", { "open a": { gives: "error" }, "open b": { ms: 20 } });
    assert.deepStrictEqual(log, ["open pool", "open a", "open b", "close b", "close pool"]);
  });

  it("releases what is around an acquire that failed, and doesn't try that again", async () => {
    const log = await asked(way, "inside", { "open a": { gives: "error" } });
    assert.deepStrictEqual(log, ["open pool", "open a", "close pool"]);
  });

  it("goes on with the cleanup when a second acquire fails later", async () => {
    const plan: Plan = { "open a": { gives: "error" }, "open b": { ms: 20, gives: "error" } };
    const log = await asked(way, "two", plan);
    assert.deepStrictEqual(log, ["open pool", "open a", "open b", "close pool"]);
  });

  it("releases with the implementation that a task inherited when it is stopped in its clause", async () => {
    const log = await asked(way, "inherited", {
      wait: { ms: 20 },
      use: { ms: 80 },
      end: { gives: "error" },
    });
    assert.deepStrictEqual(
      log.filter((line) => !line.endsWith(" dropped")),
      ["wait", "open", "use", "close", "end"],
    );
  });

  it("takes an answer that doesn't fit for a failure", async () => {
    const log = await asked(way, "two", { "open a": { gives: "nonsense" }, "open b": { ms: 20 } });
    assert.deepStrictEqual(log, ["open pool", "open a", "open b", "close b", "close pool"]);
  });

  if (name.startsWith("Program.run") || name === "the compiled module") return;

  it("finishes the acquire that is under way when it is stopped", async () => {
    const slow = { ms: "after the stop" } as const;
    assert.deepStrictEqual(await asked(way, "one", { "open a": slow }, "open a"), [
      "open a",
      "close a",
    ]);
    const plan: Plan = { "open a": slow, "use b": slow };
    const log = await asked(way, "two", plan, "use b");
    const all = ["open pool", "open a", "open b", "use b", "use b dropped", "close b", "close a"];
    assert.deepStrictEqual(log, [...all, "close pool"]);
  });
});
