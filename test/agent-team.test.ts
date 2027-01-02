// Conversations that ask each other (`Others` in lib/agent/conversation.telos), with the program of test/support/team.

import { assert, describe, it } from "@effect/vitest";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { afterAll, afterEach, vi } from "vitest";
import type { ModelReply, ModelRequest } from "telos-js/agent";
import { CONVERSATION, conversationHost, type Entry } from "telos-js/agent/conversation";
import type { CompiledModule } from "telos-js/compiled";
import { actor } from "telos-js/worker/actors";
import { TELOS } from "../scripts/telos-command.ts";
import { World } from "./support/objects.ts";

const folder = mkdtempSync(join(tmpdir(), "telos-team-"));
afterAll(() => rmSync(folder, { recursive: true }));
for (const from of ["lib/actor", "lib/agent", "test/support/team"]) {
  cpSync(join(import.meta.dirname, "..", from), folder, { recursive: true });
}
execFileSync(TELOS, ["compile", "--js", "team.telos"], { cwd: folder });
const team: CompiledModule = await import(pathToFileURL(join(folder, "team.telos.js")).href);

const worlds: Array<World> = [];
afterEach(() => {
  for (const world of worlds.splice(0)) world.stop();
  vi.restoreAllMocks();
});

type Model = (request: ModelRequest) => ModelReply | Promise<ModelReply>;
const teamOf = (generate: Model, work = "chat_work"): World => {
  const world = new World((life) => ({
    Chat: actor(
      team,
      "chats.Receive",
      () =>
        conversationHost(async (request) => {
          await life.place();
          return generate(request);
        }),
      { work, bindings: CONVERSATION },
    ),
  }));
  worlds.push(world);
  return world;
};

const say = (world: World, name: string, id: string, text: string): Promise<unknown> =>
  world.ask(`Chat/${name}`, "Say", { id, text, later: false });

async function until(world: World, name: string, standing: string, lost = ""): Promise<void> {
  for (;;) {
    // oxlint-disable no-await-in-loop -- until it's there
    const now: object = await world.ask(`Chat/${name}`, "Standing", {});
    if (standing in now) return;
    const [failed] = world.failed(`Chat/${name}`);
    if (failed !== undefined) throw new Error(`${failed.job}: ${failed.reason}, lost ${lost}`);
    await sleep(2);
    // oxlint-enable no-await-in-loop
  }
}

const research = (id: string, helper: string, question: string) => ({
  id,
  tool: "Research",
  arguments: { helper, question },
});

/** What was said last to the agent, and what its tools have answered since. */
const asked = ({ messages }: ModelRequest): { text: string; answers: ReadonlyArray<unknown> } => {
  const last = messages.findLastIndex(({ role }) => role === "user");
  const heard = messages[last];
  return {
    text: heard !== undefined && "text" in heard ? heard.text : "",
    answers: messages
      .slice(last)
      .flatMap((m) => (m.role === "tool" && "answer" in m ? [m.answer] : [])),
  };
};

/** The lead asks one helper, who asks two others at the same time. */
const works: Model = (request) => {
  const { text, answers } = asked(request);
  const once = (calls: ModelReply["calls"], then: string): ModelReply =>
    answers.length === 0 ? { calls: calls ?? [] } : { text: then };
  switch (text) {
    case "Plan it":
      return once([research("1", "sam", "How far is it?")], `It's ${String(answers[0])}.`);
    case "How far is it?":
      return once(
        [research("1", "ada", "Which way?"), research("2", "kim", "How many miles?")],
        answers.join(", "),
      );
    case "Which way?":
      return { text: "by the coast" };
    default:
      return { text: "40 miles" };
  }
};

const NAMES = ["lead", "sam", "ada", "kim"];
const logs = (world: World): ReadonlyArray<ReadonlyArray<Entry>> =>
  NAMES.map((name) => world.log<Entry>(`Chat/${name}`));
const said = (world: World, name: string): string | undefined =>
  world.log<Entry>(`Chat/${name}`).findLast(({ Said }) => Said)?.Said?.text;

