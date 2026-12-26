// `open` of lib/agent and its host, with the plugins of examples/conversation: what's in the log
// after a worker was lost at every place where one can be.

import { assert, describe, it } from "@effect/vitest";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { afterAll } from "vitest";
import {
  MODEL,
  modelHost,
  type ModelMessage,
  type ModelReply,
  type ModelRequest,
  type Sent,
} from "telos-js/agent";
import {
  Conversation,
  fork,
  type Commit,
  type ConversationOptions,
  type Entry,
  type Handlers,
} from "telos-js/agent/conversation";
import { durable, MemoryStore, type Bindings, type Store } from "telos-js/journal";
import { ok } from "telos-js/wasm";
import { TELOS } from "../scripts/telos-command.ts";

const folder = mkdtempSync(join(tmpdir(), "telos-conversation-"));
afterAll(() => rmSync(folder, { recursive: true }));
const root = join(import.meta.dirname, "..");

/** The program of examples/conversation, with the files of `over` in place of its own. */
const compile = async (name: string, over?: string) => {
  const at = join(folder, name);
  for (const from of [
    "lib/agent",
    "examples/conversation",
    ...(over === undefined ? [] : [over]),
  ]) {
    cpSync(join(root, from), at, { recursive: true });
  }
  execFileSync(TELOS, ["compile", "--js", "chat.telos"], { cwd: at });
  return durable(await import(pathToFileURL(join(at, "chat.telos.js")).href));
};
const v1 = await compile("v1");
const v2 = await compile("v2", "examples/conversation/v2");
const brief = await compile("brief", "test/support/conversation");

const FILES = "Files@shell";
const SHELL = "Shell@shell";
const bindings: Bindings = {
  [MODEL]: { version: "v1", class: "observation" },
  [FILES]: { version: "v1", class: "observation" },
};

/** Milliseconds for a test that loses a worker everywhere. */
const SLOW = 120_000;

class Lost extends Error {}

/** Everything outside of a worker: what it stored, and what its tools did. */
class World {
  readonly stores = new Map<string, MemoryStore>();
  readonly did: Array<string> = [];
  /** Where a worker can be lost: counts down, and the worker is lost at 0. */
  left = Infinity;
  places = 0;
  /** The worker that is alive. What an earlier one still tries goes nowhere. */
  alive = 0;
  /** How many were lost. */
  lost = 0;
  /** What else happens while a command runs. */
  during: (what: string, sent: Sent) => Promise<void> = () => Promise.resolve();

  place(worker: number): void {
    if (this.alive !== worker) throw new Lost("the worker is gone");
    this.places++;
    if (--this.left < 0) {
      this.left = Infinity;
      this.alive++;
      this.lost++;
      throw new Lost("the worker is lost here");
    }
  }
  store(worker: number, name: string): Store {
    let memory = this.stores.get(name);
    if (memory === undefined) this.stores.set(name, (memory = new MemoryStore()));
    const kept = memory;
    return {
      records: () => kept.records(),
      append: (index, record) => {
        this.place(worker);
        kept.append(index, record);
        this.place(worker);
      },
    };
  }
  /** A handler that can lose its worker before and after it did its work. */
  does(worker: number, what: string): string {
    this.place(worker);
    this.did.push(what);
    this.place(worker);
    return what;
  }
  host(worker: number, generate: Model): Readonly<Record<string, Handlers>> {
    return {
      ...modelHost((request, sent) => generate(request, sent)),
      [FILES]: {
        Read: (path) => `text of ${this.does(worker, `read ${String(path)}`).slice(5)}`,
      },
      [SHELL]: {
        Run: async (command, sent) => {
          const what = this.does(worker, `ran ${String(command)}`);
          await this.during(what, sent);
          return ok(what);
        },
        Deploy: (version) => ok(this.does(worker, `deployed ${String(version)}`)),
      },
    };
  }
  worker(generate: Model, options: Omit<ConversationOptions, "host" | "stores">): Conversation {
    const worker = ++this.alive;
    return new Conversation({
      stores: (name) => this.store(worker, name),
      bindings,
      host: this.host(worker, (request, sent) => {
        this.place(worker);
        return generate(request, sent);
      }),
      ...options,
    });
  }
  /** The log, straight from the store. */
  get log(): ReadonlyArray<Commit> {
    const records = this.stores.get("log")?.records() ?? [];
    return records.map((record): Commit => JSON.parse(new TextDecoder().decode(record)));
  }
  get entries(): ReadonlyArray<Entry> {
    return this.log.flatMap(({ entries }) => entries);
  }
}

