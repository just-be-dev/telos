// Programs compiled to JavaScript through "telos-js/compiled": what `telos compile --js` writes
// behind the same `Program`, next to the same source on the Wasm module.
// That compiled programs do what the runtime does is blood/tools/check_js.py's to check.

import { assert, describe, it } from "@effect/vitest";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Fiber from "effect/Fiber";
import { afterAll } from "vitest";
import { compiled } from "telos-js/compiled";
import {
  RecordValue,
  TelosWasm,
  TelosWasmError,
  Tuple,
  UNIT,
  Variant,
  err,
  errorValue,
  formatValue,
  memoryModules,
  ok,
  some,
  type Program,
  type TracedSpan,
} from "telos-js/wasm";
import * as Telos from "telos-js/wasm/effect";
import { readWasm } from "telos-js/wasm/node";
import { TELOS } from "../scripts/telos-command.ts";

const SOURCE = `
import std/machine {Machine}

error Closed(shop: String)

type Door = Open | Ajar(Int)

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

fn main() -> Result<Int, Closed> requires Store {
    ({
        let tea = Prices.Of("tea")!
        let milk = Prices.Of("milk")!
        Ok(tea + milk)
    }) given Cached
}

fn both() -> Int requires Store {
    Task.scope(fn {
        let a = Task.Fork(fn { Store.Read("a") })
        let b = Task.Fork(fn { Store.Read("b") })
        a.Join * 10 + b.Join
    })!
}

effect Lamp = Press -> Int

fn pressed<A>(n: Int, request: Effect<Lamp, A>) -> (Int, A) {
    match request {
        Lamp.Press => (n + 1, n)
    }
}

fn lamps() {
    let shared = actor(Machine<Lamp>(0, pressed), fn { Lamp.Press })
    let own = { Lamp.Press } given Machine<Lamp>(0, pressed)
    (shared, own)
}

effect Clock =
    | Time(n: Int) -> Int
    | Timer(n: Int) -> Int

impl Stored for Clock {
    Time(n) => Store.Read("a") + n
    Timer(n) => Store.Read("b") * n
}

fn clocks() requires Store {
    ({ (Clock.Time(1), Clock.Timer(2)) }) given Stored
}

fn held() requires Store {
    bracket(fn { 1 }, fn(_) { Store.Log("released") }, fn(n) { Store.Read("held") + n })
}

fn acquiring() requires Store {
    Task.scope(fn {
        let a = Task.Fork(fn { bracket(fn { Store.Read("a") }, fn(_) { () }, fn(n) { n }) })
        let b = Task.Fork(fn { Store.Read("b") })
        a.Join + b.Join
    })!
}

fn shapes(n: Int, x: Float, door: Door, at: { x: Int, y: Int }, name: String?) {
    (n * 2, x, door, { ..at, x: at.y }, [name], 1..n)
}

fn __proto__() -> Int {
    7
}

type Chain = | End | Link(Int, Chain)

fn chain(n: Int) -> Chain {
    mut out: Chain = End
    for i in 1..n {
        out = Link(i, out)
    }
    out
}

fn crowd(n: Int) -> String {
    let r = Task.scope(fn {
        let (gate, open) = Task.Delegate
        for i in 1..n {
            Task.Fork(fn { gate.Join })
        }
        Task.Fork(fn {
            let _ = open(1)
        })
        gate.Join
    })
    "{r}"
}

impl Divided for Clock {
    Time(n) => 10 / n
    Timer(n) => 10 % n
}

fn divided() -> Int {
    Clock.Time(0) given Divided
}

effect Named = toString(n: Int) -> String

fn named() -> String requires Named {
    Named.toString(3)
}

fn half(n: Int) -> Int {
    10 / n
}

fn spin() {
    while true {
    }
}

effect Cost<T> =
    | Of(value: T) -> Int

impl Cost<Int> requires Store {
    Of(n) => Store.Read("a") * n
}

impl<T> Cost<List<T>> requires Cost<T> {
    Of(items) => {
        mut sum = 0
        for item in items { sum += Cost.Of(item) }
        sum
    }
}

impl<A, B> Cost<(A, B)> requires { Cost<A>, Cost<B> } {
    Of((a, b)) => Cost.Of(a) + Cost.Of(b)
}

fn costs() requires Store {
    let some = Cost.Of(([1, 2], [(3, [4])]))
    let more = Cost.Of([([1], [(2, [3])])])
    (some, more)
}

effect Given<T> = Next -> T

fn sure() {
    let next: Result<Int, Never> = Given.Next
    match next { Ok(n) => n }
}

effect Shelf =
    | At(i: Int) -> { price: Int }
    | Put(i: Int, item: { price: Int }) -> ()

impl Shelves(count: Int) for Shelf {
    mut items = List.filled(count, { price: 1 })
    At(i) => items[i]
    Put(i, item) => {
        items[i] = item
    }
}

effect Setting<T> = Get(name: String) -> T

fn settings<A, B>(a: String, b: String) -> (A, B) requires { Setting<A>, Setting<B> } {
    let second = Setting<B>.Get(b)
    (Setting<A>.Get(a), second)
}

fn configured() -> (Int, String) requires { Setting<String>, Setting<Int> } {
    settings("size", "name")
}

fn restock(count: Int, times: Int) {
    {
        for i in 1..times {
            Shelf.Put(i, { price: Shelf.At(i - 1).price + 1 })
        }
        Shelf.At(times)
    } given Shelves(count)
}
`;

