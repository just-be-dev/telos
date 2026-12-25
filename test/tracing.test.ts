// Tracing a run from the host (docs/tracing.md) on the real Wasm module: the spans a
// plain `Tracer` gets, and those the Effect API makes with the app's own tracer.

import { assert, describe, it } from "@effect/vitest";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import * as EffectTracer from "effect/Tracer";
import * as Telos from "telos-js/wasm/effect";
import {
  TelosWasm,
  TelosWasmError,
  UNIT,
  formatValue,
  type TracedSpan,
  type Tracer,
} from "telos-js/wasm";
import { readWasm } from "telos-js/wasm/node";

const SOURCE = `
error Closed(shop: String)

effect Prices =
    | Of(item: String) -> Result<Int, Closed>

effect Store =
    | Read(key: String) -> Int
    | Log(text: String) -> Unit

impl Cached for Prices {
    Of(item) => {
        let price = Store.Read(item)
        price < 0 ? { Closed(item) } ?? { price }
    }
}

fn total() -> Result<Int, Closed> requires { Prices, Store } {
    let tea = Prices.Of("tea")!
    let milk = Prices.Of("milk")!
    tea + milk
}

fn main() -> Result<Int, Closed> requires Store { total() given Cached }

fn both() requires Store {
    Task.scope(fn {
        let a = Task.Fork(fn { Store.Log("a") })
        Store.Log("b")
        a.Join
    })!
}

effect Counter =
    | Next -> Int

impl From(start: Int) for Counter {
    mut n = start
    Next => {
        n = n + 1
        n
    }
}

fn next_two() -> Int { (fn { Counter.Next + Counter.Next }()) given From(10) }
`;

const bytes = readWasm(process.env["TELOS_WASM"]);
const loaded = async () => (await TelosWasm.instantiate(bytes)).load(SOURCE);

/** A tracer that writes the tree down: each span under its parent, with its end. */
interface Line {
  readonly text: string;
  readonly children: Array<Line>;
  end?: string;
}
const written = (options: { values?: boolean; skip?: ReadonlyArray<string> } = {}) => {
  const roots: Array<Line> = [];
  const tracer: Tracer<Line> = {
    ...options,
    start(span: TracedSpan, parent) {
      const by = span.kind === "operation" ? ` by ${span.by}` : "";
      const args =
        span.kind === "operation" && span.args !== undefined
          ? `(${span.args.map(formatValue).join(", ")})`
          : "";
      const line: Line = { text: `${span.name}${args}${by}`, children: [] };
      (parent?.children ?? roots).push(line);
      return line;
    },
    end(line, { outcome, error, value }) {
      assert.isUndefined(line.end, "a span ends once");
      line.end = [outcome, error, value === undefined ? undefined : formatValue(value)]
        .filter((x) => x !== undefined)
        .join(" ");
    },
  };
  const show = (lines: ReadonlyArray<Line>, indent = ""): Array<string> =>
    lines.flatMap((l) => [
      `${indent}${l.text}: ${l.end ?? "open"}`,
      ...show(l.children, `${indent}  `),
    ]);
  return { tracer, tree: () => show(roots) };
};

const prices = (milk: bigint) => ({
  Store: { Read: async (key: unknown) => (key === "tea" ? 3n : milk), Log: () => UNIT },
});