const call = (id: string, tool: string, args: Record<string, string>) => ({
  id,
  tool,
  arguments: args,
});
const replies = (messages: ReadonlyArray<ModelMessage>): number =>
  messages.filter(({ role }) => role === "assistant").length;

/** The model's part. What it says depends only on how often it has spoken. */
const SCRIPT: ReadonlyArray<ModelReply> = [
  {
    text: "Let me see.",
    calls: [
      call("1", "Plan", { item: "build" }),
      call("2", "Plan", { item: "ship" }),
      call("3", "Read", { path: "notes" }),
      call("4", "Run", { command: "make" }),
    ],
  },
  { calls: [call("5", "Run", { command: "make check" })] },
  { text: "It's built." },
  { calls: [call("6", "Finish", { item: "build" }), call("7", "Deploy", { version: "7" })] },
  { text: "It's out." },
];

/** Two messages, the second one after the to-do list has got a new version. */
async function play(world: World, asked: Array<ModelRequest> = []): Promise<void> {
  const generate = (request: ModelRequest): ModelReply => {
    asked.push(request);
    return SCRIPT[replies(request.messages)] ?? {};
  };
  for (const [id, text, program] of [
    ["m1", "Build it", v1],
    ["m2", "Ship it", v2],
  ] as const) {
    for (;;) {
      const worker = world.worker(generate, { program, older: [v1] });
      const { alive } = world;
      try {
        await worker.tell({ id, text });
        let standing = await worker.go();
        while (standing.status === "waiting") {
          const [operation] = standing.operations;
          await worker.settle(operation?.id ?? "", true);
          standing = await worker.go();
        }
        assert.deepStrictEqual(standing, { status: "rest" });
        break;
      } catch (error) {
        if (world.alive === alive) throw error;
      }
    }
  }
}

const INTERRUPTED = { Gave: { Object: [["Err", { Object: [["Interrupted", { Null: null }]] }]] } };

