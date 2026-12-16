// Tasks (§9) and selective waiting (§9.5) through the real Wasm module: several
// outstanding requests with task paths, answers in any order, a `Wait` winner and
// a tie, runtime withdrawals, a late answer refused, and cleanup that runs every
// task's releases. The JS adapter (src/wasm/runtime.ts) and the Effect API
// (src/wasm/effect.ts) both drive the requests concurrently.

import { readFileSync } from "node:fs";
import { assert, describe, expect, it } from "@effect/vitest";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as TelosWasmEffect from "telos-js/wasm/effect";
import { readWasm } from "telos-js/wasm/node";
import { TelosWasm, UNIT, formatValue, type Value } from "telos-js/wasm";

const pending = (name: string): string =>
  readFileSync(
    new URL(`../conformance/extensions/pending/concurrency/${name}.telos`, import.meta.url),
    "utf8",
  );
const SCHEDULING = pending("scheduling-order");
const SELECT = pending("selective-waiting");
const FAIL_FAST = pending("fail-fast");

/** The root waits on `Log.Ev("root")`, its child on `Log.Ev("a")`; both bracket. */
const CLEANUP = [
  "effect Log =",
  "    | Ev(label: String) -> Unit",
  "fn main() requires Log {",
  "    Task.scope(fn() {",
  "        let a = Task.Fork(fn() {",
  '            bracket(fn() { 0 }, fn(_) { Log.Ev("a released") }, fn(_) { Log.Ev("a") })',
  "        })",
  '        bracket(fn() { 0 }, fn(_) { Log.Ev("root released") }, fn(_) { Log.Ev("root") })',
  "        a.Join",
  "    })",
  "}",
].join("\n");

const bytes = readWasm(process.env["TELOS_WASM"]);
const fresh = (): Promise<TelosWasm> => TelosWasm.instantiate(bytes);
const never = (): Promise<never> => new Promise(() => undefined);

