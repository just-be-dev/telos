// The Telos runtime through WebAssembly: the module built by scripts/build-wasm.sh
// (the global setup builds it), instantiated for real, with no TypeScript fallback.
//
// 1. The recorded protocol transcript (test/fixtures/wasm/protocol.jsonl, first made by
//    the Rust build, re-recorded by `mise run wasm:bless`: the eval corpus, approval, ATM, a checkers game, the load gates, budgets, tokens, cancellation, limits and
//    malformed input) is replayed against the module, byte for byte.
// 2. The JS adapter (src/wasm/runtime.ts) and the Effect API (src/wasm/effect.ts).

import { readFileSync } from "node:fs";
import { assert, describe, expect, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Fiber from "effect/Fiber";
import * as TelosWasmEffect from "telos-js/wasm/effect";
import { loadTelosWasm, readWasm } from "telos-js/wasm/node";
import {
  ABI_VERSION,
  Opaque,
  RangeValue,
  TelosError,
  TelosWasm,
  TelosWasmError,
  Tuple,
  UNIT,
  Variant,
  decodeValue,
  encodeValue,
  err,
  errorValue,
  formatFloat,
  formatValue,
  ok,
  some,
  type Cancelled,
  type State,
  type Value,
} from "telos-js/wasm";

const example = (path: string): string =>
  readFileSync(new URL(`../examples/${path}`, import.meta.url), "utf8");
const APPROVAL = example("approval.telos");
const ATM = example("atm.telos");

const wasmPath = process.env["TELOS_WASM"];
const bytes = readWasm(wasmPath);
const fresh = (): Promise<TelosWasm> => TelosWasm.instantiate(bytes);

/** A run whose release asks the host (`Log.Ev("rel")`) while its body waits on `Ask`. */
const GUARDED = [
  "effect Log =",
  "    | Ev(label: String) -> Unit",
  "effect Ask =",
  "    | Question -> Int",
  "fn guarded() -> Int requires { Log, Ask } {",
  '    bracket(fn { Log.Ev("acq") }, fn(_) { Log.Ev("rel") }, fn(_) { Ask.Question })',
  "}",
].join("\n");

interface Exchange {
  readonly op: string;
  readonly request: string;
  readonly response: string;
}

const transcript: ReadonlyArray<Exchange> = readFileSync(
  new URL("./fixtures/wasm/protocol.jsonl", import.meta.url),
  "utf8",
)
  .split("\n")
  .filter((line) => line.length > 0)
  .map((line): Exchange => JSON.parse(line));

const exported = (module: WebAssembly.Module): Set<string> =>
  new Set(WebAssembly.Module.exports(module).map((e) => e.name));

describe("the module", () => {
  it("imports nothing and exports the documented operations", () => {
    const module = new WebAssembly.Module(bytes);
    assert.deepStrictEqual(WebAssembly.Module.imports(module), []);
    const names = exported(module);
    for (const op of [
      "abi_version",
      "input",
      "output",
      "load",
      "check",
      "outline",
      "std",
      "signature",
      "contract",
      "call",
      "start",
      "step",
      "pending",
      "outstanding",
      "complete",
      "complete_together",
      "cancel",
      "abandon",
      "drop_program",
      "drop_execution",
      "graph_begin",
      "graph_answer",
      "graph_link",
      "graph_drop",
      "stats",
    ]) {
      assert.isTrue(names.has(`telos_${op}`), op);
    }
    assert.isTrue(names.has("memory"));
  });

  // Replays every exchange of protocol.jsonl (loads and checks of the examples, the
  // checkers game, the eval corpus): ~2.5 s of CPU-bound work, which passes 5 s when
  // the machine is busy. A wrong answer is still reported by the mismatch list.
  it("replays the recorded protocol transcript byte for byte", { timeout: 30_000 }, async () => {
    const telos = await fresh();
    const names = exported(new WebAssembly.Module(bytes));
    let replayed = 0;
    const mismatches: Array<string> = [];
    for (const [i, { op, request, response }] of transcript.entries()) {
      // An unknown operation is a native-only case: the module has no such export.
      if (!names.has(`telos_${op}`)) {
        assert.strictEqual(op, "frobnicate");
        continue;
      }
      const actual = telos.raw(op, request);
      if (actual !== response && mismatches.length < 5) {
        mismatches.push(
          `line ${i + 1} ${op} ${request.slice(0, 120)}\n  recorded ${response.slice(0, 300)}\n  wasm     ${actual.slice(0, 300)}`,
        );
      }
      replayed += 1;
    }
    assert.deepStrictEqual(mismatches, []);
    assert.strictEqual(replayed, transcript.length - 1);
    // The transcript frees everything it made.
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("the transcript covers the eval corpus and the examples", () => {
    const loads = transcript.filter((e) => e.op === "load");
    assert.isAbove(loads.length, 150);
    const sources = loads.map((e) => e.request);
    for (const name of ["approval.telos", "atm.telos", "checkers.telos", "recovery.telos"]) {
      assert.isTrue(
        sources.some((s) => s.includes(`"name":"${name}"`)),
        name,
      );
    }
    const ops = new Set(transcript.map((e) => e.op));
    for (const op of [
      "call",
      "start",
      "step",
      "pending",
      "complete",
      "cancel",
      "signature",
      "check",
    ]) {
      assert.isTrue(ops.has(op), op);
    }
  });

  it("refuses a request that is not UTF-8 and keeps working", async () => {
    const telos = await fresh();
    const response: { error?: { code: string } } = JSON.parse(
      telos.raw("load", new Uint8Array([0x7b, 0xff, 0x7d])),
    );
    assert.strictEqual(response.error?.code, "malformed-request");
    assert.strictEqual(formatValue(telos.load(APPROVAL).call("main")), "((10, 11), (12, 13))");
  });

  it("specializes packed requests and infers variant prerequisites", async () => {
    const telos = await fresh();
    const program = telos.load(example("conditional-rows.telos"));
    assert.strictEqual(formatValue(program.call("main")), '("Message(hello)", "2")');
    assert.strictEqual(
      formatValue(program.call("callbacks")),
      '(["Count(1)", "Message(ok)"], ("Count(2)", "Ready(yes)"))',
    );
  });

  it("instances are independent and check the protocol version", async () => {
    const a = await fresh();
    const b = TelosWasm.instantiateSync(bytes);
    a.load(APPROVAL);
    assert.deepStrictEqual(b.stats(), { programs: 0, executions: 0, graphs: 0 });
    assert.strictEqual(ABI_VERSION, 5);
    await expect(loadTelosWasm(new URL("file:///nonexistent/telos.wasm"))).rejects.toThrow(
      /mise run build:wasm/,
    );
  });
});

describe("the JS adapter", () => {
  it("loads and calls", async () => {
    const telos = await fresh();
    const program = telos.load(APPROVAL, { name: "approval.telos" });
    assert.includeMembers([...program.functions], ["main", "ticket_review"]);
    assert.includeMembers([...program.effects], ["Approval", "Counter"]);
    const answer = program.call("main");
    assert.strictEqual(formatValue(answer), "((10, 11), (12, 13))");
    assert.deepStrictEqual(program.signature("ticket_review"), {
      name: "ticket_review",
      params: ["text"],
      workflow: true,
      requirements: ["Approval"],
    });
    const contract = program.contract(["ticket_review"]);
    assert.strictEqual(contract.contract, "telos.host-contract");
    assert.strictEqual(contract.version, 1);
    assert.deepStrictEqual(
      contract.entries.map((e) => [e.name, e.start, e.requires]),
      [["ticket_review", "start", ["Approval"]]],
    );
    assert.includeMembers(Object.keys(contract.effects), ["Approval"]);
    assert.includeMembers(
      program.contract().entries.map((e) => e.name),
      ["main", "ticket_review"],
    );
    assert.throws(() => program.contract(["nope"]), /no function nope/);
    program.dispose();
    assert.throws(() => program.call("main"), /disposed/);
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("passes values exactly: BigInt, strings, tuples, variants", async () => {
    const telos = await fresh();
    const program = telos.load(
      [
        "error Oops",
        "fn double(n: Int) -> Int { n * 2 }",
        "fn echo(s: String) -> String { s }",
        "fn swap(p: (Int, Bool)) -> (Bool, Int) {",
        "    match p {",
        "        (n, b) => (b, n)",
        "    }",
        "}",
        "fn pick(r: Result<Int, Oops>) -> Int {",
        "    match r {",
        "        Ok(n) => n",
        "        Err(_) => 0",
        "    }",
        "}",
        "fn fails() -> Result<Int, Oops> { Err(Oops) }",
        "fn closure() { fn(x: Int) { x } }",
        "fn nothing() { () }",
        "fn id(x) { x }",
      ].join("\n"),
    );
    const big = -(2n ** 200n) + 1n;
    assert.strictEqual(program.call("double", big), big * 2n);
    const text = 'héllo \u{1F600} \u2028 "q" \\ \u0000';
    assert.strictEqual(program.call("echo", text), text);
    const swapped = program.call("swap", new Tuple([7n, true]));
    assert.instanceOf(swapped, Tuple);
    assert.strictEqual(formatValue(swapped), "(true, 7)");
    assert.strictEqual(program.call("pick", ok(5n)), 5n);
    assert.strictEqual(program.call("pick", err(errorValue("Oops"))), 0n);
    const failed = program.call("fails");
    assert.instanceOf(failed, Variant);
    assert.strictEqual(formatValue(failed), "Err(Oops)");
    assert.instanceOf(program.call("closure"), Opaque);
    assert.strictEqual(program.call("nothing"), UNIT);
    // A JS number is a Float, not an Int: the runtime refuses it, nothing is rounded.
    assert.throws(
      () => program.call("double", 2),
      /Expected Int for argument n of double, got 2\.0/,
    );
    // An opaque value cannot go back in.
    assert.throws(() => program.call("id", program.call("closure")), /opaque/);
    assert.throws(() => program.call("id", { a: 1 }), /Telos has no type for a JS object/);
    // eslint-disable-next-line no-sparse-arrays
    assert.throws(() => program.call("id", [1n, , 2n]), /Telos has no type for undefined/);
  });

  // Provisional: audit decisions P6 (List) and P9 (Float).
  it("passes Float as a JS number and List as a JS array, typed", async () => {
    const telos = await fresh();
    const program = telos.load(
      [
        "fn same(x: Float) -> Float { x }",
        "fn mean(items: List<Float>) -> Float {",
        "    mut total = 0.0",
        "    mut count = 0.0",
        "    for x in items {",
        "        total = total + x",
        "        count = count + 1.0",
        "    }",
        "    total / count",
        "}",
        "fn halves(items: List<Int>) -> List<Int> { List.map(items, fn(n) { n / 2 }) }",
        "fn pairs(items: List<(Int, Float)>) -> List<(Int, Float)> { items }",
        "fn id(x) { x }",
      ].join("\n"),
    );
    for (const x of [0, 0.1, 1e16, 1e21, -2.5e-7, 123456.789, Number.MAX_VALUE, 5e-324]) {
      assert.strictEqual(program.call("same", x), x);
    }
    assert.ok(Object.is(program.call("same", -0), -0));
    assert.strictEqual(program.call("mean", [1, 2.5, -0.5]), 1);
    const halves = program.call("halves", [10n, 2n ** 100n + 1n]);
    assert.deepStrictEqual(halves, [5n, 2n ** 99n]);
    assert.ok(Object.isFrozen(halves));
    assert.deepStrictEqual(program.call("halves", []), []);
    const pairs = program.call("pairs", [new Tuple([1n, 1.5])]);
    assert.strictEqual(formatValue(pairs), "[(1, 1.5)]");
    assert.strictEqual(
      formatValue(program.call("id", [[], [1, -0], ok(2n)])),
      "[[], [1.0, -0.0], Ok(2)]",
    );
    // Typed both ways: an Int is not a Float, list items are checked, finite only.
    assert.throws(() => program.call("same", 1n), /Expected Float for argument x of same, got 1/);
    assert.throws(() => program.call("mean", [1n]), /Expected Float/);
    assert.throws(() => program.call("mean", new Tuple([1, 2])), /Expected a List/);
    assert.throws(() => program.call("halves", [1]), /Expected Int .* got 1\.0/);
    for (const x of [Number.NaN, Infinity, -Infinity]) {
      assert.throws(() => program.call("same", x), /A Float must be finite/);
    }
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  // Spec §2.3.7: a Range crosses as its two bounds, decimal strings both ways.
  it("passes Range as a RangeValue with exact BigInt bounds", async () => {
    const telos = await fresh();
    const program = telos.load(
      [
        "effect Pick =",
        "    | Span(around: Range) -> Range",
        "fn span(a: Int, b: Int) -> Range { a..b }",
        "fn total(r: Range) -> Int {",
        "    mut t = 0",
        "    for n in r {",
        "        t = t + n",
        "    }",
        "    t",
        "}",
        "fn same(a: Range, b: Range) -> Bool { a == b }",
        "fn id(x) { x }",
        "fn asked() -> (Range, Int) requires Pick {",
        "    let r = Pick.Span(-1..1)",
        "    (r, total(r))",
        "}",
      ].join("\n"),
    );
    const r = program.call("span", -5n, 3n);
    assert.instanceOf(r, RangeValue);
    if (!(r instanceof RangeValue)) return;
    assert.deepStrictEqual([r.first, r.last, r.isEmpty], [-5n, 3n, false]);
    assert.ok(Object.isFrozen(r));
    assert.strictEqual(formatValue(r), "-5..3");
    assert.strictEqual(String(r), "-5..3");
    assert.ok(r.includes(-5n) && r.includes(3n) && !r.includes(4n));
    // Exact past 64 bits, and empty ranges keep their bounds.
    const big = 2n ** 100n;
    const huge = program.call("id", new RangeValue(-big, big));
    assert.ok(huge instanceof RangeValue && huge.first === -big && huge.last === big);
    const empty = program.call("span", 3n, 1n);
    assert.ok(empty instanceof RangeValue && empty.isEmpty);
    assert.strictEqual(formatValue(empty), "3..1");
    assert.strictEqual(program.call("total", new RangeValue(1n, 100n)), 5050n);
    assert.strictEqual(program.call("total", new RangeValue(1n, 0n)), 0n);
    assert.strictEqual(program.call("same", new RangeValue(1n, 0n), new RangeValue(2n, 0n)), false);
    assert.strictEqual(program.call("same", r, new RangeValue(-5n, 3n)), true);
    assert.ok(r.equals(new RangeValue(-5n, 3n)) && !r.equals(new RangeValue(-5n, 4n)));
    assert.strictEqual(
      formatValue(program.call("id", [new RangeValue(0n, 0n), new Tuple([r, 1n])])),
      "[0..0, (-5..3, 1)]",
    );
    // Typed both ways: a Range is not an Int nor a list, and its bounds are BigInts.
    assert.throws(() => program.call("total", [1n, 2n]), /Expected Range/);
    assert.throws(() => program.call("span", r, 1n), /Expected Int/);
    assert.throws(() => Reflect.construct(RangeValue, [1, 2n]), /Range has Int \(BigInt\) bounds/);
    // A request carries a range and a range answers it, through start and run.
    const s = program.start("asked", [], { capabilities: ["Pick"] });
    assert.strictEqual(s.status, "suspended");
    if (s.status !== "suspended") return;
    assert.strictEqual(formatValue(s.request.args), "[-1..1]");
    assert.throws(() => s.resume(5n), /Expected Range/);
    const done = s.resume(new RangeValue(-2n, 5n));
    assert.ok(done.status === "done" && formatValue(done.value) === "(-2..5, 12)");
    const ran = await program.run("asked", [], {
      Pick: { Span: async (around: Value) => around },
    });
    assert.strictEqual(formatValue(ran), "(-1..1, 0)");
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("encodes and decodes a range as decimal strings and validates the bounds", () => {
    const r = new RangeValue(-5n, 3n);
    assert.deepStrictEqual(encodeValue(r), { t: "range", first: "-5", last: "3" });
    const back = decodeValue({ t: "range", first: "-5", last: "3" });
    assert.ok(back instanceof RangeValue && back.equals(r));
    const big = "-123456789012345678901234567890";
    const wide = decodeValue({ t: "range", first: big, last: "0" });
    assert.ok(wide instanceof RangeValue && wide.first === BigInt(big));
    for (const bad of [
      { t: "range", first: "1" },
      { t: "range", first: 1, last: "3" },
      { t: "range", first: "1", last: "x" },
      { t: "range", first: "", last: "3" },
      { t: "range", first: "+1", last: "3" },
      { t: "range", first: "1.0", last: "3" },
      { t: "range", first: " 1", last: "3" },
    ]) {
      assert.throws(
        () => Reflect.apply(decodeValue, undefined, [bad]),
        /range whose (first|last) is not decimal digits/,
        JSON.stringify(bad),
      );
    }
  });

  it("formats Floats as the runtime does", () => {
    const cases: Array<[number, string]> = [
      [0, "0.0"],
      [-0, "-0.0"],
      [3, "3.0"],
      [0.1, "0.1"],
      [1e-4, "0.0001"],
      [9.9e-5, "9.9e-5"],
      [1e15, "1000000000000000.0"],
      [1e16, "1e16"],
      [1.2345678901234568e17, "1.2345678901234568e17"],
      [1e-7, "1e-7"],
      [Number.MAX_VALUE, "1.7976931348623157e308"],
      [5e-324, "5e-324"],
      [0.30000000000000004, "0.30000000000000004"],
      [12345.678, "12345.678"],
      // Halfway between two numbers as short: the larger.
      [3463279316844.40625, "3463279316844.4063"],
      [-3463279316844.40625, "-3463279316844.4063"],
      [2 ** -24, "5.960464477539063e-8"],
      [2 ** 77, "1.5111572745182865e23"],
    ];
    for (const [x, text] of cases) assert.strictEqual(formatFloat(x), text, String(x));
  });

  it("load gates reject with diagnostics and locations", async () => {
    const telos = await fresh();
    const syntax = (() => {
      try {
        telos.load("fn main() -> Int { 1 +", { name: "bad.telos" });
      } catch (error) {
        return error;
      }
      return null;
    })();
    assert.instanceOf(syntax, TelosWasmError);
    assert.instanceOf(syntax, TelosError);
    assert.strictEqual(syntax.kind, "syntax");
    assert.strictEqual(syntax.phase, "syntax");
    assert.isDefined(syntax.loc);
    assert.match(syntax.diagnostics[0]?.rendered ?? "", /^bad\.telos:1:/);

    const rejected = (() => {
      try {
        telos.load("fn main() -> Int { true }");
      } catch (error) {
        return error;
      }
      return null;
    })();
    assert.instanceOf(rejected, TelosWasmError);
    assert.strictEqual(rejected.phase, "check");
    assert.strictEqual(rejected.failure, "rejected");
    assert.isFalse(rejected.limitation);

    const report = telos.check("fn main() -> Int { true }");
    assert.strictEqual(report.status, "rejected");
    assert.isAbove(report.diagnostics.length, 0);
    assert.strictEqual(telos.check("fn main() -> Int { 1 }").status, "verified");
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("start, suspend and resume with one-shot tokens", async () => {
    const telos = await fresh();
    const program = telos.load(APPROVAL);
    const s = program.start("ticket_review", ["ship it"], { capabilities: ["Approval"] });
    assert.strictEqual(s.status, "suspended");
    if (s.status !== "suspended") return;
    assert.strictEqual(s.request.effect, "Approval");
    assert.strictEqual(s.request.op, "Wait");
    assert.deepStrictEqual(s.request.args, ["ship it"]);
    // A wrongly typed answer is refused and the run stays suspended.
    assert.throws(() => s.resume(1n), /Expected Bool/);
    const done = s.resume(true);
    assert.strictEqual(done.status, "done");
    if (done.status === "done") assert.strictEqual(formatValue(done.value), "((100, 101), true)");
    assert.throws(() => s.resume(true), /one-shot/);
    assert.throws(() => s.cancel(), /one-shot/);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("cancel ends the run and spends the token", async () => {
    const telos = await fresh();
    const program = telos.load(APPROVAL);
    const s = program.start("ticket_review", ["no"], { capabilities: ["Approval"] });
    if (s.status !== "suspended") throw new Error("expected a suspension");
    assert.deepStrictEqual(s.cancel(), { status: "cancelled" });
    assert.throws(() => s.resume(true), /already cancelled; a token is one-shot/);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("cancel runs the cleanup; a release that asks the host suspends it", async () => {
    const telos = await fresh();
    const program = telos.load(GUARDED);
    let s = program.start("guarded", [], { capabilities: ["Log", "Ask"] });
    if (s.status !== "suspended") throw new Error("expected a suspension");
    assert.deepStrictEqual(s.request.args, ["acq"]);
    s = s.resume(UNIT);
    if (s.status !== "suspended") throw new Error("expected a suspension");
    assert.strictEqual(s.request.op, "Question");
    const cleanup = s.cancel();
    if (cleanup.status !== "suspended") throw new Error("expected the release's request");
    assert.deepStrictEqual([cleanup.request.op, ...cleanup.request.args], ["Ev", "rel"]);
    assert.deepStrictEqual(cleanup.resume(UNIT), { status: "cancelled" });
    assert.throws(() => s.resume(1n), /already cancelled; a token is one-shot/);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("run answers the cleanup's requests when a handler throws", async () => {
    const telos = await fresh();
    const program = telos.load(GUARDED);
    const logged: Array<string> = [];
    const boom = new Error("no answer");
    await expect(
      program.run("guarded", [], {
        Log: {
          Ev: (label: string) => {
            logged.push(label);
            return UNIT;
          },
        },
        Ask: {
          Question: () => {
            throw boom;
          },
        },
      }),
    ).rejects.toBe(boom);
    assert.deepStrictEqual(logged, ["acq", "rel"]);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("beginCancel lets a budgeted host step the cleanup", async () => {
    const telos = await fresh();
    const program = telos.load(GUARDED);
    const execution = program.open("guarded", [], { capabilities: ["Log", "Ask"] });
    let step = execution.run();
    if (step.status !== "suspended") throw new Error("expected a suspension");
    execution.complete(step.token, UNIT);
    step = execution.run();
    if (step.status !== "suspended") throw new Error("expected a suspension");
    assert.strictEqual(execution.beginCancel(step.token), "unwinding");
    let next = execution.step(1);
    while (next.status === "paused") next = execution.step(1);
    if (next.status !== "suspended") throw new Error("expected the release's request");
    assert.deepStrictEqual(next.request.args, ["rel"]);
    execution.complete(next.token, UNIT);
    assert.deepStrictEqual(execution.run(), { status: "cancelled" });
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("abandon skips cleanup; dispose abandons a cleanup that needs the host", async () => {
    const telos = await fresh();
    const program = telos.load(GUARDED);
    const open = (): ReturnType<typeof program.open> => {
      const execution = program.open("guarded", [], { capabilities: ["Log", "Ask"] });
      const first = execution.run();
      if (first.status !== "suspended") throw new Error("expected a suspension");
      execution.complete(first.token, UNIT);
      assert.strictEqual(execution.run().status, "suspended");
      return execution;
    };
    const a = open();
    assert.isTrue(a.abandon());
    assert.isFalse(a.abandon());
    assert.isTrue(open().dispose(), "the release asks the host: nobody answers in dispose");
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("outline names canonical impls and lists type parameters", async () => {
    const telos = await fresh();
    const decls = telos.outline(
      [
        "effect Show<T> =",
        "    | Show(value: T) -> String",
        "impl<T> Show<List< T >> {",
        '    Show(v), resume => resume("list")',
        "}",
        "fn id<T>(x: T) -> T { x }",
      ].join("\n"),
    );
    assert.deepStrictEqual(
      decls.map((d) => [d.kind, d.name, d.typeParams ?? [], d.form ?? null, d.effect ?? null]),
      [
        ["effect", "Show", ["T"], null, null],
        ["impl", "impl Show<List< T >>", ["T"], "canonical", "Show"],
        ["fn", "id", ["T"], null, null],
      ],
    );
  });

  it("start refuses missing capabilities, bad arguments and eager calls of workflows", async () => {
    const program = (await fresh()).load(APPROVAL);
    assert.throws(() => program.call("ticket_review", "x"), /requires host capabilities/);
    assert.throws(() => program.start("ticket_review", ["x"]), /does not provide/);
    assert.throws(
      () => program.start("ticket_review", [1n], { capabilities: ["Approval"] }),
      /Expected String/,
    );
    assert.throws(() => program.start("nope"), /No function named nope/);
  });

  it("steps within a budget and resumes on the same token after a pause", async () => {
    const telos = await fresh();
    const program = telos.load(APPROVAL);
    const execution = program.open("ticket_review", ["x"], { capabilities: ["Approval"] });
    assert.deepStrictEqual(execution.step(1), { status: "paused" });
    assert.deepStrictEqual(execution.step(0n), { status: "paused" });
    assert.isNull(execution.pending());
    const s = execution.run();
    assert.strictEqual(s.status, "suspended");
    if (s.status !== "suspended") return;
    assert.deepStrictEqual(execution.pending(), s);
    assert.deepStrictEqual(execution.run(), s, "stepping a suspended run repeats the suspension");
    assert.throws(() => execution.complete(`${s.token}x`, true), TelosWasmError);
    execution.complete(s.token, false);
    const done = execution.run();
    assert.strictEqual(done.status, "done");
    assert.throws(() => execution.step(), /disposed/);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("a runtime error ends the run with a runtime TelosWasmError", async () => {
    const telos = await fresh();
    const program = telos.load("fn deep(n: Int) -> Int { n == 0 ? { 0 } ?? { 1 + deep(n - 1) } }");
    assert.strictEqual(program.call("deep", 2000n), 2000n);
    const execution = program.open("deep", [500n], { limits: { maxFrames: 50 } });
    const error = (() => {
      try {
        execution.run();
      } catch (e) {
        return e;
      }
      return null;
    })();
    assert.instanceOf(error, TelosWasmError);
    assert.strictEqual(error.kind, "runtime");
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("limits.maxListItems bounds List.filled with a list-limit runtime error", async () => {
    const telos = await fresh();
    const program = telos.load("fn row(n: Int) -> List<Int> { List.filled(n, 0) }");
    const run = (n: bigint) => program.open("row", [n], { limits: { maxListItems: 2 } }).run();
    assert.deepStrictEqual(run(2n), { status: "done", value: [0n, 0n] });
    const error = (() => {
      try {
        run(3n);
      } catch (e) {
        return e;
      }
      return null;
    })();
    assert.instanceOf(error, TelosWasmError);
    assert.strictEqual(error.kind, "runtime");
    assert.strictEqual(error.code, "list-limit");
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("run answers host operations with async JS functions", async () => {
    const telos = await fresh();
    const program = telos.load(ATM);
    const calls: Array<string> = [];
    const answer = await program.run("main", [], {
      Bank: {
        Authenticate: async (pin: unknown) => {
          calls.push(`auth ${String(pin)}`);
          return ok(7n);
        },
        Withdraw: (account: Value, amount: Value) => {
          calls.push(`withdraw ${String(account)} ${String(amount)}`);
          return ok(new Tuple([account, 50n]));
        },
      },
    });
    assert.strictEqual(formatValue(answer), "Ok((7, 50))");
    assert.strictEqual(calls.length, 2);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("a throwing host function cancels the run and is rethrown unchanged", async () => {
    const telos = await fresh();
    const program = telos.load(APPROVAL);
    const boom = new Error("boom");
    await expect(
      program.run("ticket_review", ["x"], {
        Approval: {
          Wait: () => {
            throw boom;
          },
        },
      }),
    ).rejects.toBe(boom);
    await expect(program.run("ticket_review", ["x"], { Approval: {} })).rejects.toThrow(
      /no function for Approval.Wait/,
    );
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("calls a handler on its table, and takes no method that every object has for one", async () => {
    const program = (await fresh()).load(
      [
        "effect Ask = Get() -> Int",
        "effect Log = toString(n: Int) -> String",
        "pub fn get() -> Int requires Ask { Ask.Get + 1 }",
        "pub fn log() -> String requires Log { Log.toString(3) }",
      ].join("\n"),
    );
    const { answerWithFunctions, run, runWith } = TelosWasmEffect;
    const ask = {
      n: 41n,
      Get() {
        return this.n;
      },
    };
    const effects = {
      n: () => Effect.succeed(41n),
      Get() {
        return this.n();
      },
    };
    assert.strictEqual(await program.run("get", [], { Ask: ask }), 42n);
    const asked = Effect.all([
      run(program, "get", [], { Ask: effects }),
      runWith(program, "get", [], ["Ask"], answerWithFunctions({ Ask: ask })),
    ]);
    assert.deepStrictEqual(await Effect.runPromise(asked), [42n, 42n]);

    const missing = /Host provides Log but has no function for Log.toString/;
    await expect(program.run("log", [], { Log: {} })).rejects.toThrow(missing);
    await expect(Effect.runPromise(run(program, "log", [], { Log: {} }))).rejects.toThrow(missing);
    const none = runWith(program, "log", [], ["Log"], answerWithFunctions({ Log: {} }));
    await expect(Effect.runPromise(none)).rejects.toThrow(missing);
    assert.strictEqual(
      await program.run("log", [], { Log: { toString: (n: unknown) => `n = ${String(n)}` } }),
      "n = 3",
    );
  });

  it("a checkers game against the host, as examples/checkers/checkers.ts plays it", async () => {
    const telos = await fresh();
    const program = telos.load(example("checkers/checkers.telos"), { name: "checkers.telos" });
    assert.deepStrictEqual(program.signature("play").requirements, ["Terminal"]);
    const lines = ["f6-e5", "c3-d4", "E5xc3", "q"];
    let output = "";
    const outcome = await program.run("play", [], {
      Terminal: {
        ReadLine: () => {
          const line = lines.shift();
          assert.isDefined(line);
          return some(line);
        },
        Write: (text: Value) => {
          output += String(text);
          return UNIT;
        },
      },
    });
    // Black jumped from e5 to c3 over d4.
    assert.include(output, "5  .   .   .   .    5\n4    .   .   .   .  4\n3  w   b   w   w    3");
    assert.strictEqual(formatValue(outcome), "Won(Black, Resignation)");
    assert.isEmpty(lines);
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
  });

  it("dispose of a suspended execution cancels it once and frees it", async () => {
    const telos = await fresh();
    const program = telos.load(APPROVAL);
    {
      using execution = program.open("ticket_review", ["x"], { capabilities: ["Approval"] });
      assert.strictEqual(execution.run().status, "suspended");
      assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 1, graphs: 0 });
    }
    assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
    program.dispose();
    program.dispose();
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("one run through twenty thousand suspensions", async () => {
    const telos = await fresh();
    const program = telos.load(
      [
        "effect Ask =",
        "    | Get -> Int",
        "fn sum(n: Int) -> Int requires Ask {",
        "    n == 0 ? { 0 } ?? { Ask.Get + sum(n - 1) }",
        "}",
      ].join("\n"),
    );
    let s: State | Cancelled = program.start("sum", [20000n], { capabilities: ["Ask"] });
    let n = 0;
    while (s.status === "suspended") {
      s = s.resume(1n);
      n += 1;
    }
    assert.strictEqual(n, 20000);
    assert.strictEqual(s.status === "done" ? s.value : null, 20000n);
  });
});

describe("the Effect API", () => {
  const provide = Effect.provide(TelosWasmEffect.layer(bytes));

  it.effect("load is scoped; call and run with Effect handlers", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(APPROVAL);
          const main = yield* TelosWasmEffect.call(program, "main");
          assert.strictEqual(formatValue(main), "((10, 11), (12, 13))");
          const seen: Array<string> = [];
          const answer = yield* TelosWasmEffect.run(program, "ticket_review", ["ship it"], {
            Approval: {
              Wait: (text) =>
                Effect.sync(() => {
                  seen.push(formatValue(text));
                  return true;
                }),
            },
          });
          assert.strictEqual(formatValue(answer), "((100, 101), true)");
          assert.deepStrictEqual(seen, ['"ship it"']);
          assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
        }),
      );
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(provide),
  );

  it.effect("load failures are typed", () =>
    Effect.gen(function* () {
      const error = yield* Effect.flip(
        Effect.scoped(TelosWasmEffect.load("fn main() -> Int { 1 +")),
      );
      assert.strictEqual(error._tag, "TelosSyntaxError");
      const rejected = yield* Effect.flip(
        Effect.scoped(TelosWasmEffect.load("fn main() -> Int { true }")),
      );
      assert.strictEqual(rejected._tag, "TelosSyntaxError");
      const host = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(APPROVAL);
          return yield* Effect.flip(TelosWasmEffect.signature(program, "nope"));
        }),
      );
      assert.strictEqual(host._tag, "TelosHostError");
    }).pipe(provide),
  );

  it.effect("a failing handler fails the run and frees the execution", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      class Denied {
        readonly _tag = "Denied";
      }
      const exit = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(APPROVAL);
          return yield* Effect.exit(
            TelosWasmEffect.run(program, "ticket_review", ["x"], {
              Approval: { Wait: () => Effect.fail(new Denied()) },
            }),
          );
        }),
      );
      assert.isTrue(Exit.isFailure(exit));
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(provide),
  );

  it.effect("interrupting a run cancels and frees the execution", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(APPROVAL);
          const fiber = yield* Effect.forkChild(
            TelosWasmEffect.run(program, "ticket_review", ["x"], {
              Approval: { Wait: () => Effect.never },
            }),
          );
          yield* Effect.yieldNow;
          assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 1, graphs: 0 });
          yield* Fiber.interrupt(fiber);
          assert.deepStrictEqual(telos.stats(), { programs: 1, executions: 0, graphs: 0 });
        }),
      );
    }).pipe(provide),
  );

  it.effect("interrupting a run answers its cleanup's requests with the same handlers", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      const logged: Array<string> = [];
      yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(GUARDED);
          const fiber = yield* Effect.forkChild(
            TelosWasmEffect.run(program, "guarded", [], {
              Log: {
                Ev: (label) =>
                  Effect.sync(() => {
                    logged.push(String(label));
                    return UNIT;
                  }),
              },
              Ask: { Question: () => Effect.never },
            }),
          );
          yield* Effect.yieldNow;
          yield* Fiber.interrupt(fiber);
        }),
      );
      assert.deepStrictEqual(logged, ["acq", "rel"]);
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(provide),
  );

  it.effect("runWith and answerWithFunctions drive plain JS handlers", () =>
    Effect.gen(function* () {
      const answer = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.load(APPROVAL);
          return yield* TelosWasmEffect.runWith(
            program,
            "ticket_review",
            ["y"],
            { capabilities: ["Approval"] },
            TelosWasmEffect.answerWithFunctions({ Approval: { Wait: async () => false } }),
          );
        }),
      );
      assert.strictEqual(formatValue(answer), "((100, 101), false)");
    }).pipe(provide),
  );
});