describe("a conversation", () => {
  it("keeps what each plugin knows, over a new version of one of them", async () => {
    const world = new World();
    const asked: Array<ModelRequest> = [];
    await play(world, asked);
    assert.deepStrictEqual(asked.map(todo), [
      "To do:",
      "To do:\n- build\n- ship",
      "To do:\n- build\n- ship",
      "To do:\n- [ ] build\n- [ ] ship",
      "To do:\n- [x] build\n- [ ] ship",
    ]);
    assert.deepStrictEqual(world.did, ["read notes", "ran make", "ran make check", "deployed 7"]);
  });

  it("only ever adds to what the model saw", async () => {
    const asked: Array<ModelRequest> = [];
    await play(new World(), asked);
    for (const [i, { messages, ...first }] of asked.entries()) {
      const before = asked[i - 1];
      if (before === undefined) continue;
      const { messages: seen, ...same } = before;
      assert.deepStrictEqual(first, same);
      assert.deepStrictEqual(messages.slice(0, seen.length), seen);
      assert.isAbove(messages.length, seen.length);
    }
    // The new list has another tool, and only that is told.
    const told = asked[3]?.messages.flatMap((m) => (m.role === "system" ? [m] : [])) ?? [];
    assert.deepStrictEqual(
      told.map(({ tools, gone }) => [tools.map(({ name }) => name), gone]),
      [
        [[], []],
        [["Finish"], []],
      ],
    );
  });

  it("gives thinking back as it was, and counts what everything used", async () => {
    // JavaScript would write some of this in another way.
    const raw = [
      { type: "thinking", thinking: "", signature: 'Eo8B+/=\u2028"' },
      { type: "redacted_thinking", data: "x" },
      { type: "tool_use", input: { b: 1, a: [0.5, null, -1e-7] } },
    ];
    const usage = { input: 10, output: 5, cacheRead: 1000, cacheWrite: 20, dollars: 0.25 };
    const world = new World();
    const asked: Array<ModelRequest> = [];
    const generate = (request: ModelRequest): ModelReply => {
      asked.push(request);
      return asked.length === 1
        ? { calls: [call("1", "Plan", { item: "a" })], thinking: "A list?", raw, usage }
        : { text: "Done.", usage: { ...usage, dollars: 1 } };
    };
    const worker = world.worker(generate, { program: v1 });
    await worker.tell({ id: "m1", text: "Plan it" });
    await worker.go();
    const said = asked[1]?.messages[1];
    assert.deepStrictEqual(said, {
      role: "assistant",
      text: "",
      calls: [call("1", "Plan", { item: "a" })],
      raw,
    });
    assert.strictEqual(JSON.stringify(said?.role === "assistant" && said.raw), JSON.stringify(raw));
    const spent = world.entries.flatMap(({ Spent }) => (Spent === undefined ? [] : [Spent]));
    const used = { input: 10, output: 5, cache_read: 1000, cache_write: 20 };
    assert.deepStrictEqual(spent, [
      { ...used, dollars: 0.25 },
      { ...used, dollars: 1 },
    ]);
  });

  it("shows text as it's written, and keeps it if somebody stops it there", async () => {
    const world = new World();
    const events: Array<string> = [];
    const asked: Array<ModelRequest> = [];
    let aborted = false;
    const worker: Conversation = world.worker(
      async (request, { signal, write }) => {
        asked.push(request);
        if (asked.length > 1) return { text: "Fine." };
        write("Once ");
        write("upon");
        await worker.stop("s1");
        await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve()));
        aborted = true;
        write(" a time");
        return { text: "Once upon a time" };
      },
      {
        program: v1,
        watch: (event) => events.push(event.type === "wrote" ? event.piece : event.type),
      },
    );
    await worker.tell({ id: "m1", text: "Tell me a story" });
    await worker.tell({ id: "m2", text: "And another", when: "later" });
    assert.deepStrictEqual(await worker.go(), { status: "rest" });
    assert.isTrue(aborted);
    assert.deepStrictEqual(events, ["sent", "Once ", "upon", "withdrawn", "added"]);
    assert.strictEqual(world.entries.findLast(({ Stopped }) => Stopped)?.Stopped, "s1");
    await worker.tell({ id: "m3", text: "Shorter" });
    await worker.go();
    assert.deepStrictEqual(
      asked.map(({ messages }) => messages.flatMap((m) => ("text" in m ? m.text : []))),
      [
        ["Tell me a story"],
        ["Tell me a story", "Once upon", "Shorter"],
        ["Tell me a story", "Once upon", "Shorter", "Fine.", "And another"],
      ],
    );
  });

  it("stops between two calls, and keeps the answers it has", async () => {
    const world = new World();
    const script = [
      {
        calls: [
          call("1", "Plan", { item: "a" }),
          call("2", "Run", { command: "sleep" }),
          call("3", "Deploy", { version: "8" }),
        ],
      },
    ];
    let asked = 0;
    const worker = world.worker((request) => (asked++, says(script)(request)), { program: v1 });
    world.during = async (what, { signal }) => {
      if (what !== "ran sleep") return;
      // From another process, which has the same stores.
      const other = new Conversation({
        stores: (name) => world.store(world.alive, name),
        program: v1,
        host: {},
      });
      await other.stop("s1");
      worker.wake();
      await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve()));
    };
    await worker.tell({ id: "m1", text: "Go" });
    assert.deepStrictEqual(await worker.go(), { status: "rest" });
    assert.deepStrictEqual(answer(world, "1"), { Gave: { Null: null } });
    assert.deepStrictEqual(answer(world, "2"), INTERRUPTED);
    assert.deepStrictEqual(answer(world, "3"), INTERRUPTED);
    assert.deepStrictEqual([asked, world.did], [1, ["ran sleep"]]);
    // It's over with the next message, and there's nothing to stop at rest.
    await worker.tell({ id: "m2", text: "Go on" });
    await worker.go();
    await worker.stop("s2");
    assert.deepStrictEqual(await worker.go(), { status: "rest" });
    await worker.tell({ id: "m3", text: "Go on" });
    await worker.go();
    assert.strictEqual(asked, 3);
  });

  it("stops a run before its next step", async () => {
    const world = new World();
    let paused = false;
    let asked = 0;
    const generate = (request: ModelRequest) => {
      asked++;
      paused = true;
      return says(SCRIPT)(request);
    };
    const worker = world.worker(generate, { program: v1, pause: () => paused });
    await worker.tell({ id: "m1", text: "Build it" });
    await worker.go();
    paused = false;
    await worker.stop("s1");
    // Said after the stop: the calls are still not made.
    await worker.tell({ id: "m2", text: "What's left?" });
    await worker.go();
    assert.deepStrictEqual([asked, world.did], [2, []]);
    assert.deepStrictEqual(answer(world, "4"), INTERRUPTED);
  });

  it(
    "goes on correctly after a stop and a withdrawn question, wherever its worker is lost",
    async () => {
      const { places } = await eachPlace(interrupted);
      assert.isAbove(places, 50);
    },
    SLOW,
  );

  it(
    "goes on correctly wherever its worker is lost",
    async () => {
      await everywhere(play, ["4", "5", "7"]);
    },
    SLOW,
  );

  it("finishes a step on the program that began it", async () => {
    const world = new World();
    const model = () => world.worker(says(SCRIPT), { program: v1 });
    await stopAt(world, "ran make", model());
    // The new list wouldn't know this call of the old one.
    const next = world.worker(says(SCRIPT), { program: v2, older: [v1] });
    assert.deepStrictEqual(await next.go(), { status: "rest" });
    const [first, second, third] = world.log;
    assert.strictEqual(first?.program, second?.program);
    assert.strictEqual(third?.program, v2.version.source);
    assert.deepStrictEqual(answer(world, "4"), INTERRUPTED);
    // Reading was under way too, and may be asked again.
    assert.deepStrictEqual(world.did, ["read notes", "ran make", "read notes", "ran make check"]);
  });

  it("asks a person about a command that can't say what became of it", async () => {
    const world = new World();
    const options = { program: v1, bindings: {} };
    await stopAt(world, "read notes", world.worker(says(SCRIPT), options));
    const next = world.worker(says(SCRIPT), options);
    const standing = await next.go();
    assert.strictEqual(standing.status, "held");
    if (standing.status !== "held") return;
    assert.strictEqual(standing.reason, "Files@shell.Read may have been done, and it can't say so");
    await next.settle(standing.operation?.id ?? "", "text of notes");
    assert.deepStrictEqual(await next.go(), { status: "rest" });
    assert.deepStrictEqual(answer(world, "3"), { Gave: { Text: "text of notes" } });
  });

  it("pauses between two steps", async () => {
    const world = new World();
    let paused = false;
    const worker = world.worker(
      (request) => {
        paused = true;
        return says(SCRIPT)(request);
      },
      { program: v1, pause: () => paused },
    );
    await worker.tell({ id: "m1", text: "Build it" });
    assert.deepStrictEqual(await worker.go(), { status: "paused" });
    assert.deepStrictEqual([world.log.length, world.did], [1, []]);
    paused = false;
    assert.deepStrictEqual(await worker.go(), { status: "paused" });
    assert.deepStrictEqual([world.log.length, world.did.length], [3, 2]);
  });

  it("can give up a step whose program is gone", async () => {
    const world = new World();
    await stopAt(world, "ran make", world.worker(says(SCRIPT), { program: v1 }));
    const next = world.worker(says(SCRIPT), { program: v2 });
    assert.deepStrictEqual(await next.go(), {
      status: "held",
      reason: `the step under way needs the program ${v1.version.source}`,
    });
    await next.giveUp();
    assert.deepStrictEqual(await next.go(), { status: "rest" });
    // Nobody can read what the lost calls did, so all of them count as cut short.
    for (const id of ["1", "2", "3", "4"]) assert.deepStrictEqual(answer(world, id), INTERRUPTED);
    assert.deepStrictEqual(world.did.slice(-2), ["ran make", "ran make check"]);
  });

  it("holds when a plugin is older than its state", async () => {
    const world = new World();
    await play(world);
    const old = world.worker(says(SCRIPT), { program: v1 });
    await old.tell({ id: "m3", text: "And now?" });
    const before = world.log.length;
    assert.deepStrictEqual(await old.go(), {
      status: "held",
      reason: "the state of todo has version 2, which is newer than 1",
    });
    assert.strictEqual(world.log.length, before);
  });

  it("hears a message between two steps, and one for later after the answer", async () => {
    const asked: Array<ModelRequest> = [];
    const world = new World();
    const steered: Conversation = world.worker(
      async (request) => {
        asked.push(request);
        if (asked.length === 1) {
          await steered.tell({ id: "later", text: "Then ship it", when: "later" });
          await steered.tell({ id: "now", text: "Use clang" });
        }
        return says(SCRIPT)(request);
      },
      { program: v1 },
    );
    await steered.tell({ id: "m1", text: "Build it" });
    await steered.go();
    const roles = (request?: ModelRequest) =>
      request?.messages.map((m) => (m.role === "user" ? m.text : m.role));
    assert.deepStrictEqual(roles(asked[1]), [
      "Build it",
      "assistant",
      "tool",
      "tool",
      "tool",
      "tool",
      "Use clang",
      "system",
    ]);
    assert.deepStrictEqual(roles(asked[3])?.slice(-2), ["assistant", "Then ship it"]);
  });

  it("forks with what the plugins knew then", async () => {
    const world = new World();
    await play(world);
    const branch = new World();
    // Up to the answer to the first message, before anything was finished.
    const steps = world.log.findIndex(({ again }) => !again) + 1;
    await fork(world.store(world.alive, "log"), branch.store(branch.alive, "log"), steps);
    let seen = "";
    const worker = branch.worker(
      (request) => {
        seen = todo(request);
        return { text: "Two things." };
      },
      { program: v2 },
    );
    await worker.tell({ id: "m2", text: "What's left?" });
    assert.deepStrictEqual(await worker.go(), { status: "rest" });
    assert.include(seen, "- [ ] build\n- [ ] ship");
  });

  it("ends a run that never comes to an answer, however often it's summed up", async () => {
    const world = new World();
    let asked = 0;
    const worker = world.worker(
      ({ messages }) => {
        const last = messages.at(-1);
        if (last?.role === "user" && last.text.startsWith("Sum up")) return { text: "Plans." };
        return { calls: [call(`c${asked++}`, "Plan", { item: "one more" })] };
      },
      { program: brief },
    );
    await worker.tell({ id: "m1", text: "Plan" });
    assert.deepStrictEqual(await worker.go(), { status: "rest" });
    assert.strictEqual(asked, 20);
    assert.isTrue(world.log.some(({ whole }) => whole));
    const ends = world.entries.flatMap(({ Ended }) => Ended ?? []);
    assert.deepStrictEqual(ends, ["no answer after 20 turns"]);
  });

  it(
    "sums up a long conversation, and goes on correctly if that is cut short",
    async () => {
      const lengths: Array<number> = [];
      const long = async (world: World): Promise<void> => {
        const generate = ({ messages }: ModelRequest): ModelReply => {
          lengths.push(messages.length);
          const last = messages.findLast(({ role }) => role !== "system");
          if (last?.role === "user" && last.text.startsWith("Sum up")) {
            return { text: `sum of ${messages.length - 1}` };
          }
          const n = last?.role === "user" && last.text.length === 1 ? last.text : undefined;
          return n === undefined
            ? { text: "Noted." }
            : { calls: [call(`c${n}`, "Plan", { item: `item ${n}` })] };
        };
        await through(world, ["1", "2"], () => world.worker(generate, { program: brief }));
      };
      const calm = await everywhere(long, []);
      const whole = calm.log.findIndex((commit) => commit.whole);
      assert.isAbove(whole, 0);
      assert.isAtMost(Math.max(...lengths), 6);
      // From there on the log is all that a step needs: the state of the list is in it.
      const alone = new World();
      const records = calm.stores.get("log")?.records() ?? [];
      const rest = alone.store(alone.alive, "log");
      for (const [i, record] of records.slice(calm.log.findLastIndex((c) => c.whole)).entries()) {
        // oxlint-disable-next-line no-await-in-loop -- a store takes them in order
        await rest.append(i, record);
      }
      let seen = "";
      const worker = alone.worker(
        (request) => {
          seen = todo(request);
          return { text: "Two." };
        },
        { program: brief },
      );
      await worker.tell({ id: "last", text: "How many?" });
      assert.deepStrictEqual(await worker.go(), { status: "rest" });
      assert.include(seen, "To do:\n- item 1\n- item 2");
    },
    SLOW,
  );
});