describe("tasks through the JS adapter", () => {
  it("lists outstanding requests with task paths and takes answers in any order", async () => {
    const telos = await fresh();
    const execution = telos.load(SCHEDULING).open("main", [], { capabilities: ["Log"] });
    const first = execution.run();
    assert.strictEqual(first.status, "suspended");
    const outstanding = execution.outstanding();
    assert.deepStrictEqual(
      outstanding.map(({ task, request }) => [task, request.op, ...request.args]),
      [
        ["0.0", "Ev", "a"],
        ["0.1", "Ev", "b"],
      ],
    );
    const [a, b] = outstanding;
    if (a === undefined || b === undefined) return;
    assert.deepStrictEqual(execution.complete(b.token, UNIT), []);
    assert.strictEqual(execution.run().status, "suspended");
    assert.deepStrictEqual(
      execution.outstanding().map((o) => o.token),
      [a.token],
    );
    assert.throws(() => execution.complete(b.token, UNIT), /already resumed/);
    execution.complete(a.token, UNIT);
    const done = execution.run();
    assert.strictEqual(done.status, "done");
    if (done.status === "done") assert.strictEqual(formatValue(done.value), "((), ())");
  });

  it("the first alternative answered wins; the other is withdrawn and refused late", async () => {
    const telos = await fresh();
    const execution = telos.load(SELECT).open("main", [], { capabilities: ["Wait"] });
    execution.run();
    const [receive, sleep] = execution.outstanding();
    if (receive === undefined || sleep === undefined) return assert.fail("two alternatives");
    assert.deepStrictEqual([receive.request.op, sleep.request.op], ["Receive", "Sleep"]);
    const withdrawn = execution.complete(sleep.token, UNIT);
    assert.deepStrictEqual(
      withdrawn.map((w) => w.token),
      [receive.token],
    );
    assert.throws(() => execution.complete(receive.token, "hi"), /already withdrawn/);
    const done = execution.run();
    assert.strictEqual(done.status, "done");
    if (done.status === "done") assert.strictEqual(formatValue(done.value), "TimedOut");
  });

  it("answers delivered together: list order breaks the tie; a refused batch changes nothing", async () => {
    const telos = await fresh();
    const execution = telos.load(SELECT).open("main", [], { capabilities: ["Wait"] });
    execution.run();
    const [receive, sleep] = execution.outstanding();
    if (receive === undefined || sleep === undefined) return assert.fail("two alternatives");
    // The timer is listed first in the batch; Receive still wins (choice order).
    assert.throws(
      () =>
        execution.completeTogether([
          { token: sleep.token, answer: UNIT },
          { token: receive.token, answer: UNIT },
        ]),
      /Expected String/,
    );
    assert.strictEqual(execution.outstanding().length, 2);
    const { delivered, withdrawn } = execution.completeTogether([
      { token: sleep.token, answer: UNIT },
      { token: receive.token, answer: "hi" },
    ]);
    assert.deepStrictEqual(delivered, [receive.token]);
    assert.deepStrictEqual(
      withdrawn.map((w) => w.token),
      [sleep.token],
    );
    const done = execution.run();
    if (done.status !== "done") return assert.fail(done.status);
    assert.strictEqual(formatValue(done.value), 'Received("hi")');
  });

  it("run answers outstanding requests concurrently", async () => {
    const telos = await fresh();
    const program = telos.load(SCHEDULING);
    const asked: Array<string> = [];
    let releaseA: (() => void) | undefined;
    const value = await program.run("main", [], {
      Log: {
        // a waits until b was answered: a sequential driver would hang here.
        Ev: (label: Value) => {
          asked.push(String(label));
          if (label === "a")
            return new Promise<Value>((resolve) => (releaseA = () => resolve(UNIT)));
          setTimeout(() => releaseA?.(), 0);
          return UNIT;
        },
      },
    });
    assert.strictEqual(formatValue(value), "((), ())");
    assert.deepStrictEqual(asked, ["a", "b"]);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("run: the timer wins over a receive that never comes", async () => {
    const telos = await fresh();
    const value = await telos.load(SELECT).run("main", [], {
      Wait: { Receive: never, Sleep: () => UNIT },
    });
    assert.strictEqual(formatValue(value), "TimedOut");
  });

  it("run: alternatives ready together go to the first in list order", async () => {
    const telos = await fresh();
    const value = await telos.load(SELECT).run("main", [], {
      Wait: { Receive: () => "hi", Sleep: () => UNIT },
    });
    assert.strictEqual(formatValue(value), 'Received("hi")');
  });

  it("run: a failing sibling withdraws the request still in flight", async () => {
    const telos = await fresh();
    const value = await telos.load(FAIL_FAST).run("main", [], { Log: { Ev: never } });
    assert.strictEqual(formatValue(value), "Err(Boom)");
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("run: a throwing handler cancels every task; each task's release asks the host", async () => {
    const telos = await fresh();
    const logged: Array<string> = [];
    const boom = new Error("boom");
    await expect(
      telos.load(CLEANUP).run("main", [], {
        Log: {
          Ev: (label: Value) => {
            logged.push(String(label));
            if (label === "root") throw boom;
            return label === "a" ? never() : UNIT;
          },
        },
      }),
    ).rejects.toBe(boom);
    assert.deepStrictEqual(logged, ["root", "a", "root released", "a released"]);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("cancel withdraws the other tasks' requests and runs their releases", async () => {
    const telos = await fresh();
    const execution = telos.load(CLEANUP).open("main", [], { capabilities: ["Log"] });
    execution.run();
    const [root, a] = execution.outstanding();
    if (root === undefined || a === undefined) return assert.fail("two requests");
    assert.deepStrictEqual([root.task, a.task], ["0", "0.0"]);
    const step = execution.cancel(root.token);
    if (step.status !== "suspended") return assert.fail(step.status);
    assert.deepStrictEqual(
      (step.withdrawn ?? []).map((w) => w.token),
      [a.token],
    );
    assert.throws(() => execution.complete(a.token, UNIT), /already withdrawn/);
    const released: Array<string> = [];
    const end = await execution.drive(({ args }) => {
      released.push(String(args[0]));
      return UNIT;
    }, step);
    assert.strictEqual(end.status, "cancelled");
    assert.deepStrictEqual(released, ["root released", "a released"]);
  });
});

describe("tasks through the Effect API", () => {
  const provide = Effect.provide(TelosWasmEffect.layer(bytes));

  it.effect("handlers run in their own fibers; answers in any order", () =>
    Effect.gen(function* () {
      const bAnswered = yield* Deferred.make<void>();
      const value = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(SCHEDULING);
          return yield* TelosWasmEffect.run(program, "main", [], {
            Log: {
              Ev: (label) =>
                label === "a"
                  ? Deferred.await(bAnswered).pipe(Effect.as(UNIT))
                  : Deferred.succeed(bAnswered, undefined).pipe(Effect.as(UNIT)),
            },
          });
        }),
      );
      assert.strictEqual(formatValue(value), "((), ())");
    }).pipe(provide),
  );

  it.effect("a withdrawn alternative's handler is interrupted", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      let interrupted = false;
      const value = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(SELECT);
          return yield* TelosWasmEffect.run(program, "main", [], {
            Wait: {
              Receive: () =>
                Effect.never.pipe(
                  Effect.onInterrupt(() =>
                    Effect.sync(() => {
                      interrupted = true;
                    }),
                  ),
                ),
              Sleep: () => Effect.succeed(UNIT),
            },
          });
        }),
      );
      assert.strictEqual(formatValue(value), "TimedOut");
      assert.isTrue(interrupted);
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(provide),
  );

  it.effect("a failing sibling withdraws the request in flight", () =>
    Effect.gen(function* () {
      const value = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(FAIL_FAST);
          return yield* TelosWasmEffect.run(program, "main", [], {
            Log: { Ev: () => Effect.never },
          });
        }),
      );
      assert.strictEqual(formatValue(value), "Err(Boom)");
    }).pipe(provide),
  );

  it.effect("a failing handler cancels every task and answers each release", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      class Denied {
        readonly _tag = "Denied";
      }
      const logged: Array<string> = [];
      const exit = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(CLEANUP);
          return yield* Effect.exit(
            TelosWasmEffect.run(program, "main", [], {
              Log: {
                Ev: (label) =>
                  Effect.suspend(() => {
                    logged.push(String(label));
                    if (label === "root") return Effect.fail(new Denied());
                    return label === "a" ? Effect.never : Effect.succeed(UNIT);
                  }),
              },
            }),
          );
        }),
      );
      assert.isTrue(Exit.isFailure(exit));
      assert.deepStrictEqual(logged, ["root", "a", "root released", "a released"]);
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(provide),
  );
});