const folder = mkdtempSync(join(tmpdir(), "telos-compiled-"));
afterAll(() => rmSync(folder, { recursive: true }));

const compile = async (name: string, ...flags: Array<string>): Promise<Program> => {
  const source = join(folder, "app.telos");
  const out = join(folder, name);
  writeFileSync(source, SOURCE);
  execFileSync(TELOS, ["compile", "--js", ...flags, "--out", out, source]);
  return compiled(await import(pathToFileURL(out).href));
};
const program = await compile("app.mjs");
const reference = (
  await TelosWasm.instantiate(readWasm(process.env["TELOS_WASM"]))
).loadModulesSync("app", memoryModules({ app: SOURCE }));

/** What `f` gives, or how it fails, of the compiled program; it has to be what the module says. */
const same = (f: (p: Program) => unknown): unknown => {
  const attempt = (p: Program) => {
    try {
      return f(p);
    } catch (error) {
      if (!(error instanceof TelosWasmError)) throw error;
      return { kind: error.kind, code: error.code, reason: error.reason, loc: error.loc };
    }
  };
  const got = attempt(program);
  assert.deepStrictEqual(got, attempt(reference));
  return got;
};

const reads = (milk: bigint) => ({
  Store: {
    Read: async (key: unknown) => (key === "tea" || key === "a" ? 3n : milk),
    Log: () => UNIT,
  },
});