/** The to-do list, as the model knows it. */
const todo = ({ instructions, messages }: ModelRequest): string =>
  [instructions, ...messages.flatMap((m) => (m.role === "system" ? m.told : []))]
    .flatMap((text) => text.split("\n\n"))
    .findLast((text) => text.startsWith("To do:")) ?? "";

/** A run that somebody stops during a command, and one where they say something else than yes or no. */
async function interrupted(world: World, lost = "nowhere"): Promise<void> {
  const script = [
    { calls: [call("1", "Plan", { item: "a" }), call("2", "Run", { command: "sleep" })] },
    { calls: [call("3", "Plan", { item: "b" }), call("4", "Deploy", { version: "7" })] },
    { text: "I won't." },
  ];
  const next = () => world.worker(says(script), { program: v1 });
  let running: Conversation | undefined;
  world.during = async (_, { signal }) => {
    await running?.stop("s1");
    await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve()));
  };
  await until(world, async () => {
    running = next();
    await running.tell({ id: "m1", text: "Go" });
    // They stop it in any case, and maybe before the command.
    if (world.entries.some(({ Said }) => Said !== undefined)) await running.stop("s1");
    assert.deepStrictEqual(await running.go(), { status: "rest" }, lost);
  });
  assert.deepStrictEqual(
    world.entries.flatMap(({ Stopped }) => Stopped ?? []),
    ["s1"],
    lost,
  );
  assert.deepStrictEqual(answer(world, "2"), INTERRUPTED, lost);
  assert.isAtMost(world.did.length, 1, lost);
  let asked = false;
  await until(world, async () => {
    const worker = next();
    await worker.tell({ id: "m2", text: "Deploy" });
    if (asked) await worker.tell({ id: "m3", text: "Wait" });
    let standing = await worker.go();
    if (standing.status === "waiting") {
      asked = true;
      assert.deepStrictEqual(
        standing.operations.map(({ op }) => op),
        ["Approve"],
      );
      await worker.tell({ id: "m3", text: "Wait" });
      standing = await worker.go();
    }
    assert.deepStrictEqual(standing, { status: "rest" }, lost);
  });
  assert.isTrue(asked);
  assert.isAtMost(world.did.length, 1, lost);
  assert.match(JSON.stringify(answer(world, "4")), /Refused.*said something else/, lost);
  assert.strictEqual(world.entries.findLast(({ Said }) => Said)?.Said?.text, "I won't.", lost);
  // Every call has one answer.
  const done = world.entries.flatMap(({ Done }) => Done?.[0] ?? []);
  assert.deepStrictEqual(done, ["1", "2", "3", "4"], lost);
}

