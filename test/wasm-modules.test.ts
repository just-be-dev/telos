// Host-defined module loading (spec §11.5) through the Wasm module: the JS loader
// API (src/wasm/modules.ts) and the Effect one (src/wasm/effect.ts), over the
// multi-file examples in examples/modules and in-memory graphs.

import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import * as Data from "effect/Data";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as TelosWasmEffect from "telos-js/wasm/effect";
import { readWasm } from "telos-js/wasm/node";
import {
  TelosError,
  TelosWasm,
  TelosWasmError,
  RangeValue,
  formatValue,
  memoryModules,
  moduleDenied,
  moduleFailed,
  type LoadAnswer,
  type ModuleLoader,
  type ModuleResolveRequest,
  type SyncModuleLoader,
} from "telos-js/wasm";

const bytes = readWasm(process.env["TELOS_WASM"]);
const fresh = (): Promise<TelosWasm> => TelosWasm.instantiate(bytes);

const EXAMPLES = new URL("../examples/modules/", import.meta.url);

/** A directory loader: a specifier is its own id; `<id>.telos` under `dir`. */
const directory = (dir: string): SyncModuleLoader => ({
  resolve: ({ specifier }) => specifier,
  load: ({ module }) => {
    const url = new URL(`${dir}/${module}.telos`, EXAMPLES);
    try {
      return { origin: `${dir}/${module}.telos`, text: readFileSync(url, "utf8") };
    } catch (error) {
      return moduleFailed(error instanceof Error ? error.message : String(error));
    }
  },
});

const COUNTER = {
  dir: "counter",
  main: "(10, 11)",
  modules: ["counters", "counters/local", "main"],
};
const SHAPES = { dir: "shapes", main: "(Ok(7), 3, 3, -2)" };

const sleep = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));

/** Two entry modules import `helper`, relative to their own directory. */
const CONTEXTS: Readonly<Record<string, string>> = {
  main: [
    "import a/entry",
    "import b/entry as other",
    "import b/helper as same",
    "fn main() { (entry.go(), other.go(), same.tag()) }",
  ].join("\n"),
  "a/entry": "import helper\npub fn go() { helper.tag() }\n",
  "b/entry": "import helper\npub fn go() { helper.tag() }\n",
  "a/helper": 'pub fn tag() { "a" }\n',
  "b/helper": 'pub fn tag() { "b" }\n',
};

/** `helper` written in `a/entry` is `a/helper`; a path with a `/` is from the root. */
const relative = ({ importer, specifier }: ModuleResolveRequest): string => {
  const slash = importer?.lastIndexOf("/") ?? -1;
  return importer !== null && slash >= 0 && !specifier.includes("/")
    ? `${importer.slice(0, slash)}/${specifier}`
    : specifier;
};

const contextLoad = (module: string): LoadAnswer => {
  const text = CONTEXTS[module];
  return text === undefined ? moduleFailed("not found") : { origin: `mem:${module}`, text };
};

const failure = (thrown: unknown): TelosWasmError => {
  assert.instanceOf(thrown, TelosWasmError);
  return thrown;
};

