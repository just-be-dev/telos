// A conversation with an agent as an actor (lib/agent/conversation.telos), with the plugins of examples/conversation: what's in
// its log after the process was lost at every place where that can be. The objects are those of lib/worker, in this process.

import { assert, describe, it } from "@effect/vitest";
import { execFile, execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { setImmediate as soon, setTimeout as sleep } from "node:timers/promises";
import { afterAll, afterEach } from "vitest";
import type { ModelMessage, ModelReply, ModelRequest } from "telos-js/agent";
import {
  CONVERSATION,
  conversationHost,
  type Entry,
  type Writing,
} from "telos-js/agent/conversation";
import type { CompiledModule } from "telos-js/compiled";
import { ok } from "telos-js/wasm";
import { actor, type Sent } from "telos-js/worker/actors";
import { TELOS } from "../scripts/telos-command.ts";
import { World, type Life } from "./support/objects.ts";

const folder = mkdtempSync(join(tmpdir(), "telos-conversation-"));
afterAll(() => rmSync(folder, { recursive: true }));
const root = join(import.meta.dirname, "..");

/** The program of examples/conversation, with the files of `over` in place of its own. */
const compile = async (name: string, over?: string): Promise<CompiledModule> => {
  const at = join(folder, name);
  for (const from of [
    "lib/actor",
    "lib/agent",
    "examples/conversation",
    ...(over === undefined ? [] : [over]),
  ]) {
    cpSync(join(root, from), at, { recursive: true });
  }
  cpSync(join(root, "lib/worker/http.telos"), join(at, "http.telos"));
  execFileSync(TELOS, ["compile", "--js", "chat.telos"], { cwd: at });
  return import(pathToFileURL(join(at, "chat.telos.js")).href);
};
const [v1, v2, brief] = await Promise.all([
  compile("v1"),
  compile("v2", "examples/conversation/v2"),
  compile("brief", "test/support/conversation"),
]);

const FILES = "Files@shell";
const SHELL = "Shell@shell";

/** Milliseconds for a test that loses its process everywhere. */
const SLOW = 120_000;

type Model = (request: ModelRequest, sent: Writing) => ModelReply | Promise<ModelReply>;
type Standing =
  | string
  | {
      readonly Asking?: ReadonlyArray<{
        readonly id: string;
        readonly tool: string;
        readonly arguments: unknown;
      }>;
      readonly Held?: string;
    };

const worlds: Array<World> = [];
afterEach(() => {
  for (const world of worlds.splice(0)) world.stop();
});

/** A conversation, and what happens around it. */
class Chat {
  readonly world: World;
  readonly events: Array<string> = [];
  generate: Model;
  program: CompiledModule;
  /** What else happens while a command runs. */
  during: (what: string, sent: Sent) => Promise<void> = () => Promise.resolve();
  /** Whether reading can be done again. */
  again = true;

  constructor(program: CompiledModule, generate: Model) {
    this.program = program;
    this.generate = generate;
    this.world = new World((life) => this.#classes(life));
    worlds.push(this.world);
  }

  #classes(life: Life) {
    const effects = () => ({
      ...conversationHost(
        async (request, sent) => {
          await life.place();
          return this.generate(request, sent);
        },
        (piece) => this.events.push(piece),
      ),
      [FILES]: {
        Read: async (path: string, sent: Sent) => {
          const what = await life.does(`read ${path}`);
          await this.during(what, sent);
          return `text of ${path}`;
        },
      },
      [SHELL]: {
        Run: async (command: string, sent: Sent) => {
          const what = await life.does(`ran ${command}`);
          await this.during(what, sent);
          return ok(what);
        },
        Deploy: async (version: string) => ok(await life.does(`deployed ${version}`)),
      },
    });
    const files = this.again ? { [FILES]: { version: "v1", class: "observation" } as const } : {};
    const jobs = { work: "chat_work", bindings: { ...CONVERSATION, ...files } };
    return { Chat: actor(this.program, "chat_object", effects, jobs) };
  }

  /** The process ends, and the next one has another program. */
  deploy(program: CompiledModule): void {
    this.program = program;
    this.world.lose();
  }

  #send<A>(operation: string, args: Readonly<Record<string, unknown>> = {}): Promise<A> {
    return this.world.ask("Chat/one", operation, args);
  }
  async say(id: string, text: string, later = false): Promise<void> {
    await this.#send("Say", { id, text, later });
  }
  async stop(id: string): Promise<void> {
    await this.#send("Stop", { id });
  }
  async approve(call: string, yes: boolean): Promise<void> {
    await this.#send("Approve", { call, yes });
  }
  async pause(on: boolean): Promise<void> {
    await this.#send("Pause", { on });
  }
  /** Begins with what `Read` gives of another one, up to entry number `to`. */
  async begin(other: Chat, to: number): Promise<void> {
    const log: ReadonlyArray<unknown> = await other.#send("Read", { from: 0 });
    await this.#send("Begin", { log: log.slice(0, to) });
  }
  log(): ReadonlyArray<Entry> {
    return this.world.log("Chat/one");
  }
  /** Where it stands once nothing is under way. */
  async rest(lost = "nowhere"): Promise<Standing> {
    for (;;) {
      // oxlint-disable no-await-in-loop -- until it's there
      const answered: Exclude<Standing, string> = await this.#send("Standing");
      const [name = ""] = Object.keys(answered);
      const standing = name === "Asking" || name === "Held" ? answered : name;
      if (standing !== "Working") return standing;
      const [failed] = this.world.failed("Chat/one");
      if (failed !== undefined) throw new Error(`${failed.job}: ${failed.reason}, lost ${lost}`);
      await sleep(2);
      // oxlint-enable no-await-in-loop
    }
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
async function play(chat: Chat, asked: Array<ModelRequest> = [], lost?: string): Promise<void> {
  chat.generate = (request) => {
    asked.push(request);
    return SCRIPT[replies(request.messages)] ?? {};
  };
  await chat.say("m1", "Build it");
  assert.strictEqual(await chat.rest(lost), "Resting", lost);
  chat.deploy(v2);
  await chat.say("m2", "Ship it");
  await yes(chat, lost);
}

/** Says yes to whatever is asked. */
async function yes(chat: Chat, lost?: string): Promise<void> {
  for (;;) {
    // oxlint-disable no-await-in-loop -- one question after the other
    const standing = await chat.rest(lost);
    if (typeof standing === "string" || standing.Asking === undefined) {
      return assert.strictEqual(standing, "Resting", lost);
    }
    for (const { id } of standing.Asking) await chat.approve(id, true);
    // oxlint-enable no-await-in-loop
  }
}

const INTERRUPTED = { Gave: { Object: [["Err", { Object: [["Interrupted", { Null: null }]] }]] } };
const nobody: Model = () => ({});

describe("a conversation", () => {
  it("keeps what each plugin knows, over a new version of one of them", async () => {
    const chat = new Chat(v1, nobody);
    const asked: Array<ModelRequest> = [];
    await play(chat, asked);
    assert.deepStrictEqual(asked.map(todo), [
      "To do:",
      "To do:\n- build\n- ship",
      "To do:\n- build\n- ship",
      "To do:\n- [ ] build\n- [ ] ship",
      "To do:\n- [x] build\n- [ ] ship",
    ]);
    assert.deepStrictEqual(chat.world.did, [
      "read notes",
      "ran make",
      "ran make check",
      "deployed 7",
    ]);
  });

  it("only ever adds to what the model saw", async () => {
    const asked: Array<ModelRequest> = [];
    await play(new Chat(v1, nobody), asked);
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
    const asked: Array<ModelRequest> = [];
    const chat = new Chat(v1, (request) => {
      asked.push(request);
      return asked.length === 1
        ? { calls: [call("1", "Plan", { item: "a" })], thinking: "A list?", raw, usage }
        : { text: "Done.", usage: { ...usage, dollars: 1 } };
    });
    await chat.say("m1", "Plan it");
    await chat.rest();
    const said = asked[1]?.messages[1];
    assert.deepStrictEqual(said, {
      role: "assistant",
      text: "",
      calls: [call("1", "Plan", { item: "a" })],
      raw,
    });
    assert.strictEqual(JSON.stringify(said?.role === "assistant" && said.raw), JSON.stringify(raw));
    const spent = chat.log().flatMap(({ Spent }) => (Spent === undefined ? [] : [Spent]));
    const used = { input: 10, output: 5, cache_read: 1000, cache_write: 20 };
    assert.deepStrictEqual(spent, [
      { ...used, dollars: 0.25 },
      { ...used, dollars: 1 },
    ]);
  });

  it("shows text as it's written, and keeps it if somebody stops it there", async () => {
    const asked: Array<ModelRequest> = [];
    let aborted = false;
    const chat: Chat = new Chat(v1, async (request, { signal, write }) => {
      asked.push(request);
      if (asked.length > 1) return { text: "Fine." };
      write("Once ");
      write("upon");
      void chat.stop("s1");
      await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve()));
      aborted = true;
      write(" a time");
      return { text: "Once upon a time" };
    });
    await chat.say("m1", "Tell me a story");
    await chat.say("m2", "And another", true);
    assert.strictEqual(await chat.rest(), "Resting");
    assert.isTrue(aborted);
    assert.deepStrictEqual(chat.events, ["Once ", "upon"]);
    assert.strictEqual(chat.log().findLast(({ Stopped }) => Stopped)?.Stopped, "s1");
    await chat.say("m3", "Shorter");
    await chat.rest();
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
    let asked = 0;
    const script = [
      {
        calls: [
          call("1", "Plan", { item: "a" }),
          call("2", "Run", { command: "sleep" }),
          call("3", "Deploy", { version: "8" }),
        ],
      },
    ];
    const chat = new Chat(v1, (request) => (asked++, says(script)(request)));
    chat.during = async (what, { signal }) => {
      if (what !== "ran sleep") return;
      void chat.stop("s1");
      await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve()));
    };
    await chat.say("m1", "Go");
    // Until then the third call waits for a person.
    while ((await chat.rest()) !== "Resting") {
      // oxlint-disable-next-line no-await-in-loop -- until it's stopped
      await sleep(2);
    }
    assert.deepStrictEqual(answer(chat, "1"), { Gave: { Null: null } });
    assert.deepStrictEqual(answer(chat, "2"), INTERRUPTED);
    assert.deepStrictEqual(answer(chat, "3"), INTERRUPTED);
    assert.deepStrictEqual([asked, chat.world.did], [1, ["ran sleep"]]);
    // It's over with the next message, and there's nothing to stop at rest.
    await chat.say("m2", "Go on");
    await chat.rest();
    await chat.stop("s2");
    assert.strictEqual(await chat.rest(), "Resting");
    await chat.say("m3", "Go on");
    // The first stop again, from somebody who didn't get an answer.
    await chat.stop("s1");
    await chat.rest();
    assert.strictEqual(asked, 3);
  });

  it("stops a run before its next step", async () => {
    let asked = 0;
    const chat: Chat = new Chat(v1, async (request) => {
      asked++;
      await chat.pause(true);
      return says(SCRIPT)(request);
    });
    await chat.say("m1", "Build it");
    assert.strictEqual(await chat.rest(), "Paused");
    await chat.stop("s1");
    // Said after the stop: the calls are still not made.
    await chat.say("m2", "What's left?");
    await chat.pause(false);
    assert.strictEqual(await chat.rest(), "Paused");
    assert.deepStrictEqual([asked, chat.world.did], [2, []]);
    assert.deepStrictEqual(answer(chat, "4"), INTERRUPTED);
  });

  it(
    "goes on correctly after a stop and a withdrawn question, wherever its process is lost",
    async () => {
      const { world } = await eachPlace(v1, interrupted);
      assert.isAbove(world.places, 50);
    },
    SLOW,
  );

  it(
    "goes on correctly wherever its process is lost",
    async () => {
      await everywhere(v1, (chat, lost) => play(chat, [], lost), ["4", "5", "7"]);
    },
    SLOW,
  );

  it("counts the calls of a step as cut short if another program has to go on with it", async () => {
    const chat = new Chat(v1, says(SCRIPT));
    chat.during = async (what) => {
      if (what !== "ran make") return;
      chat.deploy(v2);
      await new Promise(() => undefined);
    };
    await chat.say("m1", "Build it");
    assert.strictEqual(await chat.rest(), "Resting");
    // Nobody can read what the lost calls did, so all of them count as cut short.
    for (const id of ["1", "2", "3", "4"]) {
      // oxlint-disable-next-line no-await-in-loop -- one after the other
      assert.deepStrictEqual(answer(chat, id), INTERRUPTED);
    }
    assert.deepStrictEqual(chat.world.did, ["read notes", "ran make", "ran make check"]);
  });

  it("waits for somebody if a command can't say what became of it", async () => {
    const chat = new Chat(v1, says(SCRIPT));
    chat.again = false;
    chat.during = async (what) => {
      if (what !== "read notes" || chat.world.lost > 0) return;
      chat.world.lose();
      await new Promise(() => undefined);
    };
    await chat.say("m1", "Build it");
    let failed = chat.world.failed("Chat/one");
    while (failed.length === 0) {
      // oxlint-disable-next-line no-await-in-loop -- until it's there
      await soon();
      failed = chat.world.failed("Chat/one");
    }
    assert.strictEqual(
      failed[0]?.reason,
      "Files@shell.Read may have been done, and it can't say so",
    );
    // It hears messages in the meantime, but doesn't go on.
    await chat.say("m2", "Well?");
    chat.during = () => Promise.resolve();
    assert.isTrue(chat.world.retry("Chat/one", failed[0]?.id ?? ""));
    assert.strictEqual(await chat.rest(), "Resting");
    assert.deepStrictEqual(answer(chat, "3"), INTERRUPTED);
    assert.strictEqual(chat.log().findLast(({ Heard }) => Heard)?.Heard?.[0], "m2");
  });

  it("holds when a plugin is older than its state, and goes on with a newer one", async () => {
    const chat = new Chat(v1, nobody);
    await play(chat);
    chat.deploy(v1);
    await chat.say("m3", "And now?");
    const before = chat.log().length;
    assert.deepStrictEqual(await chat.rest(), {
      Held: "the state of todo has version 2, which is newer than 1",
    });
    assert.strictEqual(chat.log().length, before);
    chat.deploy(v2);
    await chat.say("m4", "Again");
    assert.strictEqual(await chat.rest(), "Resting");
    const heard = chat.log().flatMap(({ Heard }) => Heard?.[0] ?? []);
    assert.deepStrictEqual(heard, ["m1", "m2", "m3", "m4"]);
  });

  it("hears a message between two steps, and one for later after the answer", async () => {
    const asked: Array<ModelRequest> = [];
    const chat: Chat = new Chat(v1, async (request) => {
      asked.push(request);
      if (asked.length === 1) {
        await chat.say("later", "Then ship it", true);
        await chat.say("now", "Use clang");
        // The same one again, from somebody who didn't get an answer.
        await chat.say("now", "Use clang");
      }
      return says(SCRIPT)(request);
    });
    await chat.say("m1", "Build it");
    await yes(chat);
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

  it("begins with a part of another one, and what the plugins knew then", async () => {
    const chat = new Chat(v1, nobody);
    await play(chat);
    const log = chat.log();
    // Up to the answer to the first message, before anything was finished.
    const second = log.findIndex(({ Heard }) => Heard?.[0] === "m2");
    let seen = "";
    const branch = new Chat(v2, (request) => {
      seen = todo(request);
      return { text: "Two things." };
    });
    await branch.begin(chat, second);
    await branch.say("m2", "What's left?");
    assert.strictEqual(await branch.rest(), "Resting");
    assert.include(seen, "- [ ] build\n- [ ] ship");
  });

  it("ends a run that never comes to an answer, however often it's summed up", async () => {
    let asked = 0;
    const chat = new Chat(brief, ({ messages }) => {
      const last = messages.at(-1);
      if (last?.role === "user" && last.text.startsWith("Sum up")) return { text: "Plans." };
      return { calls: [call(`c${asked++}`, "Plan", { item: "one more" })] };
    });
    await chat.say("m1", "Plan");
    assert.strictEqual(await chat.rest(), "Resting");
    assert.strictEqual(asked, 20);
    const log = chat.log();
    assert.isTrue(log.some(({ Shortened }) => Shortened !== undefined));
    const ends = log.flatMap(({ Ended }) => Ended ?? []);
    assert.deepStrictEqual(ends, ["no answer after 20 turns"]);
  });

  it(
    "sums up a long conversation, and goes on correctly if that is cut short",
    async () => {
      const lengths: Array<number> = [];
      let seen = "";
      const generate: Model = (request) => {
        const { messages } = request;
        seen = todo(request);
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
      const calm = await everywhere(
        brief,
        async (chat, lost) => {
          chat.generate = generate;
          for (const text of ["1", "2"]) {
            // oxlint-disable no-await-in-loop -- a conversation
            await chat.say(text, text);
            assert.strictEqual(await chat.rest(lost), "Resting", lost);
            // oxlint-enable no-await-in-loop
          }
        },
        [],
      );
      const log = calm.log();
      assert.isTrue(log.some(({ Shortened }) => Shortened !== undefined));
      assert.isAtMost(Math.max(...lengths), 6);
      // What a step gets begins with the summary, and the state of the list is in it.
      await calm.say("last", "How many?");
      assert.strictEqual(await calm.rest(), "Resting");
      assert.include(seen, "To do:\n- item 1\n- item 2");
    },
    SLOW,
  );

  it("runs in workerd, where a process is really killed", async () => {
    const demo = join(root, "examples/conversation/demo.mjs");
    const { stdout } = await promisify(execFile)(process.execPath, [demo], { cwd: root });
    assert.include(stdout, "Interrupted");
    const [, outside = ""] = stdout.split("What happened outside\n");
    const did = outside.trim().split(/\n */);
    assert.deepStrictEqual(did, ["make", "make status", "deploy 7"]);
  }, 60_000);
});

/** The to-do list, as the model knows it. */
const todo = ({ instructions, messages }: ModelRequest): string =>
  [instructions, ...messages.flatMap((m) => (m.role === "system" ? m.told : []))]
    .flatMap((text) => text.split("\n\n"))
    .findLast((text) => text.startsWith("To do:")) ?? "";

/** A run that somebody stops during a command, and one where they say something else than yes or no. */
async function interrupted(chat: Chat, lost?: string): Promise<void> {
  const script = [
    { calls: [call("1", "Plan", { item: "a" }), call("2", "Run", { command: "sleep" })] },
    { calls: [call("3", "Plan", { item: "b" }), call("4", "Deploy", { version: "7" })] },
    { text: "I won't." },
  ];
  const stop = async ({ signal }: Sent): Promise<void> => {
    void chat.stop("s1");
    await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve()));
  };
  chat.during = (_, sent) => stop(sent);
  chat.generate = async (request, sent) => {
    // The process was lost before they could stop the command, so they stop what comes after it.
    if (replies(request.messages) === 1 && !JSON.stringify(request).includes("Deploy it")) {
      await stop(sent);
    }
    return says(script)(request);
  };
  await chat.say("m1", "Go");
  assert.strictEqual(await chat.rest(lost), "Resting", lost);
  const log = chat.log();
  assert.deepStrictEqual(
    log.flatMap(({ Stopped }) => Stopped ?? []),
    ["s1"],
    lost,
  );
  assert.deepStrictEqual(answer(chat, "2"), INTERRUPTED, lost);
  assert.isAtMost(chat.world.did.length, 1, lost);
  await chat.say("m2", "Deploy it");
  const standing = await chat.rest(lost);
  assert.deepStrictEqual(
    standing,
    {
      Asking: [{ id: "4", tool: "Deploy", arguments: { Object: [["version", { Text: "7" }]] } }],
    },
    lost,
  );
  await chat.say("m3", "Wait");
  assert.strictEqual(await chat.rest(lost), "Resting", lost);
  assert.isAtMost(chat.world.did.length, 1, lost);
  assert.match(JSON.stringify(answer(chat, "4")), /Refused.*said something else/, lost);
  const entries = chat.log();
  assert.strictEqual(entries.findLast(({ Said }) => Said)?.Said?.text, "I won't.", lost);
  // Every call has one answer.
  const done = entries.flatMap(({ Done }) => Done?.[0] ?? []);
  assert.deepStrictEqual(done, ["1", "2", "3", "4"], lost);
}