describe("a plain tracer", () => {
  it("gets every operation of the program, whoever handles it", async () => {
    const { tracer, tree } = written();
    const program = (await loaded()).traceWith(tracer);
    assert.strictEqual(formatValue(await program.run("main", [], prices(2n))), "Ok(5)");
    assert.deepStrictEqual(tree(), [
      "main: ok",
      "  Prices.Of by impl Cached: ok",
      "    Store.Read by host: ok",
      "  Prices.Of by impl Cached: ok",
      "    Store.Read by host: ok",
    ]);
  });

  it("gets errors by name, and values only on request", async () => {
    const program = await loaded();
    const names = written();
    await program.traceWith(names.tracer).run("main", [], prices(-1n));
    assert.deepStrictEqual(names.tree(), [
      "main: error Closed",
      "  Prices.Of by impl Cached: ok",
      "    Store.Read by host: ok",
      "  Prices.Of by impl Cached: error Closed",
      "    Store.Read by host: ok",
    ]);
    const values = written({ values: true, skip: ["Store"] });
    await program.traceWith(values.tracer).run("main", [], prices(-1n));
    assert.deepStrictEqual(values.tree(), [
      "main: error Closed",
      '  Prices.Of("tea") by impl Cached: ok Ok(3)',
      '  Prices.Of("milk") by impl Cached: error Closed Closed("milk")',
    ]);
  });

  it("gets tasks, and a call without a host", async () => {
    const program = await loaded();
    const tasks = written();
    await program.traceWith(tasks.tracer).run("both", [], prices(0n));
    assert.deepStrictEqual(tasks.tree(), [
      "both: ok",
      "  task 0.0: ok",
      "    Store.Log by host: ok",
      "  Store.Log by host: ok",
    ]);
    const call = written();
    assert.strictEqual(program.traceWith(call.tracer).call("next_two"), 23n);
    assert.deepStrictEqual(call.tree(), [
      "next_two: ok",
      "  Counter.Next by impl From: ok",
      "  Counter.Next by impl From: ok",
    ]);
    assert.throws(() => program.call("both"), /requires host capabilities/);
    program.traceWith(undefined);
    assert.strictEqual(program.call("next_two"), 23n);
    assert.strictEqual(call.tree().length, 3);
  });

  it("ends every span when a handler fails, and when the run is given up", async () => {
    const { tracer, tree } = written();
    const program = (await loaded()).traceWith(tracer);
    const failed = program.run("main", [], {
      Store: { Read: () => Promise.reject(new Error("x")) },
    });
    assert.strictEqual(await failed.catch((e: Error) => e.message), "x");
    const execution = program.open("main", [], { capabilities: ["Store"] });
    execution.run();
    execution.abandon();
    assert.deepStrictEqual(tree(), [
      "main: cancelled",
      "  Prices.Of by impl Cached: cancelled",
      "    Store.Read by host: cancelled",
      "main: abandoned",
      "  Prices.Of by impl Cached: abandoned",
      "    Store.Read by host: abandoned",
    ]);
  });

  it("names the defect of an operation that ends the run", async () => {
    const { tracer, tree } = written();
    const program = (await TelosWasm.instantiate(bytes)).load(`
effect Bank = Share(pot: Int, people: Int) -> Int
impl Even for Bank {
    Share(pot, people) => pot / people
}
fn main() -> Int { Bank.Share(12, 0) given Even }
`);
    assert.throws(() => program.traceWith(tracer).call("main"), TelosWasmError);
    assert.deepStrictEqual(tree(), [
      "main: defect division-by-zero",
      "  Bank.Share by impl Even: defect division-by-zero",
    ]);
  });

  it("runs a request's handler within its span", async () => {
    const seen: Array<string> = [];
    let current = "none";
    const tracer: Tracer<string> = {
      start: (span) => span.name,
      end: () => undefined,
      within(span, handler) {
        const before = current;
        current = span;
        try {
          return handler();
        } finally {
          current = before;
        }
      },
    };
    const program = (await loaded()).traceWith(tracer);
    await program.run("main", [], { Store: { Read: () => (seen.push(current), 1n) } });
    assert.deepStrictEqual(seen, ["Store.Read", "Store.Read"]);
  });
});

/** An app's tracer that keeps its spans. */
const recording = () => {
  const spans: Array<EffectTracer.NativeSpan> = [];
  const tracer = EffectTracer.make({
    span(options) {
      const span = new EffectTracer.NativeSpan(options);
      spans.push(span);
      return span;
    },
  });
  const depth = (span: EffectTracer.AnySpan): number =>
    span._tag === "Span" && Option.isSome(span.parent) ? 1 + depth(span.parent.value) : 0;
  const ended = (span: EffectTracer.NativeSpan): string => {
    if (span.status._tag === "Started") return "open";
    if (Exit.isSuccess(span.status.exit)) return "ok";
    return Exit.hasInterrupts(span.status.exit) ? "interrupted" : "failed";
  };
  const tree = () => spans.map((s) => `${"  ".repeat(depth(s))}${s.name}: ${ended(s)}`);
  return { spans, tracer, tree };
};

const store = (milk: bigint) => ({
  Store: {
    Read: (key: unknown) =>
      Effect.succeed(key === "tea" ? 3n : milk).pipe(Effect.withSpan("db.query")),
    Log: () => Effect.succeed(UNIT),
  },
});