/** `run`, again and again while the worker that did it is lost. */
async function until(world: World, run: () => Promise<void>): Promise<void> {
  for (;;) {
    const before = world.lost;
    try {
      // oxlint-disable-next-line no-await-in-loop -- one worker after the other
      return await run();
    } catch (error) {
      if (world.lost === before) throw error;
    }
  }
}

type Model = (request: ModelRequest, sent: Sent) => ModelReply | Promise<ModelReply>;
function says(script: ReadonlyArray<ModelReply>): (request: ModelRequest) => ModelReply {
  return ({ messages }) => script[replies(messages)] ?? {};
}

function answer(world: World, id: string): unknown {
  return world.entries.find(({ Done }) => Done?.[0] === id)?.Done?.[1];
}

/** Start with "Build it", and lose the worker once a tool `did` its work. */
async function stopAt(world: World, did: string, worker: Conversation): Promise<void> {
  const { does } = world;
  world.does = function (alive, what) {
    const done = does.call(this, alive, what);
    if (what === did && this.alive === alive) {
      this.alive++;
      throw new Lost("the worker is lost here");
    }
    return done;
  };
  await worker.tell({ id: "m1", text: "Build it" });
  let lost = false;
  await worker.go().catch(() => (lost = true));
  assert.isTrue(lost);
  world.does = does;
}