describe("a compiled program", () => {
  it("describes itself as the module does", () => {
    same((p) => [p.effects, p.functions, p.signature("main"), p.signature("shapes")]);
    assert.throws(() => program.contract(), /contract/);
  });

  it("takes and gives the host's values", () => {
    const door = new Variant("Door", "Ajar", [2n]);
    const at = new RecordValue({ x: 1n, y: 2n });
    const v = same((p) => p.call("shapes", 2n ** 60n, 1.5, door, at, some("a")));
    assert.instanceOf(v, Tuple);
    const text = `(${2n ** 61n}, 1.5, Ajar(2), { x: 2, y: 2 }, [Some("a")], 1..${2n ** 60n})`;
    assert.strictEqual(formatValue(v), text);
    same((p) => p.call("shapes", 1n, 2n, door, at, some("a")));
    same((p) => p.call("shapes", 1n));
    for (const p of [program, reference]) {
      assert.throws(() => p.call("shapes", 1n, 1.5, door, at, some("a\ud83d")), /surrogate/);
    }
    same((p) => p.call("missing"));
    same((p) => p.call("main"));
  });

  it("writes a value however deep it is", async () => {
    const { display }: { display: (v: unknown) => string } = await import(
      pathToFileURL(join(folder, "app.mjs")).href
    );
    const text = `Link(${Array.from({ length: 20000 }, (_, i) => 20000 - i).join(", Link(")}, End${")".repeat(20000)}`;
    const v = program.call("chain", 20000n);
    assert.strictEqual(formatValue(v), text);
    assert.strictEqual(display(v), text);
  });

  it("wakes any number of tasks at once", () => {
    assert.strictEqual(program.call("crowd", 150000n), "Ok(1)");
  });

  it("changes a list in place also when a record was read out of it", () => {
    // Each copy of a list's items is a slice().
    let copied = 0;
    const { slice } = Array.prototype;
    Array.prototype.slice = function (...range) {
      copied += this.length;
      return slice.apply(this, range);
    };
    try {
      const last = program.call("restock", 5000n, 1000n);
      assert.strictEqual(formatValue(last), "{ price: 1001 }");
    } finally {
      Array.prototype.slice = slice;
    }
    assert.isBelow(copied, 20000);
  });

  it("has an entry whose name JavaScript objects use", () => {
    assert.strictEqual(
      same((p) => p.call("__proto__")),
      7n,
    );
    assert.include(program.functions, "__proto__");
  });

  it("says where a defect is", () => {
    const failed = same((p) => p.call("half", 0n));
    assert.deepInclude(failed, { kind: "runtime", code: "division-by-zero" });
    assert.nestedProperty(failed, "loc.line");
  });

  it("asks the host, one task beside the other", async () => {
    for (const p of [program, reference]) {
      assert.strictEqual(formatValue(await p.run("main", [], reads(2n))), "Ok(5)");
      assert.strictEqual(formatValue(await p.run("main", [], reads(-1n))), 'Err(Closed("milk"))');
      assert.strictEqual(await p.run("both", [], reads(4n)), 34n);
    }
  });

  it("says at which types an effect is asked, and takes no answer of another", () => {
    same((p) => {
      const execution = p.open("configured", [], { capabilities: ["Setting"] });
      const asked: Array<unknown> = [];
      let step = execution.run();
      while (step.status === "suspended") {
        const { token, request } = step;
        asked.push(request);
        const int = request.types?.[0] === "Int";
        assert.throws(() => execution.complete(token, int ? "x" : 1n), /answer to Setting\.Get/);
        execution.complete(token, int ? 7n : "ada");
        step = execution.run();
      }
      assert.deepStrictEqual(asked, [
        { effect: "Setting", types: ["String"], op: "Get", args: ["name"] },
        { effect: "Setting", types: ["Int"], op: "Get", args: ["size"] },
      ]);
      return step;
    });
  });

  it("tells an operation from one whose name has an r more", async () => {
    for (const p of [program, reference]) {
      assert.strictEqual(formatValue(await p.run("clocks", [], reads(4n))), "Ok((4, 8))");
    }
  });

  it("waits inside what a call needs of generic effects, and fails there", async () => {
    for (const p of [program, reference]) {
      assert.strictEqual(formatValue(await p.run("costs", [], reads(4n))), "(30, 18)");
      let asked = 0;
      const Read = async () => {
        if (++asked === 3) throw new Error("no more");
        return 1n;
      };
      const failed = p.run("costs", [], { Store: { ...reads(4n).Store, Read } });
      await failed.then(
        () => assert.fail("it can't answer"),
        (error) => assert.strictEqual(String(error), "Error: no more"),
      );
    }
  });

  it("takes no error in an answer whose type has none", async () => {
    for (const p of [program, reference]) {
      assert.strictEqual(await p.run("sure", [], { Given: { Next: () => ok(3n) } }), 3n);
      const closed = err(errorValue("Closed", "tea"));
      const refused = p.run("sure", [], { Given: { Next: () => closed } });
      await refused.then(
        () => assert.fail("no arm takes it"),
        (error) =>
          assert.match(String(error), /Expected an error of Never for answer to Given.Next/),
      );
    }
  });

  it("tells a tracer the same", async () => {
    const told = async (p: Program) => {
      const lines: Array<unknown> = [];
      p.traceWith({
        values: true,
        start: (span: TracedSpan, parent: number | undefined) => {
          lines.push([span, parent]);
          return span.id;
        },
        end: (id, end) => lines.push([id, end]),
      });
      await p.run("main", [], reads(-1n));
      await p.run("both", [], reads(4n));
      await p.run("lamps", [], {});
      await p.run("costs", [], reads(4n));
      assert.throws(() => p.call("divided"), /[Dd]ivi/);
      p.traceWith(undefined);
      return lines;
    };
    const lines = await told(program);
    assert.isAbove(lines.length, 10);
    assert.deepStrictEqual(lines, await told(reference));
  });

  it("runs without telos-js, and takes no method that every object has for a handler", async () => {
    const own = (await import(pathToFileURL(join(folder, "app.mjs")).href)).default;
    const missing = await own.run("named", [], { Named: {} }).catch(String);
    assert.match(missing, /Host provides Named but has no function for Named.toString/);
    const answered = await own.run("named", [], { Named: { toString: () => "three" } });
    assert.strictEqual(answered, "three");
  });

  it("runs as an Effect, and releases when that is interrupted", async () => {
    const logged: Array<unknown> = [];
    const store = {
      Log: (text: unknown) => Effect.sync(() => logged.push(text)).pipe(Effect.as(UNIT)),
    };
    const { answer, exit } = await Effect.runPromise(
      Effect.gen(function* () {
        const handlers = { Store: { ...store, Read: () => Effect.succeed(2n) } };
        const answer = yield* Telos.run(program, "main", [], handlers);
        const waiting = { Store: { ...store, Read: () => Effect.never } };
        const fiber = yield* Effect.forkChild(Telos.run(program, "held", [], waiting));
        yield* Effect.yieldNow;
        yield* Fiber.interrupt(fiber);
        return { answer, exit: yield* Fiber.await(fiber) };
      }),
    );
    assert.strictEqual(formatValue(answer), "Ok(4)");
    assert.isTrue(Exit.isFailure(exit));
    assert.deepStrictEqual(logged, ["released"]);
  });

  it("says that a request was cancelled, also after another one was", () => {
    for (const p of [program, reference]) {
      const run = p.open("acquiring", [], { capabilities: ["Store"] });
      run.step();
      const [a, b] = run.outstanding().map((o) => o.token);
      if (a === undefined || b === undefined) assert.fail("two tasks should wait");
      assert.strictEqual(run.beginCancel(b), "unwinding");
      assert.strictEqual(run.beginCancel(a, { failed: true }), "unwinding");
      for (const token of [a, b]) assert.throws(() => run.complete(token, 1n), /already cancelled/);
      run.dispose();
    }
  });

  it("refuses a memory limit, which it could not hold to", () => {
    const limits = { maxBytes: 1 << 20 };
    assert.throws(() => program.open("lamps", [], { limits }), /no limit on memory/);
    assert.strictEqual(reference.open("lamps", [], { limits }).run().status, "done");
  });

  it("pauses when its steps are used up, if it counts them", async () => {
    const metered = await compile("metered.mjs", "--metered");
    const run = metered.open("spin", []);
    assert.deepStrictEqual(run.step(1000), { status: "paused" });
    assert.deepStrictEqual(run.step(1000n), { status: "paused" });
    run.dispose();
    assert.throws(() => program.open("spin", []).step(1000), /--metered/);
  });
});
