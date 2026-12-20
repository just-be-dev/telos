import test from "node:test";
import assert from "node:assert/strict";
import { build, run, scripted } from "./host.mjs";
import {
  coding,
  research,
  team,
  specialists,
  calendar,
  agenda,
  withWorkspace,
  library,
} from "./environments.mjs";

const code = coding();
const prompt = "Inspect";
const done = { answer: "done" };
const read = { id: "r", name: "Read", args: { path: "file" } };
const command = { id: "cmd", name: "Execute", args: { command: "ls" } };
const write = { id: "w", name: "Write", args: { path: "file", content: "abc" } };
const observation = ({ messages }) => ({ answer: JSON.stringify(messages.at(-1).result) });

test("the derived catalog flattens includes and hides internal capabilities", async () => {
  assert.deepEqual(code.entry.entries[0].requires.slice().sort(), [
    "Approval",
    "Model@agent",
    "Process",
    "Workspace",
  ]);
  await run(code, {
    prompt,
    provider: scripted(({ tools }) => {
      assert.deepEqual(
        tools.map((s) => s.name),
        ["Execute", "Read", "Search", "Write"],
      );
      const write = tools.find((s) => s.name === "Write");
      assert.equal(write.arguments.tag, "SObject");
      assert.deepEqual(
        write.arguments.fields[0].map(([key]) => key),
        ["content", "path"],
      );
      assert.equal(write.answer.tag, "SNull");
      return done;
    }),
  });
});

const mathSource = `import agent.{agent, Parser}
import std/protocol.{Protocol}

effect Math = | Double(Int) -> Int | Positive(value: Int) -> Bool
impl local() for Math {
    Double(x) => x + x
    Positive(value) => value > 0
}
fn run_agent(prompt: String, turns: Int) {
    let parse: Parser<Math> = Protocol.request
    agent(prompt, turns, parse) given local()
}`;

test("a Telos-only tool with positional input needs no JS dispatcher", async () => {
  const math = build(mathSource);
  assert.deepEqual(math.entry.entries[0].requires, ["Model@agent"]);
  const provider = scripted({ id: "a", name: "Double", args: { arg0: 21 } }, observation);
  assert.deepEqual(await run(math, { prompt, provider }), { answer: "42" });
});

test("a wrong Telos answer fails at build time", () => {
  assert.throws(() => build(mathSource.replace("x + x", '"bad"')), /type-mismatch/);
});

test("real IO, unit, list, call IDs, prior messages, approved process and offline replay", async () => {
  const journal = [];
  await withWorkspace(
    async (cmd) => cmd === "ls",
    async (handlers) => {
      const provider = scripted(
        write,
        { id: "s", name: "Search", args: { query: "bc" } },
        read,
        command,
        ({ messages }) => {
          assert.deepEqual(messages, [
            { role: "user", content: prompt },
            { role: "assistant", ...write },
            { role: "tool", id: "w", name: "Write", result: null },
            { role: "assistant", id: "s", name: "Search", args: { query: "bc" } },
            { role: "tool", id: "s", name: "Search", result: ["file"] },
            { role: "assistant", ...read },
            { role: "tool", id: "r", name: "Read", result: "abc" },
            { role: "assistant", ...command },
            { role: "tool", id: "cmd", name: "Execute", result: "file" },
          ]);
          return done;
        },
      );
      assert.deepEqual(await run(code, { prompt, handlers, provider, journal }), done);
    },
  );
  const recorded = JSON.parse(JSON.stringify(journal));
  assert.deepEqual(await run(code, { prompt, replay: true, journal: recorded }), done);
  await assert.rejects(run(code, { prompt: "changed", replay: true, journal }), /diverged/);
  await assert.rejects(
    run(code, { prompt, replay: true, journal: journal.slice(0, -1) }),
    /diverged/,
  );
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
  const pending = run(code, { prompt, handlers, provider: scripted(command, observation) });
  assert.equal(await asked.promise, "ls");
  approval.resolve(false);
  assert.deepEqual(await pending, { answer: '"Permission denied"' });
});

test("even approved commands are restricted and paths cannot leave the directory", async () => {
  await withWorkspace(
    () => true,
    async (handlers) => {
      const provider = scripted(
        { ...command, args: { command: "ls; echo unexpected" } },
        observation,
      );
      assert.deepEqual(await run(code, { prompt, handlers, provider }), {
        answer: '"Command unavailable"',
      });
      await assert.rejects(
        run(code, {
          prompt,
          handlers,
          provider: scripted({ ...read, args: { path: "../secret" } }),
        }),
        /basename/,
      );
    },
  );
});

for (const [label, reply] of Object.entries({
  hidden: { ...read, name: "Run" },
  unknown: { ...read, name: "toString" },
  wrong: { ...read, args: { path: 2 } },
  extra: { ...read, args: { path: "file", other: null } },
  missing: { ...read, args: {} },
  mixed: { ...read, ...done },
  blank: { ...read, id: " " },
  badAnswer: { answer: 42 },
})) {
  test("reject " + label + " before dispatch", async () => {
    let calls = 0;
    const handlers = {
      Workspace: {
        Read() {
          calls++;
          return "oops";
        },
      },
    };
    await assert.rejects(
      run(code, { prompt, handlers, provider: scripted(reply) }),
      /Expected|Unknown tool|Invalid/,
    );
    assert.equal(calls, 0);
  });
}