/** Say `texts` one after the other. A worker that is lost gets a successor. */
async function through(
  world: World,
  texts: ReadonlyArray<string>,
  next: () => Conversation,
): Promise<void> {
  for (const text of texts) {
    for (;;) {
      const worker = next();
      const { alive } = world;
      try {
        // oxlint-disable no-await-in-loop -- a conversation
        await worker.tell({ id: text, text });
        assert.deepStrictEqual(await worker.go(), { status: "rest" });
        // oxlint-enable no-await-in-loop
        break;
      } catch (error) {
        if (world.alive === alive) throw error;
      }
    }
  }
}

/**
 * `run`, once for each place where its worker can be lost: before and after each record that it stores,
 * and before and after what each handler does. Gives the world where nothing happened.
 */
async function eachPlace(run: (world: World, lost?: string) => Promise<void>): Promise<World> {
  const calm = new World();
  await run(calm);
  for (let at = 0; at < calm.places; at++) {
    const world = new World();
    world.left = at;
    // oxlint-disable-next-line no-await-in-loop -- one world after the other
    await run(world, `lost at ${at}`);
  }
  return calm;
}

/**
 * Wherever the worker of `run` is lost, the log has to come out as if nothing had happened, but for the
 * answers of `commands`, which may be `Interrupted`.
 */