describe("loadModulesSync", () => {
  it("loads and runs the multi-file examples", async () => {
    const telos = await fresh();
    for (const { dir, main } of [COUNTER, SHAPES]) {
      using program = telos.loadModulesSync("main", directory(dir));
      assert.strictEqual(formatValue(program.call("main")), main);
      assert.strictEqual(program.modules.at(-1), "main");
    }
    using counter = telos.loadModulesSync("main", directory("counter"));
    assert.deepStrictEqual(counter.modules, COUNTER.modules);
    assert.deepStrictEqual(counter.effects, ["Counter@counters", "Wait"]);
    counter.dispose();
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("loads modules from memory", async () => {
    const telos = await fresh();
    using program = telos.loadModulesSync(
      "main",
      memoryModules({
        main: "import util/numbers\nfn main() { numbers.double(21) }\n",
        "util/numbers": "pub fn double(n: Int) -> Int { n * 2 }\n",
      }),
    );
    assert.strictEqual(program.call("main"), 42n);
    assert.deepStrictEqual(program.modules, ["util/numbers", "main"]);
  });

  it("passes ranges across imports and the host boundary", async () => {
    const telos = await fresh();
    using program = telos.loadModulesSync(
      "main",
      memoryModules({
        main: [
          "import util/spans",
          "import util/spans {Window, Pick}",
          "fn total(r: Window) -> Int { spans.total(r) }",
          "fn span(a: Int, b: Int) -> spans.Window { spans.window(a, b) }",
          "fn kind(n: Int) -> String { spans.bucket(n) }",
          "fn asked() -> (Range, Int) {",
          "    let r = Pick.Widen(-1..1)",
          "    (r, spans.total(r))",
          "}",
        ].join("\n"),
        "util/spans": [
          "pub type Window = Range",
          "pub effect Pick =",
          "    | Widen(around: Range) -> Range",
          "pub fn window(lo: Int, hi: Int) -> Window { lo..hi }",
          "pub fn total(r: Range) -> Int {",
          "    mut sum = 0",
          "    for n in r {",
          "        sum = sum + n",
          "    }",
          "    sum",
          "}",
          "pub fn bucket(n: Int) -> String {",
          "    match n {",
          '        -9..-1 => "negative"',
          '        0 => "zero"',
          '        1..9 => "small"',
          '        _ => "large"',
          "    }",
          "}",
        ].join("\n"),
      }),
    );
    assert.deepStrictEqual(program.effects, ["Pick@util/spans", "Wait"]);
    const r = program.call("span", -5n, 3n);
    assert.ok(r instanceof RangeValue && r.equals(new RangeValue(-5n, 3n)));
    assert.strictEqual(program.call("total", new RangeValue(1n, 100n)), 5050n);
    assert.strictEqual(program.call("total", new RangeValue(1n, 0n)), 0n);
    assert.deepStrictEqual(
      [-5n, 0n, 9n, 10n].map((n) => program.call("kind", n)),
      ["negative", "zero", "small", "large"],
    );
    // The imported effect's request carries a range and a range answers it.
    const s = program.start("asked", [], { capabilities: ["Pick@util/spans"] });
    assert.strictEqual(s.status, "suspended");
    if (s.status !== "suspended") return;
    assert.strictEqual(formatValue(s.request.args), "[-1..1]");
    const done = s.resume(new RangeValue(-2n, 5n));
    assert.ok(done.status === "done" && formatValue(done.value) === "(-2..5, 12)");
  });

  it("resolves one specifier per importer context; one id is one module", async () => {
    const telos = await fresh();
    const asked: Array<string> = [];
    const loaded: Array<string> = [];
    using program = telos.loadModulesSync("main", {
      resolve: (request) => {
        asked.push(`${request.importer ?? "-"}:${request.specifier}`);
        return relative(request);
      },
      load: ({ module }) => {
        loaded.push(module);
        return contextLoad(module);
      },
    });
    assert.strictEqual(formatValue(program.call("main")), '("a", "b", "b")');
    assert.sameMembers(asked, [
      "-:main",
      "main:a/entry",
      "main:b/entry",
      "main:b/helper",
      "a/entry:helper",
      "b/entry:helper",
    ]);
    // `b/helper` from main and `helper` from b/entry resolved to one id: loaded once.
    assert.sameMembers(loaded, ["main", "a/entry", "b/entry", "a/helper", "b/helper"]);
  });

  it("reports refusals at the imports that needed them", async () => {
    const telos = await fresh();
    let thrown: unknown;
    try {
      telos.loadModulesSync("main", {
        resolve: ({ specifier }) =>
          specifier === "secrets"
            ? moduleDenied("outside this sandbox")
            : specifier === "missing"
              ? moduleFailed("not found")
              : specifier,
        load: ({ module }) =>
          module === "main"
            ? {
                origin: "app/main.telos",
                text: "import secrets\nimport missing\nimport broken\nfn main() { 1 }\n",
              }
            : moduleFailed("permission denied"),
      });
    } catch (error) {
      thrown = error;
    }
    const error = failure(thrown);
    assert.strictEqual(error.failure, "module");
    assert.strictEqual(error.code, "module-denied");
    assert.strictEqual(error.origin, "app/main.telos");
    assert.deepStrictEqual(error.loc, { line: 1, col: 8 });
    assert.deepStrictEqual(
      error.diagnostics.map((d) => [d.code, d.origin, d.line]),
      [
        ["module-denied", "app/main.telos", 1],
        ["unresolved-module", "app/main.telos", 2],
        ["module-load-failed", "app/main.telos", 3],
      ],
    );
    assert.include(
      error.diagnostics[2]?.rendered ?? "",
      "cannot load module broken: permission denied",
    );
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("locates errors inside imported modules", async () => {
    const telos = await fresh();
    const load = (lib: string) => () =>
      telos.loadModulesSync(
        "main",
        memoryModules(
          { main: "import util/lib\nfn main() { lib.f() }\n", "util/lib": lib },
          { origin: (path) => `src/${path}.telos` },
        ),
      );
    const syntax = failure(catching(load("pub fn { }\n")));
    assert.strictEqual(syntax.phase, "syntax");
    assert.strictEqual(syntax.origin, "src/util/lib.telos");
    assert.deepStrictEqual(syntax.loc, { line: 1, col: 8 });
    const rejected = failure(catching(load('pub fn f() -> Int { "no" }\n')));
    assert.strictEqual(rejected.code, "type-mismatch");
    assert.strictEqual(rejected.diagnostics[0]?.origin, "src/util/lib.telos");
    // A runtime failure in an imported function names its module too.
    using program = load("pub fn f() -> Int {\n    let z = 0\n    1 / z\n}\n")();
    const runtime = failure(catching(() => program.call("main")));
    assert.strictEqual(runtime.code, "division-by-zero");
    assert.strictEqual(runtime.origin, "src/util/lib.telos");
    assert.deepStrictEqual(runtime.loc, { line: 3, col: 7 });
  });

  it("checks a graph without loading it", async () => {
    const telos = await fresh();
    const check = (main: string) =>
      telos.checkModulesSync("main", memoryModules({ main, util: "pub fn two() -> Int { 2 }" }));
    const verified = check("import util\nfn main() -> Int { util.two() }");
    assert.strictEqual(verified.status, "verified");
    assert.strictEqual(verified.types["main"], "fn() -> Int");
    const wrong = check("import util\nfn main() -> String { util.two() }");
    assert.strictEqual(wrong.status, "rejected");
    assert.deepInclude(wrong.diagnostics[0], {
      origin: "main.telos",
      code: "type-mismatch",
      line: 2,
    });
    const missing = check("import nothing\nfn main() { 1 }");
    assert.strictEqual(missing.status, "rejected");
    assert.strictEqual(missing.diagnostics[0]?.code, "unresolved-module");
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("rejects a loader that answers with a promise or the wrong shape", async () => {
    const telos = await fresh();
    const asyncLoader: ModuleLoader = {
      resolve: async ({ specifier }) => specifier,
      load: async () => ({ origin: "x", text: "" }),
    };
    const promised = catching(() =>
      // @ts-expect-error: an asynchronous loader is not a synchronous one.
      telos.loadModulesSync("main", asyncLoader),
    );
    assert.instanceOf(promised, TelosError);
    assert.include(String(promised), "use loadModules");
    const wrong = catching(() =>
      telos.loadModulesSync("main", {
        resolve: ({ specifier }) => specifier,
        // @ts-expect-error: `load` answers { origin, text }.
        load: () => "fn main() { 1 }",
      }),
    );
    assert.instanceOf(wrong, TelosError);
    assert.include(String(wrong), "load main");
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("limits the graph's size", async () => {
    const telos = await fresh();
    const error = failure(
      catching(() => telos.loadModulesSync("main", directory("counter"), { maxModules: 2 })),
    );
    assert.strictEqual(error.code, "too-many-modules");
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });
});

describe("loadModules", () => {
  it("answers requests concurrently, in whatever order they settle", async () => {
    const telos = await fresh();
    const sync = directory("shapes");
    let inFlight = 0;
    let most = 0;
    const loads: Array<string> = [];
    const delay = async <A>(ms: number, f: () => A): Promise<A> => {
      inFlight += 1;
      most = Math.max(most, inFlight);
      await sleep(ms);
      inFlight -= 1;
      return f();
    };
    using program = await telos.loadModules("main", {
      // The later a request, the sooner it settles.
      resolve: (request) => delay(20 - request.ticket, () => sync.resolve(request)),
      load: (request, { signal }) => {
        assert.isFalse(signal.aborted);
        loads.push(request.module);
        return delay(20 - request.ticket, () => sync.load(request));
      },
    });
    assert.strictEqual(formatValue(program.call("main")), SHAPES.main);
    assert.isAbove(most, 1);
    assert.strictEqual(new Set(loads).size, loads.length);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("keeps importer contexts apart asynchronously", async () => {
    const telos = await fresh();
    using program = await telos.loadModules("main", {
      resolve: async (request) => {
        await sleep(1);
        return relative(request);
      },
      load: async ({ module }) => {
        await sleep(module.length % 3);
        return contextLoad(module);
      },
    });
    assert.strictEqual(formatValue(program.call("main")), '("a", "b", "b")');
  });

  it("honours a concurrency limit", async () => {
    const telos = await fresh();
    const sync = directory("shapes");
    let inFlight = 0;
    let most = 0;
    const slow = async <A>(f: () => A): Promise<A> => {
      inFlight += 1;
      most = Math.max(most, inFlight);
      await sleep(2);
      inFlight -= 1;
      return f();
    };
    using program = await telos.loadModules(
      "main",
      { resolve: (r) => slow(() => sync.resolve(r)), load: (r) => slow(() => sync.load(r)) },
      { concurrency: 1 },
    );
    assert.strictEqual(formatValue(program.call("main")), SHAPES.main);
    assert.strictEqual(most, 1);
  });

  it("a loader's error fails the load as is and aborts the other calls", async () => {
    const telos = await fresh();
    const boom = new Error("disk on fire");
    const signals: Array<AbortSignal> = [];
    const thrown = await telos
      .loadModules("main", {
        resolve: ({ specifier }) => specifier,
        load: async ({ module }, { signal }) => {
          signals.push(signal);
          if (module === "main") return contextLoad(module);
          if (module === "a/entry") throw boom;
          await new Promise((resolve) => signal.addEventListener("abort", resolve));
          return moduleFailed("aborted");
        },
      })
      .catch((error: unknown) => error);
    assert.strictEqual(thrown, boom);
    assert.isTrue(signals.every((s) => s.aborted));
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("an abort signal cancels the load", async () => {
    const telos = await fresh();
    const controller = new AbortController();
    const reason = new Error("navigated away");
    const pending = telos.loadModules(
      "main",
      {
        resolve: ({ specifier }) => specifier,
        load: (_request, { signal }) =>
          new Promise<LoadAnswer>((_resolve, reject) => {
            signal.addEventListener("abort", () => reject(signal.reason));
          }),
      },
      { signal: controller.signal },
    );
    await sleep(1);
    controller.abort(reason);
    assert.strictEqual(await pending.catch((error: unknown) => error), reason);
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    // An aborted signal stops the load before it begins.
    const before = await telos
      .loadModules("main", directory("counter"), { signal: controller.signal })
      .catch((error: unknown) => error);
    assert.strictEqual(before, reason);
  });

  it("reports module errors as loadModulesSync does", async () => {
    const telos = await fresh();
    const thrown = await telos
      .loadModules("main", {
        resolve: async ({ specifier }) => specifier,
        load: async ({ module }) =>
          module === "main"
            ? { origin: "main.telos", text: "import a\nfn main() { a.f() }\n" }
            : module === "a"
              ? { origin: "a.telos", text: "import main\npub fn f() { 1 }\n" }
              : moduleFailed("not found"),
      })
      .catch((error: unknown) => error);
    const error = failure(thrown);
    assert.strictEqual(error.failure, "module");
    assert.strictEqual(error.code, "import-cycle");
  });
});

describe("ModuleGraph (the low-level protocol)", () => {
  it("takes answers in any order and batch, then links", async () => {
    const telos = await fresh();
    const sync = directory("counter");
    using graph = telos.beginModules("main");
    assert.deepStrictEqual(graph.pending, [
      { ticket: 0, kind: "resolve", importer: null, specifier: "main" },
    ]);
    while (graph.pending.length > 0) {
      // Answer the newest request first, one at a time.
      const request = graph.pending.at(-1);
      assert.isDefined(request);
      const answer = request.kind === "resolve" ? sync.resolve(request) : sync.load(request);
      graph.answer([
        typeof answer === "string"
          ? { ticket: request.ticket, module: answer }
          : "text" in answer
            ? { ticket: request.ticket, origin: answer.origin, text: answer.text }
            : { ticket: request.ticket, failed: answer.reason },
      ]);
    }
    const imports = telos.beginModules("main");
    imports.dispose();
    assert.isTrue(imports.closed);
    using program = graph.link();
    assert.isTrue(graph.closed);
    assert.strictEqual(formatValue(program.call("main")), COUNTER.main);
    assert.throws(() => graph.link(), /linked or disposed/);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("refuses an answer to a request that is not outstanding, applying none", async () => {
    const telos = await fresh();
    using graph = telos.beginModules("main");
    const error = failure(
      catching(() =>
        graph.answer([
          { ticket: 0, module: "main" },
          { ticket: 9, module: "other" },
        ]),
      ),
    );
    assert.strictEqual(error.code, "bad-module-answer");
    assert.strictEqual(graph.pending.length, 1);
    assert.strictEqual(graph.pending[0]?.kind, "resolve");
  });
});

class LoaderFailed extends Data.TaggedError("LoaderFailed")<{ readonly module: string }> {}

describe("the Effect API", () => {
  const provide = Effect.provide(TelosWasmEffect.layer(bytes));

  /** The examples' directory loader with Effect answers that take a while. */
  const delayed = (dir: string): TelosWasmEffect.ModuleLoader => {
    const sync = directory(dir);
    return {
      resolve: (request) =>
        Effect.as(Effect.sleep(`${request.ticket % 3} millis`), sync.resolve(request)),
      load: (request) => Effect.map(Effect.sleep("1 millis"), () => sync.load(request)),
    };
  };

  it.live("loadModules is scoped and runs the examples", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      for (const { dir, main } of [COUNTER, SHAPES]) {
        yield* Effect.scoped(
          Effect.gen(function* () {
            const program = yield* TelosWasmEffect.loadModules("main", delayed(dir));
            const value = yield* TelosWasmEffect.call(program, "main");
            assert.strictEqual(formatValue(value), main);
            assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
          }),
        );
      }
      // Effect handlers run a workflow from a module graph like any program.
      yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.loadModules(
            "main",
            TelosWasmEffect.syncLoader(
              memoryModules({
                main: "import ask {Ask, twice}\nfn main() requires Ask { twice() }\n",
                ask: "pub effect Ask =\n    | Number -> Int\npub fn twice() requires Ask { Ask.Number + Ask.Number }\n",
              }),
            ),
          );
          let n = 0n;
          const value = yield* TelosWasmEffect.run(program, "main", [], {
            "Ask@ask": { Number: () => Effect.sync(() => (n += 1n)) },
          });
          assert.strictEqual(value, 3n);
        }),
      );
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(provide),
  );

  it.live("module errors are typed; a loader's failure is its own", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      const refused = yield* Effect.flip(
        Effect.scoped(
          TelosWasmEffect.loadModules("main", {
            resolve: ({ specifier }) =>
              Effect.succeed(specifier === "main" ? specifier : TelosWasmEffect.moduleDenied("no")),
            load: () =>
              Effect.succeed({ origin: "main.telos", text: "import other\nfn main() { 1 }\n" }),
          }),
        ),
      );
      assert.strictEqual(refused._tag, "TelosSyntaxError");
      assert.include(refused.message, "cannot resolve module other: no");
      const failed = yield* Effect.flip(
        Effect.scoped(
          TelosWasmEffect.loadModules("main", {
            ...delayed("counter"),
            load: ({ module }) =>
              module === "main"
                ? delayed("counter").load({ kind: "load", ticket: 1, module })
                : Effect.fail(new LoaderFailed({ module })),
          }),
        ),
      );
      assert.strictEqual(failed._tag, "LoaderFailed");
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(provide),
  );

  it.live("interrupting a load interrupts the loader and frees the graph", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      let interrupted = 0;
      const fiber = yield* Effect.forkChild(
        Effect.scoped(
          TelosWasmEffect.loadModules("main", {
            resolve: ({ specifier }) => Effect.succeed(specifier),
            load: () =>
              Effect.onInterrupt(Effect.never, () => Effect.sync(() => (interrupted += 1))),
          }),
        ),
      );
      yield* Effect.sleep("5 millis");
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 1 });
      yield* Fiber.interrupt(fiber);
      assert.strictEqual(interrupted, 1);
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(provide),
  );

  it.live("honours a concurrency limit", () =>
    Effect.gen(function* () {
      let inFlight = 0;
      let most = 0;
      const sync = directory("shapes");
      const slow = <A>(f: () => A) =>
        Effect.acquireUseRelease(
          Effect.sync(() => {
            inFlight += 1;
            most = Math.max(most, inFlight);
          }),
          () => Effect.as(Effect.sleep("1 millis"), f()),
          () => Effect.sync(() => (inFlight -= 1)),
        );
      const value = yield* Effect.scoped(
        Effect.flatMap(
          TelosWasmEffect.loadModules(
            "main",
            { resolve: (r) => slow(() => sync.resolve(r)), load: (r) => slow(() => sync.load(r)) },
            { concurrency: 2 },
          ),
          (program) => TelosWasmEffect.call(program, "main"),
        ),
      );
      assert.strictEqual(formatValue(value), SHAPES.main);
      assert.strictEqual(most, 2);
    }).pipe(provide),
  );
});

function catching(f: () => unknown): unknown {
  try {
    f();
  } catch (error) {
    return error;
  }
  assert.fail("expected a throw");
}

describe("the bundled standard library", () => {
  const STD = new URL("../lib/std/", import.meta.url);
  const MAIN = [
    "import std/option",
    "import std/result",
    "import std/iterate {first}",
    "import std/int {pow, NegativeExponent}",
    "",
    "fn map() -> Int { 0 }",
    "",
    "fn main() {",
    "    let e = match pow(2, -1) {",
    "        Ok(value) => value",
    "        Err(NegativeExponent(n)) => n",
    "    }",
    "    (option.map(first([1, 2]), fn(x: Int) { x * 10 }), result.map(pow(3, 2), fn(x: Int) { x + 1 }), e, pow(2, -2))",
    "}",
  ].join("\n");
  const EXPECTED = "(Some(10), Ok(10), -1, Err(NegativeExponent(-2)))";

  /** A loader that knows only `main` and records what it was asked. */
  const recording = (asked: Array<string>): SyncModuleLoader => ({
    resolve: ({ importer, specifier }) => {
      asked.push(`resolve ${specifier}`);
      return importer === null ? specifier : moduleFailed("not here");
    },
    load: ({ module }) => {
      asked.push(`load ${module}`);
      return { origin: "main.telos", text: MAIN };
    },
  });

  it("runs a case of std/test with more assertions than there may be frames", async () => {
    const telos = await fresh();
    const program = telos.loadModulesSync(
      "main",
      memoryModules({
        main: `import std/test {expect_equal, run, suite, test}
fn main() {
    run([suite("numbers", [test("doubling") {
        for i in 1..1000 { expect_equal(i + i, 2 * i) }
    }])])
}`,
      }),
    );
    const s = program.open("main", [], { limits: { maxFrames: 200 } }).run();
    assert.strictEqual(s.status, "done");
    if (s.status === "done") {
      assert.strictEqual(formatValue(s.value), 'Ok("1 passed, 0 failed, 0 skipped, 1 total")');
    }
  });

  it("loads std/ from the module, never from the loader", async () => {
    const telos = await fresh();
    const asked: Array<string> = [];
    using program = telos.loadModulesSync("main", recording(asked));
    assert.strictEqual(formatValue(program.call("main")), EXPECTED);
    assert.deepStrictEqual(asked, ["resolve main", "load main"]);
    assert.includeMembers([...program.modules], ["std/option", "std/int", "main"]);
    const async: Array<string> = [];
    using loaded = await telos.loadModules("main", recording(async));
    assert.strictEqual(formatValue(loaded.call("main")), EXPECTED);
    assert.deepStrictEqual(async, ["resolve main", "load main"]);
  });

  it("answers an import of the whole library itself, and loads what it names", async () => {
    const telos = await fresh();
    const asked: Array<string> = [];
    const main = "import std\n\nfn main() { std.list.length([1, 2]) }";
    using program = telos.loadModulesSync("main", {
      resolve: ({ specifier }) => {
        asked.push(specifier);
        return specifier;
      },
      load: () => ({ origin: "main.telos", text: main }),
    });
    assert.strictEqual(formatValue(program.call("main")), "2");
    assert.deepStrictEqual(asked, ["main"]);
    assert.include([...program.modules], "std/list");
    assert.notInclude([...program.modules], "std/json");
  });

  it("reserves std/: no other std path resolves, and the loader cannot shadow one", async () => {
    const telos = await fresh();
    const shadow = memoryModules({
      main: "import std/option\nimport std/extra\nfn main() { option.unwrap_or(None, 1) }",
      "std/option": "pub fn unwrap_or(o: Int, d: Int) -> Int { 99 }",
      "std/extra": "pub fn x() { 1 }",
    });
    const error = catching(() => telos.loadModulesSync("main", shadow));
    assert.instanceOf(error, TelosWasmError);
    assert.strictEqual(error.failure, "module");
    assert.deepStrictEqual(
      error.diagnostics.map((d) => [d.code, d.origin]),
      [["unresolved-module", "main.telos"]],
    );
    assert.include(error.diagnostics[0]?.message ?? "", "std/extra is not a standard module");
    using program = telos.loadModulesSync(
      "main",
      memoryModules({
        main: "import std/option\nfn main() { option.unwrap_or(None, 1) }",
        "std/option": "pub fn unwrap_or(o: Int, d: Int) -> Int { 99 }",
      }),
    );
    assert.strictEqual(formatValue(program.call("main")), "1");
  });

  it("lists the bundled sources, the same text as lib/std/ in the repository", async () => {
    const telos = await fresh();
    const library = telos.standardLibrary();
    assert.strictEqual(library.version, "0.4.0");
    const paths = library.modules.map((m) => m.path);
    assert.deepStrictEqual(paths, [
      "std/cache",
      "std/cli",
      "std/codec",
      "std/display",
      "std/equal",
      "std/inbox",
      "std/int",
      "std/iterate",
      "std/json",
      "std/list",
      "std/module",
      "std/option",
      "std/pair",
      "std/property",
      "std/protocol",
      "std/remote",
      "std/result",
      "std/schedule",
      "std/string",
      "std/task",
      "std/test",
      "std/workflow",
    ]);
    for (const m of library.modules) {
      assert.strictEqual(m.origin, `${m.path}.telos`);
      if (m.path === "std/module") continue;
      const file = new URL(`${m.path.slice("std/".length)}.telos`, STD);
      assert.strictEqual(m.source, readFileSync(file, "utf8"), m.path);
    }
  });

  it.effect("loads std/ through the Effect API", () =>
    Effect.gen(function* () {
      const asked: Array<string> = [];
      const value = yield* Effect.scoped(
        Effect.flatMap(
          TelosWasmEffect.loadModules("main", TelosWasmEffect.syncLoader(recording(asked))),
          (program) => TelosWasmEffect.call(program, "main"),
        ),
      );
      assert.strictEqual(formatValue(value), EXPECTED);
      assert.deepStrictEqual(asked, ["resolve main", "load main"]);
    }).pipe(Effect.provide(TelosWasmEffect.layer(bytes))),
  );
});
