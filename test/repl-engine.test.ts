// The REPL engine over the real Rust runtime: the Wasm module the global setup
// builds (or TELOS_WASM), instantiated as the browser worker does.
import { describe, expect, it } from "vitest";
import { ReplEngine, isDefinition, parseAnswer, type Outcome } from "../repl/engine.ts";
import { EXAMPLES } from "../repl/examples.ts";
import { TelosWasm, TelosWasmTrap, Tuple, UNIT, formatValue, ok } from "../src/wasm/index.ts";
import { readWasm } from "../src/wasm/node.ts";

const module = new WebAssembly.Module(readWasm(process.env["TELOS_WASM"]));
const newEngine = (): ReplEngine => ReplEngine.fromModule(module);

const text = (o: Outcome): string => {
  if (o.type === "value") return o.text;
  throw new Error(
    `expected a value, got ${JSON.stringify(o, (_, v) => (typeof v === "bigint" ? `${v}n` : v))}`,
  );
};
const errorOf = (o: Outcome) => {
  if (o.type !== "error") throw new Error(`expected an error, got ${o.type}`);
  return o.error;
};

describe("REPL engine", () => {
  it("evaluates bare expressions and multi-statement inputs", () => {
    const repl = newEngine();
    expect(text(repl.submit("1 + 2 * 3"))).toBe("7");
    expect(text(repl.submit("let a = 4\nlet b = 5\n(a * b, a == b)"))).toBe("(20, false)");
    expect(repl.submit("  // only a comment\n").type).toBe("empty");
  });

  it("keeps definitions across inputs and lets them be redefined", () => {
    const repl = newEngine();
    expect(repl.submit("fn double(n) { n * 2 }")).toEqual({ type: "defined", names: ["double"] });
    expect(text(repl.submit("double(21)"))).toBe("42");
    repl.submit("fn double(n) { n * 3 }");
    expect(text(repl.submit("double(21)"))).toBe("63");
    expect(repl.definitions().map((d) => d.name)).toEqual(["double"]);
  });

  it("splits several declarations in one input", () => {
    const repl = newEngine();
    const o = repl.submit("// helpers\nfn a() { 1 }\n\nfn b() { a() + 1 }");
    expect(o).toEqual({ type: "defined", names: ["a", "b"] });
    expect(text(repl.submit("b()"))).toBe("2");
  });

  it("does not forget bindings it never promised to keep", () => {
    const repl = newEngine();
    repl.submit("let x = 1\nx");
    expect(errorOf(repl.submit("x")).message).toMatch(/Unknown name x/);
  });

  it("rejects an invalid definition and leaves the session unchanged", () => {
    const repl = newEngine();
    repl.submit("fn ok_fn() { 1 }");
    const e = errorOf(repl.submit("fn bad() { 1 +\n}"));
    expect(e.kind).toBe("syntax");
    expect(e.line).toBe(2);
    expect(repl.definitions().map((d) => d.name)).toEqual(["ok_fn"]);
    expect(text(repl.submit("ok_fn()"))).toBe("1");
  });

  it("reports positions relative to the input, on the first line too", () => {
    const repl = newEngine();
    expect(errorOf(repl.submit("1 +"))).toMatchObject({
      kind: "syntax",
      message: "Unexpected end of input",
      line: 1,
      col: 4,
    });
    // The Rust checker finds an unknown name before anything runs.
    const e = errorOf(repl.submit("let a = 1\nlet b = nope\nb"));
    expect(e).toMatchObject({ kind: "check", message: "Unknown name nope", line: 2, col: 9 });
    expect(errorOf(repl.submit("nope + 1"))).toMatchObject({ line: 1, col: 1 });
  });

  it("attributes runtime errors inside earlier definitions to them", () => {
    const repl = newEngine();
    // (A type error such as `1 + (1, 2)` no longer gets this far: the checker
    // refuses the definition.) No clause of `ones` matches Get(2) at run time.
    repl.submit("effect Only =\n  | Get(n: Int) -> Int\nimpl ones() for Only {\n  Get(1) => 1\n}");
    repl.submit("fn boom() {\n    Only.Get(2) with ones\n}");
    const e = errorOf(repl.submit("boom()"));
    expect(e).toMatchObject({
      kind: "runtime",
      message: "No clause of impl ones matched <op Only.Get(2)>",
      inDefinition: "boom",
      line: 2,
      col: 13,
    });
  });

  it("refuses an ill-typed definition with the checker's location", () => {
    const repl = newEngine();
    repl.submit("fn ok_fn() { 1 }");
    const e = errorOf(repl.submit("fn boom() {\n    1 + (1, 2)\n}"));
    expect(e).toMatchObject({ kind: "check", line: 2, col: 9 });
    expect(e.message).toMatch(/expected Int/);
    expect(repl.definitions().map((d) => d.name)).toEqual(["ok_fn"]);
  });

  it("explains mixed definitions and expressions", () => {
    const repl = newEngine();
    const e = errorOf(repl.submit("fn f() { 1 }\nf()"));
    expect(e.hint).toMatch(/separate inputs/);
  });

  it("turns runaway recursion into an error instead of crashing", () => {
    const repl = newEngine();
    repl.submit("fn spin(n) { spin(n + 1) }");
    expect(errorOf(repl.submit("spin(0)")).message).toMatch(
      /^Recursion too deep: the run exceeded its limit of 100000 frames/,
    );
    expect(text(repl.submit("1"))).toBe("1");
  });

  it("restores and resets sessions", () => {
    const a = newEngine();
    a.submit("fn one() { 1 }");
    const b = newEngine();
    b.restore(a.definitions());
    expect(text(b.submit("one()"))).toBe("1");
    b.reset();
    expect(errorOf(b.submit("one()")).message).toMatch(/Unknown name one/);
  });

  it("asks the host to answer unhandled effects, then continues", () => {
    const repl = newEngine();
    repl.submit(
      'effect Approval =\n    | Wait(text: String) -> Bool\nfn review(t: String) { if Approval.Wait(t) { (t, "yes") } else { (t, "no") } }',
    );
    const ask = repl.submit('review("v1")');
    expect(ask).toEqual({ type: "request", effect: "Approval", op: "Wait", args: ['"v1"'] });
    // A malformed answer keeps the request open.
    expect(errorOf(repl.answer("maybe")).message).toMatch(/Cannot write maybe/);
    expect(repl.hasPendingRequest()).toBe(true);
    // So does an answer of the wrong type: the runtime checks it against Wait's
    // declared answer type and the same one-shot token stays open.
    expect(errorOf(repl.answer("1"))).toMatchObject({
      kind: "host",
      message: "Expected Bool for answer to Approval.Wait, got 1",
    });
    expect(repl.hasPendingRequest()).toBe(true);
    expect(text(repl.answer("true"))).toBe('("v1", "yes")');
    expect(repl.hasPendingRequest()).toBe(false);
  });

  it("can cancel a pending request", () => {
    const repl = newEngine();
    repl.submit("effect Ask =\n    | Name -> String\nfn go() { Ask.Name }");
    expect(repl.submit("go()").type).toBe("request");
    expect(repl.cancel()).toEqual({ type: "cancelled" });
    expect(repl.hasPendingRequest()).toBe(false);
  });

  it("frees every run it starts, answered, cancelled or abandoned", () => {
    const telos = TelosWasm.instantiateSync(module);
    const repl = new ReplEngine(() => telos);
    repl.submit("effect Ask =\n    | Name -> String\nfn go() { Ask.Name }");
    repl.submit("go()");
    repl.answer('"a"');
    repl.submit("go()");
    repl.cancel();
    repl.submit("go()");
    repl.submit("1 + 1"); // abandons the waiting run
    repl.submit("go()");
    repl.reset();
    expect(telos.stats()).toEqual({ programs: 0, executions: 0 });
  });

  it("starts a fresh instance after a trap and keeps the definitions", () => {
    const instances: Array<TelosWasm> = [];
    const repl = new ReplEngine(() => {
      const telos = TelosWasm.instantiateSync(module);
      instances.push(telos);
      return telos;
    });
    repl.submit("fn one() { 1 }");
    // A trap is a runtime bug or exhausted memory; stand one in for the first instance.
    const [first] = instances;
    if (first === undefined) throw new Error("no instance");
    first.load = () => {
      throw new TelosWasmTrap(new WebAssembly.RuntimeError("unreachable"));
    };
    const e = errorOf(repl.submit("one()"));
    expect(e.kind).toBe("internal");
    expect(e.message).toMatch(/trapped and was restarted; definitions are kept/);
    expect(instances).toHaveLength(2);
    expect(text(repl.submit("one()"))).toBe("1");
  });
});

