import test from "node:test";
import assert from "node:assert/strict";
import { MemoryStore } from "../../src/journal/index.ts";
import { UNIT } from "../../src/wasm/index.ts";
import {
  agenda,
  calendar,
  coding,
  library,
  research,
  team,
  withWorkspace,
} from "./environments.mjs";
import { build, replay, run, scripted } from "./host.mjs";

const code = coding();
const prompt = "Inspect";
const done = { text: "done" };
const use = (id, tool, args = {}) => ({ calls: [{ id, tool, arguments: args }] });
const read = use("r", "Read", { path: "file" });
const command = use("cmd", "Execute", { command: "ls" });
const write = use("w", "Write", { path: "file", content: "abc" });
const last = ({ messages }) => messages.at(-1);
const observation = (request) => ({ text: JSON.stringify(last(request).answer) });
const names = ({ tools }) => tools.map((tool) => tool.name);
const requirements = (agent) => agent.program.signature("run_agent").requirements;

test("the derived catalog flattens includes and hides internal capabilities", async () => {
  assert.deepEqual([...requirements(code)].sort(), [
    "Approval",
    "Model@agent",
    "Process",
    "Workspace",
  ]);
  await run(code, {
    prompt,
    model: scripted((request) => {
      assert.deepEqual(names(request), ["Execute", "Read", "Search", "Write"]);
      const tool = request.tools.find((t) => t.name === "Write");
      assert.deepEqual(tool.arguments.required, ["content", "path"]);
      assert.deepEqual(tool.answer, { type: "null" });
      return done;
    }),
  });
});

const mathSource = `import agent
import std/protocol.{Protocol}

effect Math = Double(Int) -> Int | Positive(value: Int) -> Bool
impl Local for Math {
    Double(x) => x + x
    Positive(value) => value > 0
}
fn run_agent(prompt: String, turns: Int) {
    agent.ask({ instructions: "", turns: turns }, Protocol<Math>.request, prompt) given Local
}`;

test("a Telos-only tool with positional input needs no JS dispatcher", async () => {
  const math = build({ main: mathSource });
  assert.deepEqual(requirements(math), ["Model@agent"]);
  const model = scripted(use("a", "Double", { arg0: 21 }), observation);
  assert.deepEqual(await run(math, { prompt, model }), { answer: "42" });
});

test("a wrong Telos answer fails at build time", () => {
  assert.throws(
    () => build({ main: mathSource.replace("x + x", '"bad"') }),
    /expected Int, found String/,
  );
});

test("real IO, unit, list, call IDs, prior messages, approved process and offline replay", async () => {
  const store = new MemoryStore();
  await withWorkspace(
    async (cmd) => cmd === "ls",
    async (handlers) => {
      const search = use("s", "Search", { query: "bc" });
      const model = scripted(write, search, read, command, ({ messages }) => {
        const said = ({ calls }) => ({ role: "assistant", text: "", calls });
        assert.deepEqual(messages, [
          { role: "user", text: prompt },
          said(write),
          { role: "tool", id: "w", answer: null },
          said(search),
          { role: "tool", id: "s", answer: ["file"] },
          said(read),
          { role: "tool", id: "r", answer: "abc" },
          said(command),
          { role: "tool", id: "cmd", answer: "file" },
        ]);
        return done;
      });
      assert.deepEqual(await run(code, { prompt, handlers, model, store }), { answer: "done" });
    },
  );
  assert.deepEqual(await replay(code, store), { answer: "done" });
  await assert.rejects(replay(research(), store), /program source/);
  await assert.rejects(replay(code, new MemoryStore([])), /no header/);
});

test("approval suspends and denial never invokes Process", async () => {
  const approval = Promise.withResolvers();
  const asked = Promise.withResolvers();
  const handlers = {
    Approval: {
      Ask(cmd) {
        asked.resolve(cmd);
        return approval.promise;
      },
    },
  };
  const pending = run(code, { prompt, handlers, model: scripted(command, observation) });
  assert.equal(await asked.promise, "ls");
  approval.resolve(false);
  assert.deepEqual(await pending, { answer: '"Permission denied"' });
});