function says(script: ReadonlyArray<ModelReply>): (request: ModelRequest) => ModelReply {
  return ({ messages }) => script[replies(messages)] ?? {};
}

function answer(chat: Chat, id: string): unknown {
  return chat.log().find(({ Done }) => Done?.[0] === id)?.Done?.[1];
}

/** `run`, once for each place where its process can be lost. Gives the conversation where nothing happened. */
async function eachPlace(
  program: CompiledModule,
  run: (chat: Chat, lost?: string) => Promise<void>,
): Promise<Chat> {
  const calm = new Chat(program, nobody);
  await run(calm);
  const { places: count } = calm.world;
  for (let at = 0; at < count; at++) {
    const chat = new Chat(program, nobody);
    chat.world.left = at;
    // oxlint-disable-next-line no-await-in-loop -- one world after the other
    await run(chat, `lost at ${at}`);
    chat.world.stop();
  }
  return calm;
}

/**
 * Wherever the process of `run` is lost, the log has to come out as if nothing had happened, but for the answers of
 * `commands`, which may be `Interrupted`.
 */
async function everywhere(
  program: CompiledModule,
  run: (chat: Chat, lost?: string) => Promise<void>,
  commands: ReadonlyArray<string>,
): Promise<Chat> {
  const answersOf = (log: ReadonlyArray<Entry>) =>
    new Map(
      log.flatMap(({ Done }) => (Done === undefined ? [] : [[String(Done[0]), Done[1]] as const])),
    );
  const without = (log: ReadonlyArray<Entry>) => log.filter(({ Done }) => Done === undefined);
  const cut = new Set<string>();
  const first = new Chat(program, nobody);
  await run(first);
  const calmly = first.log();
  const answers = answersOf(calmly);
  const calm = await eachPlace(program, async (chat, lost) => {
    await run(chat, lost);
    const log = chat.log();
    const others = answersOf(log);
    assert.deepStrictEqual([...others.keys()].toSorted(), [...answers.keys()].toSorted(), lost);
    for (const [id, got] of others) {
      if (JSON.stringify(got) === JSON.stringify(INTERRUPTED)) cut.add(id);
      else assert.deepStrictEqual(got, answers.get(id), lost);
    }
    assert.deepStrictEqual(without(log), without(calmly), lost);
    // A command is never sent twice. Reading may be.
    const did = chat.world.did.filter((what) => !what.startsWith("read"));
    assert.strictEqual(did.length, new Set(did).size, lost);
  });
  assert.deepStrictEqual([...cut].toSorted(), commands);
  assert.isAbove(calm.world.places, 50);
  return calm;
}