describe("answers", () => {
  it("parses Telos-like literals", () => {
    expect(parseAnswer(" 42 ")).toBe(42n);
    expect(parseAnswer("-3")).toBe(-3n);
    expect(parseAnswer('"a\\"b"')).toBe('a"b');
    expect(parseAnswer("true")).toBe(true);
    expect(parseAnswer("()")).toBe(UNIT);
    expect(formatValue(parseAnswer('(1, "x", false)'))).toBe('(1, "x", false)');
    expect(parseAnswer("(1, 2)")).toBeInstanceOf(Tuple);
    expect(formatValue(parseAnswer("Ok(1)"))).toBe(formatValue(ok(1n)));
  });

  it("rejects junk", () => {
    expect(() => parseAnswer("")).toThrow();
    expect(() => parseAnswer("1 2")).toThrow(/trailing/);
    expect(() => parseAnswer('"open')).toThrow(/Unterminated/);
    expect(() => parseAnswer("(1,")).toThrow();
  });
});

describe("classification", () => {
  it("tells definitions from expressions", () => {
    expect(isDefinition("fn f() { 1 }")).toBe(true);
    expect(isDefinition("// c\nmachine m() for X {}")).toBe(true);
    expect(isDefinition("error Oops")).toBe(true);
    expect(isDefinition("error")).toBe(false);
    expect(isDefinition("let fn_x = 1\nfn_x")).toBe(false);
    expect(isDefinition("match x { _ => 1 }")).toBe(false);
  });
});

