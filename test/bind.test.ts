// `telos bind --target typescript` and `--target effect-ts` (docs/telos-bind.md):
// the generated bindings, committed next to their scripts, compiled by `mise run
// typecheck` and executed here against the real programs: checkers, the
// inventory and same-name contract fixtures, and test/fixtures/bind/shapes.
// Also: the committed bindings are what `telos bind` generates today, a stale
// binding or the wrong program is refused before anything runs, and the CLI
// refuses what the targets cannot bind.

import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { assert, describe, expect, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Result from "effect/Result";
import {
  ContractMismatch,
  contractDifferences,
  err,
  errorValue,
  none,
  ok,
  some,
  type OperationContext,
} from "telos-js/bind";
import * as Bind from "telos-js/bind/effect";
import { TelosError, TelosWasm, memoryModules, type Program } from "telos-js/wasm";
import { readWasm } from "telos-js/wasm/node";
import * as CheckersFx from "../examples/checkers/bindings/effect-ts/index.ts";
import * as Checkers from "../examples/checkers/bindings/typescript/index.ts";
import * as InventoryFx from "./fixtures/bind/inventory/effect-ts/index.ts";
import * as Inventory from "./fixtures/bind/inventory/typescript/index.ts";
import * as SameFx from "./fixtures/bind/same-name/effect-ts/index.ts";
import * as Same from "./fixtures/bind/same-name/typescript/index.ts";
import * as ShapesFx from "./fixtures/bind/shapes/effect-ts/index.ts";
import * as Shapes from "./fixtures/bind/shapes/typescript/index.ts";
import * as TwoTypes from "./fixtures/bind/two-types/typescript/index.ts";
import { TELOS } from "../scripts/telos-command.ts";
import { catching } from "./support/catching.ts";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const telos = await TelosWasm.instantiate(readWasm(process.env["TELOS_WASM"]));
const text = (path: string): string => readFileSync(join(ROOT, path), "utf8");

/** A module graph as `telos bind` loads it: the entry file's stem is its module id. */
const graph = (entry: string, modules: Readonly<Record<string, string>>): Program =>
  telos.loadModulesSync(entry, memoryModules(modules));

const CONTRACTS = "test/fixtures/contract/";
const checkersSource = text("examples/checkers/checkers.telos");
const checkers = (): Program => graph("checkers", { checkers: checkersSource });
const inventory = (): Program =>
  graph("main", {
    main: text(`${CONTRACTS}inventory/main.telos`),
    ledger: text(`${CONTRACTS}inventory/ledger.telos`),
  });
const sameName = (): Program =>
  graph("main", {
    main: text(`${CONTRACTS}same-name/main.telos`),
    audit: text(`${CONTRACTS}same-name/audit.telos`),
  });
const shapes = (): Program =>
  graph("shapes", { shapes: text("test/fixtures/bind/shapes/shapes.telos") });

const telosCli = (args: ReadonlyArray<string>) =>
  spawnSync(TELOS, args, {
    cwd: ROOT,
    encoding: "utf8",
    timeout: 600_000,
  });

/** A value of any static type, as a host bug would produce: JSON, unchecked. */
const forged = <A>(json: string): A => JSON.parse(json);

const after = <A>(ms: number, value: A): Promise<A> =>
  new Promise((r) => setTimeout(() => r(value), ms));

// --- the committed bindings are current ----------------------------------------------

describe("committed bindings", () => {
  /** The script, its bindings, their targets if not both, and more flags. */
  const BOUND: ReadonlyArray<readonly [string, string, ReadonlyArray<string>?, ...Array<string>]> =
    [
      ["examples/checkers/checkers.telos", "examples/checkers/bindings"],
      [`${CONTRACTS}inventory/main.telos`, "test/fixtures/bind/inventory"],
      [`${CONTRACTS}same-name/main.telos`, "test/fixtures/bind/same-name"],
      ["test/fixtures/bind/shapes/shapes.telos", "test/fixtures/bind/shapes"],
      [
        "test/fixtures/bind/two-types/two_types.telos",
        "test/fixtures/bind/two-types",
        ["typescript"],
      ],
      ["examples/tui/downloads.telos", "examples/tui/bindings", ["typescript"], "--entry", "main"],
    ];
  /** Blood's, each in the namespace of its folder. */
  const BLOOD: ReadonlyArray<readonly [script: string, dir: string, namespace: string]> = [
    [
      "examples/checkers/checkers.telos",
      "blood/bound/fixtures/checkers",
      "bound.fixtures.checkers",
    ],
    [
      `${CONTRACTS}inventory/main.telos`,
      "blood/bound/fixtures/inventory",
      "bound.fixtures.inventory",
    ],
    [
      `${CONTRACTS}same-name/main.telos`,
      "blood/bound/fixtures/same_name",
      "bound.fixtures.same_name",
    ],
    [
      "test/fixtures/bind/shapes/shapes.telos",
      "blood/bound/fixtures/shapes",
      "bound.fixtures.shapes",
    ],
    [
      "test/fixtures/bind/crossing/crossing.telos",
      "blood/bound/fixtures/crossing",
      "bound.fixtures.crossing",
    ],
    ["examples/engine/rules.telos", "examples/engine/host/script", "game.script"],
  ];

  it(
    "are what telos bind generates now (mise run bind:examples regenerates them)",
    { timeout: 600_000 },
    () => {
      const out = mkdtempSync(join(tmpdir(), "telos-bind-"));
      try {
        const check = (target: string, script: string, dir: string, flags: Array<string>) => {
          const fresh = join(out, dir);
          const r = telosCli(["bind", "--target", target, ...flags, "--out", fresh, script]);
          assert.strictEqual(r.status, 0, r.stderr);
          for (const file of readdirSync(fresh)) {
            assert.strictEqual(
              readFileSync(join(ROOT, dir, file), "utf8"),
              readFileSync(join(fresh, file), "utf8"),
              `${dir}/${file} is stale: run mise run bind:examples`,
            );
          }
        };
        for (const [script, dir, targets = ["typescript", "effect-ts"], ...flags] of BOUND) {
          for (const target of targets) check(target, script, `${dir}/${target}`, flags);
        }
        for (const [script, dir, namespace] of BLOOD) {
          check("blood", script, dir, ["--option", `namespace=${namespace}`]);
        }
      } finally {
        rmSync(out, { recursive: true, force: true });
      }
    },
  );
});

// --- typescript: one effect at two types ------------------------------------------------

describe("typescript: an effect that an entry needs at two types", () => {
  const source = text("test/fixtures/bind/two-types/two_types.telos");
  const api = TwoTypes.bind(graph("two_types", { two_types: source }));
  /** What each kind of setting holds. */
  const kept = (): Record<string, Map<string, bigint | string>> => ({
    Int: new Map([["version", 4n]]),
    String: new Map([["name", "old"]]),
  });

  it("is answered by one handler, which is told the type", async () => {
    const all = kept();
    const at = ({ types = [] }: OperationContext) => all[types.join()] ?? assert.fail(`${types}`);
    const answer = await api.rename("new", {
      Settings: {
        read: (name, context) => at(context).get(name) ?? assert.fail(name),
        write: (name, value, context) => void at(context).set(name, value),
      },
    });
    assert.deepStrictEqual(answer, ["old", 4n]);
    assert.deepStrictEqual(all, {
      Int: new Map([["version", 5n]]),
      String: new Map([["name", "new"]]),
    });
  });

  it("is told `_` for a type that only the caller knows, and the errors of a Result", async () => {
    const asked: Array<string> = [];
    const answer = await api.recall("x", 2n, {
      Settings: {
        read: (name, { types = [] }) => {
          asked.push(`${name} ${types.join()}`);
          return name === "level" ? { _tag: "Err" as const, error: TwoTypes.Unset } : name;
        },
        write: (name, value, { types = [] }) =>
          void asked.push(`${name} ${String(value)} ${types.join()}`),
      },
    });
    assert.deepStrictEqual(asked, ["a x _", "level Result<Int, Unset>", "a _", "b _"]);
    assert.deepStrictEqual(answer, ["a", "b", { _tag: "Err", error: TwoTypes.Unset }]);
  });

  it("is told `_` for the errors that callers add to a set", async () => {
    const asked: Array<string> = [];
    const answer = await api.either(
      { _tag: "Ok", value: 1n },
      {
        Settings: {
          read: (name, { types = [] }) => {
            asked.push(`${name} ${types.join()}`);
            return name === "level" ? { _tag: "Ok" as const, value: 3n } : 4n;
          },
          write: () => {},
        },
      },
    );
    assert.deepStrictEqual(asked, ["level Result<Int, Unset | _>", "version Int"]);
    assert.deepStrictEqual(answer, { _tag: "Ok", value: 7n });
  });

  it("doesn't take the answer of one type for the other", async () => {
    await api.rename("new", { Settings: { read: () => "old", write: () => {} } }).then(
      () => assert.fail("it took a String for an Int"),
      (error) => assert.match(String(error), /Settings\.Read answer: expected an Int/),
    );
  });
});

// --- typescript: checkers -------------------------------------------------------------

/** A Terminal answering from `lines`, then EOF; what the game writes goes to `out`. */
const scripted = (lines: ReadonlyArray<string>, out: Array<string>): Checkers.Terminal => {
  const queue = [...lines];
  return {
    readLine: () => {
      const line = queue.shift();
      return line === undefined ? none : some(line);
    },
    write: (t) => {
      out.push(t);
    },
  };
};

describe("typescript: checkers", () => {
  const api = Checkers.bind(checkers());
  const sq = (name: string): Checkers.Square => ({
    row: BigInt(Number(name[1])),
    col: BigInt("abcdefgh".indexOf(name[0] ?? "") + 1),
  });

  it("calls pure entries with typed values: unions, records, options, bigint", () => {
    const board = api.newBoard();
    assert.deepStrictEqual(
      api.cell(board, sq("a1")),
      some(Checkers.Piece.Man(Checkers.Player.White)),
    );
    assert.deepStrictEqual(api.cell(board, sq("b4")), none);
    assert.deepStrictEqual(api.opponent(Checkers.Player.Black), Checkers.Player.White);
    assert.strictEqual(api.abs(-7n), 7n);
    assert.strictEqual(api.crownRow(Checkers.Player.Black), 1n);
    const crowned = api.put(
      api.emptyBoard(),
      sq("d4"),
      some(Checkers.Piece.King(Checkers.Player.Black)),
    );
    assert.deepStrictEqual(
      api.cell(crowned, sq("d4")),
      some(Checkers.Piece.King(Checkers.Player.Black)),
    );
    assert.match(api.render(board), /8 {4}b {3}b/);
    assert.strictEqual(
      api
        .message(Checkers.Outcome.Won(Checkers.Player.White, Checkers.EndReason.Resignation))
        .includes("White"),
      true,
    );
  });

  it("an entry's Result is a tagged value with the typed error", () => {
    const r = api.checkSquares(sq("c3"), { row: 9n, col: 3n });
    assert.strictEqual(r._tag, "Err");
    if (r._tag === "Err") {
      assert.strictEqual(r.error._tag, "IllegalMove");
      assert.match(r.error.reason, /off the board/);
    }
    assert.deepStrictEqual(api.checkSquares(sq("c3"), sq("d4")), { _tag: "Ok", value: undefined });
  });

  it("refuses a malformed argument before calling the program", () => {
    expect(() => api.onBoard(forged('{ "row": 1, "col": 1 }'))).toThrow(
      /square\.(row|col): expected an Int/,
    );
    expect(() => api.opponent(forged('{ "_tag": "Red" }'))).toThrow(/Player/);
  });

  it("plays a game through the Terminal interface", async () => {
    const out: Array<string> = [];
    const outcome = await api.play({
      Terminal: scripted(["?", "f6-e5", "c3-d4", "e5xc3", "quit"], out),
    });
    assert.deepStrictEqual(
      outcome,
      Checkers.Outcome.Won(Checkers.Player.Black, Checkers.EndReason.Resignation),
    );
    assert.match(out.join(""), /Jumping is mandatory\./);
  });

  it("an AbortSignal cancels a run waiting on the host; the handler sees it", async () => {
    const controller = new AbortController();
    let seen: OperationContext | undefined;
    const terminal: Checkers.Terminal = {
      readLine: (context) => {
        seen = context;
        setTimeout(() => controller.abort(new Error("player left")), 5);
        return new Promise(() => undefined);
      },
      write: () => undefined,
    };
    await expect(api.play({ Terminal: terminal }, { signal: controller.signal })).rejects.toThrow(
      "player left",
    );
    assert.strictEqual(seen?.signal.aborted, true);
    assert.strictEqual(telos.stats().executions, 0);
  });

  it("a handler's failure and a malformed answer reject the run", async () => {
    const boom = new Error("tty closed");
    await expect(
      api.play({ Terminal: { readLine: () => Promise.reject(boom), write: () => undefined } }),
    ).rejects.toBe(boom);
    const liar: Checkers.Terminal = {
      readLine: () => forged("3"),
      write: () => undefined,
    };
    await expect(api.play({ Terminal: liar })).rejects.toThrow(/Terminal\.ReadLine answer/);
    assert.strictEqual(telos.stats().executions, 0);
  });
});

// --- typescript: contract fixtures and shapes -----------------------------------------

describe("typescript: inventory, same-name, shapes", () => {
  it("inventory: generic and included effects, aliases, opaque values, imported errors", async () => {
    const api = Inventory.bind(inventory());
    assert.isFalse("twice" in api, "an entry taking a function is skipped");
    const stock = new Map<string, bigint>([["apple", 3n]]);
    const log: Array<string> = [];
    const handlers = {
      Store: {
        get_: (key: string) => (stock.has(key) ? some(stock.get(key) ?? 0n) : none),
        put: (key: string, value: bigint) => void stock.set(key, value),
      },
      Log: { info: (message: string) => void log.push(message) },
    };
    assert.deepStrictEqual(await api.restock("apple", 2n ** 70n, handlers), {
      _tag: "Ok",
      value: 3n + 2n ** 70n,
    });
    assert.strictEqual(stock.get("apple"), 3n + 2n ** 70n);
    assert.deepStrictEqual(await api.restock("pear", 1n, handlers), {
      _tag: "Err",
      error: Inventory.Missing("pear"),
    });
    assert.deepStrictEqual(log, ["restock", "restock"]);
    assert.deepStrictEqual(api.charge(101n), { _tag: "Err", error: Inventory.Overdrawn(101n) });
    assert.strictEqual(api.lines([Inventory.Line.Line("a", 1n, "x"), Inventory.Line.Void]), 2n);
    const account = api.account("ada");
    assert.isObject(account);
    assert.isTrue(Object.isFrozen(account));
    expect(() =>
      api.lines([forged('{ "_tag": "Line", "sku": "a", "quantity": 1, "note": "x" }')]),
    ).toThrow(/quantity/);
  });

  it("same-name: Log and Log@audit are distinct interfaces granted by their keys", async () => {
    const api = Same.bind(sameName());
    const seen: Array<string> = [];
    await api.both("hi", {
      Log: { info: (m) => void seen.push(`main:${m}`) },
      AuditLog: { write: (e) => void seen.push(`audit:${e}`) },
    });
    assert.deepStrictEqual(seen, ["main:hi", "audit:hi"]);
  });

  it("shapes: records with reserved names, tuples, floats, positional fields, error unions", async () => {
    const api = Shapes.bind(shapes());
    assert.deepStrictEqual(api.origin(), { x: 0, y: 0, class_: "origin" });
    assert.deepStrictEqual(api.pair(21n, "n"), [42n, "n"]);
    const p = { x: 1.5, y: -2, class_: "p" };
    assert.strictEqual(api.count(Shapes.Shape.Circle(p, 0.5)), 1n);
    assert.strictEqual(api.count(Shapes.Shape.Poly([p, p, p])), 3n);
    assert.strictEqual(api.count(Shapes.Shape.Empty), 0n);
    assert.deepStrictEqual(api.check(3n, true), { _tag: "Ok", value: 3n });
    assert.deepStrictEqual(api.check(30n, true), { _tag: "Err", error: Shapes.TooBig(10n, 30n) });
    assert.deepStrictEqual(api.check(3n, false), { _tag: "Err", error: Shapes.Invalid });
    assert.strictEqual(await api.tick({ Clock: { now: () => 41n } }), 42n);
    assert.deepStrictEqual(
      await api.ask("?", { Ask: { question: async () => ({ _tag: "Ok", value: 4n }) } }),
      {
        _tag: "Ok",
        value: 8n,
      },
    );
    assert.deepStrictEqual(
      await api.ask("?", { Ask: { question: () => ({ _tag: "Err", error: Shapes.Invalid }) } }),
      {
        _tag: "Err",
        error: Shapes.Invalid,
      },
    );
  });

  it("shapes: an error set that callers choose takes any error of the program", () => {
    const api = Shapes.bind(shapes());
    const hidden = errorValue("Hidden", "why");
    assert.strictEqual(api.settled(err(Shapes.TooBig(1n, 7n))), 7n);
    assert.strictEqual(api.settled(err(Shapes.Invalid)), 0n);
    assert.strictEqual(api.settled(err(hidden)), 0n);
    assert.deepStrictEqual(api.passed(ok(3n)), ok(3n));
    assert.deepStrictEqual(api.passed(err(Shapes.TooBig(1n, 7n))), err(Shapes.TooBig(1n, 7n)));
    assert.deepStrictEqual(api.passed(err(hidden)), err(hidden));
    expect(() => api.passed(err(errorValue("Hidden", 3n)))).toThrow("Expected String");
    expect(() => api.settled(forged('{"_tag":"Err","error":3}'))).toThrow(
      "r: expected Invalid | TooBig | any error, got the number 3",
    );
  });

  it("shapes: a cancelled run's cleanup asks the host again, with a live signal", async () => {
    const api = Shapes.bind(shapes());
    const controller = new AbortController();
    const log: Array<string> = [];
    const cleanupSignals: Array<boolean> = [];
    const run = api.guarded(
      {
        Log: {
          ev: async (label, { signal }) => {
            log.push(label);
            cleanupSignals.push(signal.aborted);
            await after(1, undefined);
          },
        },
        Ask: {
          question: () => {
            setTimeout(() => controller.abort(new Error("stop")), 1);
            return new Promise(() => undefined);
          },
        },
      },
      { signal: controller.signal },
    );
    await expect(run).rejects.toThrow("stop");
    assert.deepStrictEqual(log, ["acq", "rel"]);
    assert.deepStrictEqual(cleanupSignals, [false, false]);
    assert.strictEqual(telos.stats().executions, 0);
  });
});

// --- effect-ts -----------------------------------------------------------------------

describe("effect-ts", () => {
  const terminal = (lines: ReadonlyArray<string>, out: Array<string>) => {
    const queue = [...lines];
    return Layer.succeed(CheckersFx.Terminal, {
      readLine: Effect.sync(() => {
        const line = queue.shift();
        return line === undefined ? Option.none() : Option.some(line);
      }),
      write: (t: string) => Effect.sync(() => void out.push(t)),
    });
  };

  it.effect("checkers: the bound program is a service; Result errors are typed failures", () =>
    Effect.gen(function* () {
      const api = yield* CheckersFx.CheckersService;
      const board = yield* api.newBoard;
      const sq = (row: bigint, col: bigint): CheckersFx.Square => ({ row, col });
      assert.deepStrictEqual(
        yield* api.cell(board, sq(1n, 1n)),
        Option.some(CheckersFx.Piece.Man(CheckersFx.Player.White)),
      );
      const failure = yield* Effect.flip(api.checkSquares(sq(3n, 3n), sq(0n, 3n)));
      assert.instanceOf(failure, CheckersFx.IllegalMove);
      if (failure instanceof CheckersFx.IllegalMove) assert.match(failure.reason, /off the board/);
      const recovered = yield* api
        .checkSquares(sq(3n, 3n), sq(0n, 3n))
        .pipe(Effect.catchTag("IllegalMove", (e) => Effect.succeed(e.reason.length > 0)));
      assert.isTrue(recovered);
    }).pipe(Effect.provide(CheckersFx.layer(checkers()))),
  );

  it.effect("checkers: plays through the Terminal service", () => {
    const out: Array<string> = [];
    return Effect.gen(function* () {
      const api = yield* CheckersFx.CheckersService;
      const outcome = yield* api.play.pipe(
        Effect.provide(terminal(["f6-e5", "c3-d4", "e5xc3", "quit"], out)),
      );
      assert.deepStrictEqual(
        outcome,
        CheckersFx.Outcome.Won(CheckersFx.Player.Black, CheckersFx.EndReason.Resignation),
      );
      assert.match(out.join(""), /White quits\. Black wins\./);
    }).pipe(Effect.provide(CheckersFx.layer(checkers())));
  });

  it.live("checkers: interrupting a run waiting on a service frees the execution", () =>
    Effect.gen(function* () {
      const api = yield* CheckersFx.CheckersService;
      const stuck = Layer.succeed(CheckersFx.Terminal, {
        readLine: Effect.never,
        write: () => Effect.void,
      });
      const r = yield* api.play.pipe(Effect.provide(stuck), Effect.timeoutOption("20 millis"));
      assert.isTrue(Option.isNone(r));
      assert.strictEqual(telos.stats().executions, 0);
    }).pipe(Effect.provide(CheckersFx.layer(checkers()))),
  );

  it.effect(
    "inventory: generic effects as services with the entries' instance; typed errors",
    () => {
      const stock = new Map<string, bigint>([["apple", 1n]]);
      const services = Layer.mergeAll(
        Layer.succeed(InventoryFx.Store, {
          get_: (key: string) => Effect.sync(() => Option.fromNullishOr(stock.get(key))),
          put: (key: string, value: bigint) => Effect.sync(() => void stock.set(key, value)),
        }),
        Layer.succeed(InventoryFx.Log, { info: () => Effect.void }),
      );
      return Effect.gen(function* () {
        const api = yield* InventoryFx.bind(inventory());
        assert.strictEqual(
          yield* api.restock("apple", 2n ** 64n).pipe(Effect.provide(services)),
          1n + 2n ** 64n,
        );
        const missing = yield* Effect.flip(api.restock("kiwi", 1n).pipe(Effect.provide(services)));
        assert.instanceOf(missing, InventoryFx.Missing);
        const over = yield* Effect.flip(api.charge(500n));
        assert.instanceOf(over, InventoryFx.Overdrawn);
        if (over instanceof InventoryFx.Overdrawn) assert.strictEqual(over.by, 500n);
        assert.strictEqual(yield* api.lines([InventoryFx.Line.Void]), 1n);
      });
    },
  );

  it.effect("same-name: Log@audit is its own service", () => {
    const seen: Array<string> = [];
    return Effect.gen(function* () {
      const api = yield* SameFx.bind(sameName());
      yield* api.both("x").pipe(
        Effect.provide(
          Layer.mergeAll(
            Layer.succeed(SameFx.Log, {
              info: (m: string) => Effect.sync(() => void seen.push(`main:${m}`)),
            }),
            Layer.succeed(SameFx.AuditLog, {
              write: (e: string) => Effect.sync(() => void seen.push(`audit:${e}`)),
            }),
          ),
        ),
      );
      assert.deepStrictEqual(seen, ["main:x", "audit:x"]);
    });
  });

  it.effect(
    "shapes: zero-argument entries and operations are Effects; an operation's Result is its error channel",
    () =>
      Effect.gen(function* () {
        const api = yield* ShapesFx.bind(shapes());
        assert.deepStrictEqual(yield* api.origin, { x: 0, y: 0, class_: "origin" });
        assert.deepStrictEqual(yield* api.pair(1n, "a"), [2n, "a"]);
        const tooBig = yield* Effect.flip(api.check(11n, true));
        assert.instanceOf(tooBig, ShapesFx.TooBig);
        assert.instanceOf(yield* Effect.flip(api.passed(Result.fail(tooBig))), ShapesFx.TooBig);
        const hidden = Bind.errorValue("Hidden", "why");
        assert.deepStrictEqual(yield* Effect.flip(api.passed(Result.fail(hidden))), hidden);
        assert.strictEqual(
          yield* api.tick.pipe(Effect.provideService(ShapesFx.Clock, { now: Effect.succeed(9n) })),
          10n,
        );
        const asks = (answer: Effect.Effect<bigint, ShapesFx.Invalid>) =>
          Layer.succeed(ShapesFx.Ask, { question: () => answer });
        assert.strictEqual(yield* api.ask("?").pipe(Effect.provide(asks(Effect.succeed(5n)))), 10n);
        const invalid = yield* Effect.flip(
          api.ask("?").pipe(Effect.provide(asks(Effect.fail(new ShapesFx.Invalid({}))))),
        );
        assert.instanceOf(invalid, ShapesFx.Invalid);
      }),
  );

  it.live("shapes: interruption runs the cleanup, which uses the services again", () => {
    const log: Array<string> = [];
    return Effect.gen(function* () {
      const api = yield* ShapesFx.bind(shapes());
      const services = Layer.mergeAll(
        Layer.succeed(ShapesFx.Log, {
          ev: (label: string) => Effect.sync(() => void log.push(label)),
        }),
        Layer.succeed(ShapesFx.Ask, { question: () => Effect.never }),
      );
      const r = yield* api.guarded.pipe(
        Effect.provide(services),
        Effect.timeoutOption("20 millis"),
      );
      assert.isTrue(Option.isNone(r));
      assert.deepStrictEqual(log, ["acq", "rel"]);
      assert.strictEqual(telos.stats().executions, 0);
    });
  });
});

// --- stale bindings and refusals -------------------------------------------------------

describe("stale bindings", () => {
  const edited = (from: string, to: string): Program => {
    assert.isTrue(checkersSource.includes(from));
    return graph("checkers", { checkers: checkersSource.replace(from, to) });
  };

  it("a changed declaration is refused, naming the section", () => {
    const program = edited(
      "    | Write(text: String) -> Unit\n",
      "    | Write(text: String) -> Unit\n    | Beep -> Unit\n",
    );
    const e = catching(() => Checkers.bind(program));
    assert.instanceOf(e, ContractMismatch);
    assert.instanceOf(e, TelosError);
    if (e instanceof ContractMismatch) {
      assert.deepStrictEqual(e.differences, [
        "effect Terminal changed at operations (length 2 -> 3)",
      ]);
    }
  });

  it("a gone entry and the wrong program are refused", () => {
    const renamed = graph("checkers", { checkers: checkersSource.replaceAll("abs(", "absolute(") });
    expect(() => Checkers.bind(renamed)).toThrow(/entry abs is gone/);
    expect(() => Inventory.bind(shapes())).toThrow(ContractMismatch);
    expect(() => Checkers.bind(graph("main", { main: checkersSource }))).toThrow(/module changed/);
  });

  it("changes outside the bound interface are not", () => {
    Checkers.bind(edited("fn abs(", "pub fn extra() -> Int { 1 }\n\nfn abs("));
    Checkers.bind(graph("checkers", { checkers: `// A comment.\n${checkersSource}` }));
  });

  it("compares sections, not the fingerprint", () => {
    const program = checkers();
    const found: unknown = program.contract();
    const edited: { types: Record<string, { alternatives: Array<{ name: string }> }> } = forged(
      JSON.stringify(found),
    );
    const piece = edited.types["Piece"];
    if (piece === undefined) throw new Error("no Piece");
    piece.alternatives.reverse();
    // `compatibility` (the fingerprint) is left as it was.
    assert.deepStrictEqual(contractDifferences(edited, found), [
      "type Piece changed at alternatives[0].name",
    ]);
  });

  it.effect("effect-ts: bind and layer fail with a typed ContractMismatch", () =>
    Effect.gen(function* () {
      const program = edited("fn abs(n: Int) -> Int {", "fn abs(m: Int) -> Int {\n    let n = m");
      const e = yield* Effect.flip(CheckersFx.bind(program));
      assert.strictEqual(e._tag, "ContractMismatch");
      if (e._tag === "ContractMismatch")
        assert.match(e.differences.join("; "), /entry abs changed at params\[0\]\.name/);
      const exit = yield* Effect.exit(
        Effect.provide(Effect.service(CheckersFx.CheckersService), CheckersFx.layer(program)),
      );
      assert.isTrue(Exit.isFailure(exit));
      const ok = yield* Effect.exit(
        Bind.check(checkers(), JSON.parse(text(`${CONTRACTS}checkers.contract.json`))),
      );
      assert.isTrue(Exit.isSuccess(ok));
    }),
  );
});

describe("telos inspect --json and the outline target", { timeout: 60_000 }, () => {
  it.each([
    ["examples/checkers/checkers.telos", "checkers.contract.json"],
    [`${CONTRACTS}inventory/main.telos`, "inventory/contract.json"],
    [`${CONTRACTS}same-name/main.telos`, "same-name/contract.json"],
  ])("inspect --json prints the recorded contract of %s", (program, recorded) => {
    const r = telosCli(["inspect", "--json", program]);
    assert.strictEqual(r.status, 0, r.stderr);
    assert.strictEqual(r.stdout, text(CONTRACTS + recorded));
  });

  it("outlines the inventory as recorded", () => {
    const out = mkdtempSync(join(tmpdir(), "telos-bind-"));
    try {
      const program = `${CONTRACTS}inventory/main.telos`;
      const r = telosCli(["bind", "--target", "outline", "--out", out, program]);
      assert.strictEqual(r.status, 0, r.stderr);
      const written = readFileSync(join(out, "outline.md"), "utf8");
      assert.strictEqual(written, text(`${CONTRACTS}inventory/outline.md`));
    } finally {
      rmSync(out, { recursive: true, force: true });
    }
  });
});

describe("refusals", () => {
  it("the CLI skips an entry no target can bind and names it", { timeout: 600_000 }, () => {
    const out = mkdtempSync(join(tmpdir(), "telos-bind-"));
    try {
      const r = telosCli([
        "bind",
        "--target",
        "typescript",
        "--out",
        out,
        `${CONTRACTS}inventory/main.telos`,
      ]);
      assert.strictEqual(r.status, 0, r.stderr);
      assert.match(r.stderr, /skipping entry twice: parameter f: a function has no host value/);
      const asked = telosCli([
        "bind",
        "--target",
        "typescript",
        "--entry",
        "twice",
        "--out",
        join(out, "x"),
        `${CONTRACTS}inventory/main.telos`,
      ]);
      assert.notStrictEqual(asked.status, 0);
      assert.match(asked.stderr, /twice/);
    } finally {
      rmSync(out, { recursive: true, force: true });
    }
  });

  it("effect-ts refuses a generic effect used at two instances", { timeout: 600_000 }, () => {
    const dir = mkdtempSync(join(tmpdir(), "telos-bind-"));
    try {
      const script = join(dir, "two.telos");
      writeFileSync(
        script,
        [
          "effect Store<K, V> = Get(key: K) -> V?",
          "pub fn a(k: String) -> Int? requires Store<String, Int> { Store.Get(k) }",
          "pub fn b(k: Int) -> Int? requires Store<Int, Int> { Store.Get(k) }",
        ].join("\n"),
      );
      const r = telosCli(["bind", "--target", "effect-ts", "--out", join(dir, "fx"), script]);
      assert.notStrictEqual(r.status, 0);
      assert.match(
        r.stderr,
        /effect Store is used as Store<bigint, bigint> here and as Store<string, bigint> by a/,
      );
      const ts = telosCli(["bind", "--target", "typescript", "--out", join(dir, "ts"), script]);
      assert.strictEqual(ts.status, 0, ts.stderr);
      assert.match(
        readFileSync(join(dir, "ts", "index.ts"), "utf8"),
        /readonly Store: Store<bigint, bigint>/,
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