async function everywhere(
  run: (world: World) => Promise<void>,
  commands: ReadonlyArray<string>,
): Promise<World> {
  const answersOf = (world: World) =>
    new Map(
      world.entries.flatMap(({ Done }) =>
        Done === undefined ? [] : [[String(Done[0]), Done[1]] as const],
      ),
    );
  const without = (w: World) => w.entries.filter(({ Done }) => Done === undefined);
  const cut = new Set<string>();
  const first = new World();
  await run(first);
  const answers = answersOf(first);
  const calm = await eachPlace(async (world, lost) => {
    await run(world);
    const others = answersOf(world);
    assert.deepStrictEqual([...others.keys()].toSorted(), [...answers.keys()].toSorted(), lost);
    for (const [id, got] of others) {
      if (JSON.stringify(got) === JSON.stringify(INTERRUPTED)) cut.add(id);
      else assert.deepStrictEqual(got, answers.get(id), lost);
    }
    assert.deepStrictEqual(without(world), without(first), lost);
    // A command is never sent twice. Reading may be.
    const did = world.did.filter((what) => !what.startsWith("read"));
    assert.strictEqual(did.length, new Set(did).size, lost);
  });
  assert.deepStrictEqual([...cut].toSorted(), commands);
  assert.isAbove(calm.places, 50);
  return calm;
}