describe("starter examples", () => {
  // Steps that are meant to fail, hang or ask are listed explicitly.
  const answers: Record<string, string> = { host: "true" };
  const expectedErrors = new Set(EXAMPLES.filter((e) => e.expectsErrors).map((e) => e.id));
  const skipped = new Set(["slow"]);

  for (const example of EXAMPLES.filter((e) => !skipped.has(e.id))) {
    it(`runs every step of "${example.title}"`, () => {
      const repl = newEngine();
      for (const step of example.steps) {
        let o = repl.submit(step);
        if (o.type === "request") o = repl.answer(answers[example.id] ?? "()");
        if (expectedErrors.has(example.id)) expect(o.type).toBe("error");
        else expect(o.type, `${example.id}: ${step}`).not.toBe("error");
      }
    });
  }

  it("evaluates the showcase answers", () => {
    const run = (id: string): Array<Outcome> => {
      const repl = newEngine();
      const steps = EXAMPLES.find((e) => e.id === id)?.steps ?? [];
      return steps.map((s) => {
        const o = repl.submit(s);
        return o.type === "request" ? repl.answer("true") : o;
      });
    };
    expect(run("match").at(-1)).toEqual({
      type: "value",
      text: '("zero", "positive", "negative", 1, 0)',
    });
    expect(run("effects").at(-2)).toEqual({ type: "value", text: "(10, 11)" });
    expect(run("machine").at(-3)).toEqual({ type: "value", text: "Ok((7, 50))" });
    expect(run("host").at(-1)).toEqual({ type: "value", text: '("v1.2", "shipped")' });
  });
});