test("duplicate IDs cannot cause repeated writes", async () => {
  let calls = 0;
  const handlers = {
    Workspace: {
      Write() {
        calls++;
        return null;
      },
    },
  };
  await assert.rejects(
    run(code, { prompt, handlers, provider: scripted(write, write) }),
    /duplicate/,
  );
  assert.equal(calls, 1);
});

test("host output type checked before next inference", async () => {
  const handlers = { Workspace: { Read: () => 77 } };
  await assert.rejects(
    run(code, { prompt, handlers, provider: scripted(read, done) }),
    /Expected string/,
  );
});

test("zero and exhausted budgets stop in Telos", async () => {
  assert.deepEqual(await run(code, { prompt, turns: 0 }), { error: "TurnLimit" });
  const handlers = { Workspace: { Read: () => "" } };
  assert.deepEqual(await run(code, { prompt, turns: 1, handlers, provider: scripted(read) }), {
    error: "TurnLimit",
  });
});

test("calendar round trips sum types and a nullary integer operation", async () => {
  const event = { Meeting: ["2027-01-12", "Demo"] };
  const provider = scripted(
    { id: "1", name: "Schedule", args: { event } },
    { id: "2", name: "Events", args: { date: event.Meeting[0] } },
    ({ messages }) => {
      assert.deepEqual(messages.at(-1).result, [event]);
      return { id: "3", name: "Count", args: {} };
    },
    observation,
  );
  assert.deepEqual(await run(calendar(), { prompt, provider, handlers: agenda() }), {
    answer: "1",
  });
});

test("invalid nested variant cannot reach calendar", async () => {
  const provider = scripted({ id: "1", name: "Schedule", args: { event: { Meeting: ["a", 1] } } });
  await assert.rejects(run(calendar(), { prompt, provider }), /expected string/);
});

test("nullary constructor and read-only specialist with isolated history", async () => {
  const fetch = { id: "1", name: "Fetch", args: { id: "missing" } };
  const expected = { answer: '{"Missing":null}' };
  assert.deepEqual(
    await run(research(), {
      prompt,
      provider: scripted(fetch, observation),
      handlers: library({}),
    }),
    expected,
  );
  const handlers = specialists({}, () =>
    scripted(({ messages, tools }) => {
      assert.deepEqual(messages, [{ role: "user", content: "child" }]);
      assert.deepEqual(tools.map((t) => t.name).sort(), ["Fetch", "Lookup"]);
      return fetch;
    }, observation),
  );
  const provider = scripted(
    { id: "1", name: "Review", args: { question: "child" } },
    ({ messages }) => ({ answer: messages.at(-1).result }),
  );
  assert.deepEqual(await run(team(), { prompt, handlers, provider }), expected);
});

test("an added tool appears in the catalog and dispatches without host changes", async () => {
  const provider = scripted(({ tools }) => {
    assert.deepEqual(
      tools.map((t) => t.name),
      ["Double", "Positive"],
    );
    return { id: "b", name: "Positive", args: { value: 2 } };
  }, observation);
  assert.deepEqual(await run(build(mathSource), { prompt, provider }), { answer: "true" });
});

test("a repeated ID across different tools cannot trigger approval", async () => {
  const handlers = {
    Workspace: { Read: () => "" },
    Approval: { Ask: () => assert.fail("unexpected approval") },
  };
  const provider = scripted(read, { ...command, id: read.id });
  await assert.rejects(run(code, { prompt, handlers, provider }), /duplicate/);
});

test("replay consumes exactly the journal and never calls a provider or tool", async () => {
  const journal = [];
  const handlers = { Workspace: { Read: () => "recorded" } };
  const result = await run(code, {
    prompt,
    handlers,
    provider: scripted(read, observation),
    journal,
  });
  const fail = () => assert.fail("unexpected IO during replay");
  const replay = {
    prompt,
    journal,
    replay: true,
    handlers: { Workspace: { Read: fail } },
    provider: fail,
  };
  assert.deepEqual(await run(code, replay), result);
  await assert.rejects(run(code, { ...replay, journal: [...journal, journal[0]] }), /Unused/);
});

test("unsafe integer arguments fail before dispatch", async () => {
  const provider = scripted({
    id: "bad",
    name: "Double",
    args: { arg0: Number.MAX_SAFE_INTEGER + 1 },
  });
  await assert.rejects(run(build(mathSource), { prompt, provider }), /safe integer/);
});

test("two protocols in one scope select their own catalogs and requests", async () => {
  const both = build(`import agent.{agent, Parser}
import std/protocol.{Protocol}

effect Numbers = | Count -> Int
effect Words = | Greet -> String
impl numbers() for Numbers { Count => 42 }
impl words() for Words { Greet => "hello" }

fn run_agent(prompt: String, turns: Int) {
    let count: Parser<Numbers> = Protocol.request
    let greet: Parser<Words> = Protocol.request
    let text = (agent(prompt, turns, greet) given words())!
    agent(text, turns, count) given numbers()
}`);
  const call = (name) => ({ tools }) => {
    assert.deepEqual(tools.map((tool) => tool.name), [name]);
    return { id: "1", name, args: {} };
  };
  const provider = scripted(call("Greet"), observation, call("Count"), observation);
  assert.deepEqual(await run(both, { prompt, provider }), { answer: "42" });
});
