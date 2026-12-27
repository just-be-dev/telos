// lib/agent: its own tests, which are written in Telos, on the Wasm module, and its host,
// "telos-js/agent".

import { assert, describe, it } from "@effect/vitest";
import { readFileSync } from "node:fs";
import { afterAll } from "vitest";
import { agentModules, MODEL, modelHost, type ModelReply, type ModelRequest } from "telos-js/agent";
import { durable, DurableRun, MemoryStore } from "telos-js/journal";
import {
  formatValue,
  memoryModules,
  ok,
  Tuple,
  UNIT,
  type Program,
  type Value,
} from "telos-js/wasm";
import { loadTelosWasm } from "telos-js/wasm/node";

const telos = await loadTelosWasm();
const programs: Array<Program> = [];
afterAll(() => programs.forEach((p) => p.dispose()));
const load = (main: string): Program => {
  const program = telos.loadModulesSync("main", memoryModules({ main, ...agentModules }));
  programs.push(program);
  return program;
};

/** The cases of lib/agent/agent_test.telos. */
const SUITE = readFileSync(new URL("../lib/agent/agent_test.telos", import.meta.url), "utf8");

const program = load(`
import agent
import std/protocol {Protocol}

type Scale = Celsius | Fahrenheit
type Place = City(String) | At(Float, Float)
error Unknown(name: String)

effect Weather =
    | Forecast(place: Place, days: Int, unit: Scale?) -> Result<List<Float>, Unknown>
    | Alarm(above: Float) -> ()

pub fn ask(question: String) {
    let settings = { instructions: "You know the weather.", turns: 4 }
    agent.ask(settings, Protocol<Weather>.request, question)
}
`);

/** Gives `replies` in turn, and keeps the requests. */
const script = (replies: ReadonlyArray<ModelReply>) => {
  const requests: Array<ModelRequest> = [];
  const generate = (request: ModelRequest): ModelReply => {
    requests.push(request);
    return replies[requests.length - 1] ?? assert.fail("asked too often");
  };
  return { requests, ...modelHost(generate) };
};

describe("lib/agent", () => {
  it("passes its own tests", () => {
    assert.strictEqual(
      formatValue(load(SUITE).call("main")),
      'Ok("14 passed, 0 failed, 0 skipped, 14 total")',
    );
  });

  it("needs a model and the tools, and nothing else", () => {
    assert.deepStrictEqual(program.signature("ask").requirements, [MODEL, "Weather"]);
  });
});