async function run(world: World, name: string, text: string, lost?: string): Promise<void> {
  await say(world, name, "m1", text);
  await until(world, name, "Resting", lost);
}

describe("agents that ask each other", () => {
  it("can ask others to answer", async () => {
    const world = teamOf(works);
    await run(world, "lead", "Plan it");
    assert.strictEqual(said(world, "lead"), "It's by the coast, 40 miles.");
    const heard = logs(world).map((log) => log.flatMap(({ Heard }) => Heard?.[1] ?? []));
    assert.deepStrictEqual(heard, [
      ["Plan it"],
      ["How far is it?"],
      ["Which way?"],
      ["How many miles?"],
    ]);
  });

  it("answer once each, wherever their process is lost", async () => {
    const calm = teamOf(works);
    await run(calm, "sam", "How far is it?");
    assert.strictEqual(said(calm, "sam"), "by the coast, 40 miles");
    assert.isAbove(calm.places, 30);
    for (let left = 1; left <= calm.places; left++) {
      const world = teamOf(works);
      world.left = left;
      // oxlint-disable-next-line no-await-in-loop -- one run after the other
      await run(world, "sam", "How far is it?", `at ${left}`);
      assert.deepStrictEqual(logs(world), logs(calm), `lost at ${left}`);
      world.stop();
    }
  }, 120_000);

  it("take one question at a time, and each answer goes to who asked", async () => {
    const world = teamOf(async (request) => {
      const { text, answers } = asked(request);
      if (text.startsWith("What")) {
        await sleep(20);
        return { text: `about ${text}` };
      }
      return answers.length === 0
        ? { calls: [research("1", "sam", `What of ${text}`)] }
        : { text: String(answers[0]) };
    });
    await Promise.all(["a", "b", "c"].map((name) => say(world, name, "m", name)));
    for (const name of ["a", "b", "c"]) {
      // oxlint-disable-next-line no-await-in-loop -- one after the other
      await until(world, name, "Resting");
      assert.strictEqual(said(world, name), `about What of ${name}`);
    }
  });

  /** What the clock says from now on, in minutes from what it really is. */
  const clock = (minutes: number): void => {
    vi.restoreAllMocks();
    const now = Date.now.bind(Date);
    vi.spyOn(Date, "now").mockImplementation(() => now() + minutes * 60_000);
  };

  /** The lead asks sam and says what it got. Sam's model needs `thinking`. */
  const waiting = (thinking: () => Promise<unknown>, work?: string): World =>
    teamOf(async (request) => {
      const { text, answers } = asked(request);
      if (text.startsWith("What")) {
        await thinking();
        return { text: `about ${text}` };
      }
      return answers.length === 0
        ? { calls: [research(text, "sam", `What of ${text}`)] }
        : { text: `It says: ${String(answers[0])}` };
    }, work);

  it("wait an hour at most, also if the process is lost in between, and go on without an answer", async () => {
    let answer = (): void => undefined;
    const there = new Promise<void>((resolve) => (answer = resolve));
    let asks = 0;
    const world = waiting(() => {
      asks++;
      return there;
    });
    const askedTimes = async (times: number) => {
      // oxlint-disable-next-line no-await-in-loop, no-unmodified-loop-condition -- until it's asked
      while (asks < times) await sleep(2);
    };
    await say(world, "lead", "m1", "it");
    await askedTimes(1);
    clock(59);
    world.lose();
    await askedTimes(2);
    await until(world, "lead", "Working");
    clock(61);
    world.lose();
    await until(world, "lead", "Resting");
    assert.strictEqual(
      said(world, "lead"),
      "It says: No answer: sam took longer than 60 minutes, and may still be working on it",
    );

    // The other one finishes. Its answer comes too late for that question, and the next one gets its own.
    await until(world, "sam", "Working");
    const before = world.log("Chat/lead");
    answer();
    await until(world, "sam", "Resting");
    assert.strictEqual(said(world, "sam"), "about What of it");
    await until(world, "lead", "Resting");
    assert.deepStrictEqual(world.log("Chat/lead"), before);
    await say(world, "lead", "m2", "that");
    await until(world, "lead", "Resting");
    assert.strictEqual(said(world, "lead"), "It says: about What of that");
  });

  it("wait as long as their program says for all of them", async () => {
    let asks = 0;
    const world = waiting(() => {
      asks++;
      return new Promise(() => undefined);
    }, "hasty_work");
    await say(world, "lead", "m1", "it");
    // oxlint-disable-next-line no-await-in-loop, no-unmodified-loop-condition -- until it's asked
    while (asks === 0) await sleep(2);
    clock(1);
    world.lose();
    // oxlint-disable-next-line no-await-in-loop, no-unmodified-loop-condition -- until it's asked again
    while (asks === 1) await sleep(2);
    await until(world, "lead", "Working");
    clock(3);
    world.lose();
    await until(world, "lead", "Resting");
    assert.strictEqual(
      said(world, "lead"),
      "It says: No answer: sam took longer than 2 minutes, and may still be working on it",
    );
  });

  it("wait as long as they say, wherever their process is lost", async () => {
    const quickly: Model = (request) => {
      const { text, answers } = asked(request);
      if (text !== "it") return new Promise(() => undefined);
      return answers.length === 0
        ? { calls: [{ ...research("1", "sam", "What?"), tool: "Quickly" }] }
        : { text: String(answers[0]) };
    };
    // What one question says counts, also where the program has a limit for all of them.
    const hasty = teamOf(quickly, "hasty_work");
    await run(hasty, "lead", "it");
    const calm = teamOf(quickly);
    const began = Date.now();
    await run(calm, "lead", "it");
    assert.isAtLeast(Date.now() - began, 1000);
    assert.strictEqual(
      said(calm, "lead"),
      "No answer: sam took longer than a second, and may still be working on it",
    );
    const expected = calm.log("Chat/lead");
    assert.deepStrictEqual(hasty.log("Chat/lead"), expected);
    assert.isAbove(calm.places, 15);
    // All at once, because each waits a second.
    const lost = async (left: number) => {
      const world = teamOf(quickly);
      world.left = left;
      await run(world, "lead", "it", `at ${left}`);
      assert.deepStrictEqual(world.log("Chat/lead"), expected, `lost at ${left}`);
    };
    await Promise.all(Array.from({ length: calm.places }, (_, place) => lost(place + 1)));
  }, 120_000);

  it("hear why there's no answer, and one that's stopped waits for none", async () => {
    let asks = 0;
    const world = teamOf((request) => {
      const { text, answers } = asked(request);
      if (text === "What of Break") throw new Error("no credit");
      if (text === "What of Wait") {
        asks++;
        return new Promise(() => undefined);
      }
      return answers.length === 0
        ? { calls: [research(text, "sam", `What of ${text}`)] }
        : { text: `It says: ${String(answers[0])}` };
    });
    await say(world, "lead", "m1", "Break");
    await until(world, "lead", "Resting");
    assert.strictEqual(said(world, "lead"), "It says: No answer: no credit");

    await say(world, "lead", "m2", "Wait");
    // oxlint-disable-next-line no-await-in-loop, no-unmodified-loop-condition -- until it's asked
    while (asks === 0) await sleep(2);
    await world.ask("Chat/lead", "Stop", { id: "s1" });
    await until(world, "lead", "Resting");
    assert.strictEqual(world.log<Entry>("Chat/lead").at(-1)?.Stopped, "s1");
    // The other one goes on with it until it's stopped too. What it says then reaches nobody.
    await until(world, "sam", "Working");
    await world.ask("Chat/sam", "Stop", { id: "s2" });
    await until(world, "sam", "Resting");
    await until(world, "lead", "Resting");
    assert.strictEqual(world.log<Entry>("Chat/lead").at(-1)?.Stopped, "s1");
  });
});