const run = <E>(entry: string, handlers: Telos.Handlers<E, never>) =>
  Effect.gen(function* () {
    const program = yield* Telos.load(SOURCE);
    return yield* Telos.run(program, entry, [], handlers);
  }).pipe(Effect.scoped, Effect.provide(Telos.layer(bytes)));

describe("an app's Effect tracer", () => {
  it.effect("gets Telos operations as ordinary spans under the caller's", () =>
    Effect.gen(function* () {
      const { spans, tracer, tree } = recording();
      const value = yield* run("main", store(2n)).pipe(
        Effect.withSpan("request"),
        Effect.withTracer(tracer),
      );
      assert.strictEqual(formatValue(value), "Ok(5)");
      assert.deepStrictEqual(tree(), [
        "request: ok",
        "  main: ok",
        "    Prices.Of: ok",
        "      Store.Read: ok",
        "        db.query: ok",
        "    Prices.Of: ok",
        "      Store.Read: ok",
        "        db.query: ok",
      ]);
      assert.strictEqual(new Set(spans.map((s) => s.traceId)).size, 1);
      assert.deepStrictEqual(Object.fromEntries(spans[2]?.attributes ?? []), {
        "telos.task": "0",
        "telos.handler": "impl Cached",
      });
    }),
  );

  it.effect("sees errors, values on request, tasks and calls", () =>
    Effect.gen(function* () {
      const { spans, tracer, tree } = recording();
      yield* run("main", store(-1n)).pipe(
        Effect.provideService(Telos.Tracing, { values: true, skip: ["Store"] }),
        Effect.withTracer(tracer),
      );
      assert.deepStrictEqual(tree(), [
        "main: ok",
        "  Prices.Of: ok",
        "  db.query: ok",
        "  Prices.Of: failed",
        "  db.query: ok",
      ]);
      assert.deepStrictEqual(spans[1]?.attributes.get("telos.args"), ['"tea"']);
      assert.strictEqual(spans[1]?.attributes.get("telos.answer"), "Ok(3)");
      const tasks = recording();
      yield* run("both", store(0n)).pipe(Effect.withTracer(tasks.tracer));
      assert.deepStrictEqual(tasks.tree(), [
        "both: ok",
        "  task 0.0: ok",
        "  Store.Log: ok",
        "    Store.Log: ok",
      ]);
      const calls = recording();
      const answer = yield* Effect.gen(function* () {
        const program = yield* Telos.load(SOURCE);
        return yield* Telos.call(program, "next_two");
      }).pipe(Effect.scoped, Effect.provide(Telos.layer(bytes)), Effect.withTracer(calls.tracer));
      assert.strictEqual(answer, 23n);
      assert.deepStrictEqual(calls.tree(), [
        "next_two: ok",
        "  Counter.Next: ok",
        "  Counter.Next: ok",
      ]);
    }),
  );

  it.effect("ends the spans of an interrupted run", () =>
    Effect.gen(function* () {
      const { tracer, tree } = recording();
      const exit = yield* run("main", { Store: { Read: () => Effect.interrupt } }).pipe(
        Effect.withTracer(tracer),
        Effect.exit,
      );
      assert.isTrue(Exit.isFailure(exit));
      assert.deepStrictEqual(tree(), [
        "main: interrupted",
        "  Prices.Of: interrupted",
        "    Store.Read: interrupted",
      ]);
    }),
  );

  it.effect("asks the runtime for nothing when nobody would see the spans", () =>
    Effect.gen(function* () {
      const off = recording();
      yield* run("main", store(2n)).pipe(
        Effect.withTracerEnabled(false),
        Effect.withTracer(off.tracer),
      );
      assert.deepStrictEqual(off.tree(), []);
      const unsampled = recording();
      const parent = EffectTracer.externalSpan({
        spanId: "a",
        traceId: "b",
        sampled: false,
        annotations: Context.empty(),
      });
      yield* run("main", store(2n)).pipe(
        Effect.withParentSpan(parent),
        Effect.withTracer(unsampled.tracer),
      );
      assert.deepStrictEqual(
        unsampled.spans.map((s) => s.name),
        ["main", "db.query", "db.query"],
      );
    }),
  );
});