describe("telos-js/agent", () => {
  const asked: Array<string> = [];
  const Weather = {
    Forecast: (...args: ReadonlyArray<Value>) => {
      asked.push(args.map((a) => formatValue(a)).join(" "));
      return ok([20.5, 21]);
    },
    Alarm: (above: unknown) => {
      asked.push(`${typeof above} ${String(above)}`);
      return UNIT;
    },
  };

  it("gives the model plain JSON and takes plain JSON from it", async () => {
    asked.length = 0;
    const { requests, ...model } = script([
      {
        text: "Looking.",
        calls: [
          {
            id: "1",
            tool: "Forecast",
            arguments: { place: { At: [40, -73.5] }, days: 2, unit: [{ Celsius: null }] },
          },
          { id: "2", tool: "Alarm", arguments: { above: 30 } },
          { id: "3", tool: "Forecast", arguments: { place: "Rome" } },
        ],
      },
      { text: "Warm." },
    ]);
    const answer = await program.run("ask", ["How is it?"], { ...model, Weather });
    assert.strictEqual(formatValue(answer), 'Ok("Warm.")');
    // JavaScript writes 40.0 as 40.
    assert.deepStrictEqual(asked, ["At(40.0, -73.5) 2 Some(Celsius)", "number 30"]);
    assert.deepStrictEqual(requests[0]?.messages, [{ role: "user", text: "How is it?" }]);
    assert.strictEqual(requests[1]?.instructions, "You know the weather.");
    assert.deepStrictEqual(requests[1]?.messages.slice(1), [
      {
        role: "assistant",
        text: "Looking.",
        calls: [
          {
            id: "1",
            tool: "Forecast",
            arguments: { place: { At: [40, -73.5] }, days: 2, unit: [{ Celsius: null }] },
          },
          { id: "2", tool: "Alarm", arguments: { above: 30 } },
          { id: "3", tool: "Forecast", arguments: { place: "Rome" } },
        ],
      },
      { role: "tool", id: "1", answer: { Ok: [20.5, 21] } },
      { role: "tool", id: "2", answer: null },
      { role: "tool", id: "3", refused: "missing field days" },
    ]);
  });

  it("takes a whole number for a Float however deep it is", async () => {
    const shop = load(`
import agent
import std/protocol {Protocol}

type Basket = Price(Float) | Inside(List<Basket>)
effect Shop = Order(basket: Basket) -> ()

pub fn ask(question: String) {
    agent.ask({ instructions: "You shop.", turns: 2 }, Protocol<Shop>.request, question)
}
`);
    // Deeper than the tool's schema goes, and past 2^53.
    let basket: unknown = { Inside: [{ Price: 20 }, { Price: 1e20 }] };
    for (let i = 0; i < 9; i++) basket = { Inside: [basket] };
    const calls = [{ id: "1", tool: "Order", arguments: { basket } }];
    const { requests: _, ...model } = script([{ calls }, { text: "Done." }]);
    const orders: Array<string> = [];
    const Order = (ordered: Value) => {
      orders.push(formatValue(ordered));
      return UNIT;
    };
    await shop.run("ask", ["Buy"], { ...model, Shop: { Order } });
    const [order = ""] = orders;
    assert.include(order, "Inside([Price(20.0), Price(1e20)])");
  });

  it("describes the tools as JSON Schema", async () => {
    const { requests, ...model } = script([{ text: "Hi." }]);
    await program.run("ask", ["Hello"], { ...model, Weather });
    const one = (name: string, schema: unknown) => ({
      type: "object",
      properties: { [name]: schema },
      required: [name],
      additionalProperties: false,
    });
    const number = { type: "number" };
    const [alarm, forecast] = requests[0]?.tools ?? [];
    assert.deepStrictEqual(alarm, {
      name: "Alarm",
      arguments: one("above", number),
      answer: { type: "null" },
    });
    assert.deepStrictEqual(forecast?.arguments, {
      type: "object",
      properties: {
        days: { type: "integer" },
        place: {
          anyOf: [
            one("At", { type: "array", prefixItems: [number, number], minItems: 2, maxItems: 2 }),
            one("City", { type: "string" }),
          ],
        },
        unit: {
          type: "array",
          items: { anyOf: [one("Celsius", { type: "null" }), one("Fahrenheit", { type: "null" })] },
          maxItems: 1,
        },
      },
      required: ["days", "place", "unit"],
      additionalProperties: false,
    });
  });

  it("refuses a rounded integer however deep it is", async () => {
    const shop = load(`
import agent
import std/protocol {Protocol}

type Tree = Leaf(Int) | Weight(Float) | Branch(List<Tree>)
effect Shop = Order(tree: Tree) -> ()

pub fn ask(question: String) {
    agent.ask({ instructions: "You shop.", turns: 2 }, Protocol<Shop>.request, question)
}
`);
    // Deeper than the tool's schema goes.
    const deep = (id: string, leaf: unknown) => {
      let tree = leaf;
      for (let i = 0; i < 9; i++) tree = { Branch: [tree] };
      return { id, tool: "Order", arguments: { tree } };
    };
    const { requests, ...model } = script([
      {
        calls: [
          // What JavaScript makes of 9007199254740993.
          deep("1", { Leaf: 2 ** 53 }),
          deep("2", { Leaf: 2 ** 53 - 1 }),
          deep("3", { Weight: 1e20 }),
        ],
      },
      { text: "Done." },
    ]);
    const orders: Array<string> = [];
    const Order = (tree: Value) => {
      orders.push(formatValue(tree));
      return UNIT;
    };
    await shop.run("ask", ["Buy"], { ...model, Shop: { Order } });
    const inside = (leaf: string) => "Branch([".repeat(9) + leaf + "])".repeat(9);
    assert.deepStrictEqual(orders, [inside("Leaf(9007199254740991)"), inside("Weight(1e20)")]);
    assert.deepStrictEqual(requests[1]?.messages.slice(2), [
      { role: "tool", id: "1", refused: "expected integer" },
      { role: "tool", id: "2", answer: null },
      { role: "tool", id: "3", answer: null },
    ]);
  });

  it.each<readonly [string, () => ModelReply, string]>([
    [
      "fails",
      () => {
        throw new Error("HTTP 529");
      },
      "HTTP 529",
    ],
    [
      "gives a call without an id",
      () => ({ calls: [{ id: " ", tool: "Alarm", arguments: {} }] }),
      "A call of the model needs an id and a tool",
    ],
    // What came back from the network can be anything.
    [
      "gives a call without a tool",
      () => JSON.parse('{"calls": [{"id": "r"}]}'),
      "A call of the model needs an id and a tool",
    ],
    [
      "gives something else",
      () => JSON.parse('{"text": 42}'),
      "The model's reply needs a text or a list of calls",
    ],
  ])("tells the program when the model %s", async (_, generate, reason) => {
    const answer = await program.run("ask", ["Hello"], { ...modelHost(generate), Weather });
    assert.strictEqual(formatValue(answer), `Err(Unanswered(${JSON.stringify(reason)}))`);
  });

  it("tells the model the exact integer that a tool answers", async () => {
    const orders = load(`
import agent
import std/protocol {Protocol}

effect Orders = Last -> List<(Int, Float)>

pub fn ask(question: String) {
    agent.ask({ instructions: "You sell.", turns: 2 }, Protocol<Orders>.request, question)
}
`);
    const { requests, ...model } = script([
      { calls: [{ id: "1", tool: "Last", arguments: {} }] },
      { text: "Done." },
    ]);
    const Last = () => [new Tuple([2n ** 53n + 1n, 1e20]), new Tuple([2n ** 53n - 1n, 0.5])];
    await orders.run("ask", ["Which?"], { ...model, Orders: { Last } });
    const told = requests[1]?.messages[2];
    const answer = told?.role === "tool" && "answer" in told ? told.answer : assert.fail("none");
    assert.strictEqual(
      JSON.stringify(answer),
      "[[9007199254740993,100000000000000000000],[9007199254740991,0.5]]",
    );
    // Other numbers stay numbers.
    assert.deepNestedInclude({ answer }, { "answer[0][1]": 1e20, "answer[1][0]": 2 ** 53 - 1 });
  });

  it("goes on after losing its worker at any step, and calls no tool twice", async () => {
    const replies: ReadonlyArray<ModelReply> = [
      { calls: [{ id: "1", tool: "Alarm", arguments: { above: 1.5 } }] },
      { calls: [{ id: "2", tool: "Alarm", arguments: { above: 2.5 } }] },
      { text: "Both set." },
    ];
    const bindings = {
      [MODEL]: { version: "v1", class: "observation" },
      Weather: { version: "v1", class: "command" },
    } as const;
    const app = durable(program, { source: "0".repeat(64) });
    const store = new MemoryStore();
    let run = await DurableRun.start(app, store, {
      run: "alarms",
      entry: "ask",
      args: ["Set two"],
      bindings,
    });
    const seen: Array<string> = [];
    while (run.status.status === "waiting") {
      const { operation } = run.status;
      seen.push(operation.op);
      const model = modelHost((r) => replies[(r.messages.length - 1) / 2] ?? {});
      const answer =
        operation.effect === MODEL
          ? // oxlint-disable-next-line no-await-in-loop -- one step after the other
            await generated(model, operation.args)
          : UNIT;
      // oxlint-disable-next-line no-await-in-loop
      await run.answer(operation.correlation, answer);
      // oxlint-disable-next-line no-await-in-loop
      await run.release();
      // Another worker takes over.
      // oxlint-disable-next-line no-await-in-loop
      run = await DurableRun.recover(app, store, { bindings });
    }
    assert.deepStrictEqual(seen, ["Generate", "Alarm", "Generate", "Alarm", "Generate"]);
    assert.deepStrictEqual(run.status, {
      status: "finished",
      outcome: "done",
      value: ok("Both set."),
    });
  });
});

const generated = (host: ReturnType<typeof modelHost>, args: ReadonlyArray<Value>) => {
  const generate = host[MODEL]?.["Generate"];
  return typeof generate === "function" ? generate(...args) : assert.fail("no Generate");
};