test("even approved commands are restricted and paths cannot leave the directory", async () => {
  await withWorkspace(
    () => true,
    async (handlers) => {
      const more = use("cmd", "Execute", { command: "ls; echo unexpected" });
      assert.deepEqual(await run(code, { prompt, handlers, model: scripted(more, observation) }), {
        answer: '"Command unavailable"',
      });
      const outside = use("r", "Read", { path: "../secret" });
      await assert.rejects(run(code, { prompt, handlers, model: scripted(outside) }), /basename/);
    },
  );
});

/** The handlers of a workspace that must not be touched. */
const untouched = () => {
  const calls = [];
  const note = (name) => () => {
    calls.push(name);
    return "oops";
  };
  return { calls, handlers: { Workspace: { Read: note("Read"), Write: note("Write") } } };
};

for (const [label, call, reason] of [
  ["hidden", use("r", "Run", { path: "file" }), "unknown operation Run"],
  ["unknown", use("r", "toString", { path: "file" }), "unknown operation toString"],
  ["wrong", use("r", "Read", { path: 2 }), "expected string"],
  ["extra", use("r", "Read", { path: "file", other: null }), "unexpected field"],
  ["missing", use("r", "Read"), "missing field path"],
]) {
  test(`refuse ${label} before dispatch, and tell the model why`, async () => {
    const { calls, handlers } = untouched();
    const model = scripted(call, (request) => {
      assert.deepEqual(last(request), { role: "tool", id: "r", refused: reason });
      return done;
    });
    assert.deepEqual(await run(code, { prompt, handlers, model }), { answer: "done" });
    assert.deepEqual(calls, []);
  });
}

for (const [label, reply] of [
  ["a blank call ID", use(" ", "Read", { path: "file" })],
  ["a call without a tool", { calls: [{ id: "r" }] }],
  ["a text that is none", { text: 42 }],
]) {
  test(`end at ${label} before dispatch`, async () => {
    const { calls, handlers } = untouched();
    const { error } = await run(code, { prompt, handlers, model: scripted(reply) });
    assert.match(error, /model/i);
    assert.deepEqual(calls, []);
  });
}

test("duplicate IDs cannot cause repeated writes", async () => {
  let calls = 0;
  const handlers = {
    Workspace: {
      Write() {
        calls++;
        return UNIT;
      },
    },
  };
  assert.deepEqual(await run(code, { prompt, handlers, model: scripted(write, write) }), {
    error: "call id w is used twice",
  });
  assert.equal(calls, 1);
});

test("host output type checked before next inference", async () => {
  const handlers = { Workspace: { Read: () => 77 } };
  await assert.rejects(
    run(code, { prompt, handlers, model: scripted(read, done) }),
    /expected string/i,
  );
});

test("zero and exhausted budgets stop in Telos", async () => {
  const none = await run(code, { prompt, turns: 0 });
  assert.deepEqual(none, { error: "no answer after 0 turns" });
  const handlers = { Workspace: { Read: () => "" } };
  assert.deepEqual(await run(code, { prompt, turns: 1, handlers, model: scripted(read) }), {
    error: "no answer after 1 turns",
  });
});

test("calendar round trips sum types and a nullary integer operation", async () => {
  const event = { Meeting: ["2027-01-12", "Demo"] };
  const model = scripted(
    use("1", "Schedule", { event }),
    use("2", "Events", { date: event.Meeting[0] }),
    (request) => {
      assert.deepEqual(last(request).answer, [event]);
      return use("3", "Count");
    },
    observation,
  );
  assert.deepEqual(await run(calendar(), { prompt, model, handlers: agenda() }), { answer: "1" });
});

test("invalid nested variant cannot reach calendar", async () => {
  const model = scripted(use("1", "Schedule", { event: { Meeting: ["a", 1] } }), (request) => ({
    text: last(request).refused,
  }));
  assert.deepEqual(await run(calendar(), { prompt, model }), { answer: "expected string" });
});

test("nullary constructor and read-only specialist with isolated history", async () => {
  const fetch = use("1", "Fetch", { id: "missing" });
  const expected = { answer: '{"Missing":null}' };
  assert.deepEqual(
    await run(research(), {
      prompt,
      model: scripted(fetch, observation),
      handlers: library({}),
    }),
    expected,
  );
  const specialist = scripted((request) => {
    assert.deepEqual(request.messages, [{ role: "user", text: "Check this: child" }]);
    assert.deepEqual(names(request), ["Fetch", "Lookup"]);
    return fetch;
  }, observation);
  const lead = scripted(use("1", "Review", { question: "child" }), (request) => ({
    text: last(request).answer,
  }));
  const store = new MemoryStore();
  const crew = team();
  const model = (request) =>
    (request.instructions === "You lead a team." ? lead : specialist)(request);
  const handlers = library({}, "research");
  assert.deepEqual(await run(crew, { prompt, handlers, model, store }), expected);
  // The specialist's steps are in the same journal.
  assert.deepEqual(await replay(crew, store), expected);
});

test("an added tool appears in the catalog and dispatches without host changes", async () => {
  const model = scripted((request) => {
    assert.deepEqual(names(request), ["Double", "Positive"]);
    return use("b", "Positive", { value: 2 });
  }, observation);
  assert.deepEqual(await run(build({ main: mathSource }), { prompt, model }), { answer: "true" });
});

test("a repeated ID across different tools cannot trigger approval", async () => {
  const handlers = {
    Workspace: { Read: () => "" },
    Approval: { Ask: () => assert.fail("unexpected approval") },
  };
  const model = scripted(read, use("r", "Execute", { command: "ls" }));
  const { error } = await run(code, { prompt, handlers, model });
  assert.equal(error, "call id r is used twice");
});

test("a run that lost its process goes on, and does nothing twice", async () => {
  const records = new MemoryStore();
  const lost = new AbortController();
  const handlers = {
    Workspace: {
      Read() {
        lost.abort(Error("gone"));
        return "recorded";
      },
    },
  };
  // It stops before the answer of Read is stored.
  await assert.rejects(
    run(code, { prompt, handlers, model: scripted(read), store: records, signal: lost.signal }),
    /gone/,
  );
  let reads = 0;
  const again = {
    Workspace: {
      Read() {
        reads++;
        return "recorded";
      },
    },
  };
  // The model's first reply is in the journal. Only Read is asked again, and then the model.
  const model = scripted(observation);
  assert.deepEqual(await run(code, { handlers: again, model, store: records }), {
    answer: '"recorded"',
  });
  assert.equal(reads, 1);
  const fail = () => assert.fail("unexpected IO after the end");
  const finished = { handlers: { Workspace: { Read: fail } }, model: fail, store: records };
  assert.deepEqual(await run(code, finished), { answer: '"recorded"' });
});

test("unsafe integer arguments fail before dispatch", async () => {
  // What JSON.parse makes of 9007199254740993 is another number already.
  const arg0 = Number.MAX_SAFE_INTEGER + 1;
  const model = scripted(use("bad", "Double", { arg0 }));
  assert.deepEqual(await run(build({ main: mathSource }), { prompt, model }), {
    error: "9007199254740992 is not a safe integer",
  });
});

test("two protocols in one scope select their own catalogs and requests", async () => {
  const both = build({
    main: `import agent
import std/protocol.{Protocol}

effect Numbers = Count -> Int
effect Words = Greet -> String
impl FixedNumbers for Numbers { Count => 42 }
impl FixedWords for Words { Greet => "hello" }

fn run_agent(prompt: String, turns: Int) {
    let settings = { instructions: "", turns: turns }
    let text = (agent.ask(settings, Protocol<Words>.request, prompt) given FixedWords)!
    agent.ask(settings, Protocol<Numbers>.request, text) given FixedNumbers
}`,
  });
  const call = (name) => (request) => {
    assert.deepEqual(names(request), [name]);
    return use("1", name);
  };
  const model = scripted(call("Greet"), observation, call("Count"), observation);
  assert.deepEqual(await run(both, { prompt, model }), { answer: "42" });
});
