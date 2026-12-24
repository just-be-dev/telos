// The REPL engine over the real runtime: the Wasm module the global setup
// builds (or TELOS_WASM), instantiated as the browser worker does.
import { describe, expect, it } from "vitest";
import {
  ReplEngine,
  constructorsOf,
  hintFor,
  isDefinition,
  parseAnswer,
  type Outcome,
} from "../repl/engine.ts";
import { EXAMPLES } from "../repl/examples.ts";
import {
  RangeValue,
  RecordValue,
  TelosWasm,
  TelosWasmTrap,
  Tuple,
  UNIT,
  Variant,
  formatValue,
  ok,
} from "../src/wasm/index.ts";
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

  it("imports the standard library", () => {
    const repl = newEngine();
    expect(
      repl.submit("import std/list.{sort}\nimport std/iterate.{first}\nimport std/option"),
    ).toEqual({
      type: "defined",
      names: ["std/list.{sort}", "std/iterate.{first}", "std/option"],
    });
    expect(text(repl.submit("option.unwrap_or(first(sort([3, 1, 2])), 0)"))).toBe("1");
    // Imports and declarations in one input; a program's own `map` beside option.map.
    expect(
      repl.submit(
        "import std/int.{pow, NegativeExponent}\nfn map(n: Int) -> Result<Int, NegativeExponent> { pow(n, 2) }",
      ),
    ).toEqual({ type: "defined", names: ["std/int.{pow, NegativeExponent}", "map"] });
    expect(text(repl.submit("(map(3), option.map(Some(2), fn(x: Int) { x + 1 }))"))).toBe(
      "(Ok(9), Some(3))",
    );
    expect(text(repl.submit("pow(2, -1)"))).toBe("Err(NegativeExponent(-1))");
    // The same import again replaces itself.
    expect(repl.submit("import std/option").type).toBe("defined");
    expect(repl.definitions().filter((d) => d.kind === "import")).toHaveLength(4);
    // An expression's error is located in the input, not in the composed session.
    const e = errorOf(repl.submit("option.unwrap_or(1, 2)"));
    expect(e.kind).toBe("check");
    expect(e.line).toBe(1);
  });

  it("takes an answer in a session with imports, one of its own constructors too", () => {
    const repl = newEngine();
    repl.submit("import std/list.{sort}");
    repl.submit(
      "type Door =\n    | Open\n    | Ajar(Int)\neffect Ask<T> =\n    | Numbers -> List<Int>\n    | Any -> T",
    );
    expect(repl.submit("let xs = Ask<Door>.Numbers\nsort(xs)").type).toBe("request");
    expect(text(repl.answer("[3, 1, 2]"))).toBe("[1, 2, 3]");
    expect(repl.submit("Ask<Door>.Any").type).toBe("request");
    expect(text(repl.answer("Ajar(2)"))).toBe("Ajar(2)");
  });

  it("refuses imports it cannot load and keeps the session", () => {
    const repl = newEngine();
    const missing = errorOf(repl.submit("import std/nothing"));
    expect(missing.message).toContain("std/nothing is not a standard module");
    expect(missing.line).toBe(1);
    const file = errorOf(repl.submit("import util/strings"));
    expect(file.message).toContain("the REPL imports only the standard library");
    expect(repl.definitions()).toEqual([]);
    expect(text(repl.submit("1 + 1"))).toBe("2");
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
    // The checker finds an unknown name before anything runs.
    const e = errorOf(repl.submit("let a = 1\nlet b = nope\nb"));
    expect(e).toMatchObject({ kind: "check", message: "Unknown name nope", line: 2, col: 9 });
    expect(errorOf(repl.submit("nope + 1"))).toMatchObject({ line: 1, col: 1 });
  });

  it("attributes runtime errors inside earlier definitions to them", () => {
    const repl = newEngine();
    // (A type error such as `1 + (1, 2)` no longer gets this far: the checker
    // refuses the definition.) No clause of `Ones` matches Get(2) at run time.
    repl.submit("effect Only =\n  | Get(n: Int) -> Int\nimpl Ones for Only {\n  Get(1) => 1\n}");
    repl.submit("fn boom() {\n    Only.Get(2) given Ones\n}");
    const e = errorOf(repl.submit("boom()"));
    expect(e).toMatchObject({
      kind: "runtime",
      message: "No clause of impl Ones matched <op Only.Get(2)>",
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
    repl.submit("fn spin(n: Int) -> Int { 1 + spin(n + 1) }");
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
      'effect Approval =\n    | Wait(text: String) -> Bool\nfn review(t: String) { Approval.Wait(t) ? { (t, "yes") } ?? { (t, "no") } }',
    );
    const ask = repl.submit('review("v1")');
    expect(ask).toEqual({
      type: "request",
      effect: "Approval",
      op: "Wait",
      args: ['"v1"'],
      expects: { type: "Bool", example: "true", help: "Type true or false." },
    });
    // An answer of the wrong type keeps the request open, and says what to type.
    expect(errorOf(repl.answer("maybe"))).toMatchObject({
      kind: "host",
      message: "Approval.Wait expects a Bool, like true; got `maybe`",
    });
    expect(repl.hasPendingRequest()).toBe(true);
    expect(errorOf(repl.answer("1")).message).toBe(
      "Approval.Wait expects a Bool, like true; got the Int 1",
    );
    expect(repl.hasPendingRequest()).toBe(true);
    expect(text(repl.answer("true"))).toBe('("v1", "yes")');
    expect(repl.hasPendingRequest()).toBe(false);
  });

  // Provisional: audit decisions P2, P6, P7, P9 (loops, List, interpolation, Float).
  it("evaluates Float, Int / and %, interpolation, loops and lists", () => {
    const repl = newEngine();
    expect(text(repl.submit("1.5 * 2.0"))).toBe("3.0");
    expect(text(repl.submit("0.1 + 0.2"))).toBe("0.30000000000000004");
    expect(text(repl.submit("7 / 2"))).toBe("3");
    expect(text(repl.submit("7 % 3"))).toBe("1");
    expect(text(repl.submit("100000000000000000000 / 3"))).toBe("33333333333333333333");
    expect(
      text(repl.submit('let n = 3\nlet h = 1.5\nlet big = n > 2\n"n = {n}, half = {h}, {big}"')),
    ).toBe('"n = 3, half = 1.5, true"');
    // Only Int, Float, String and Bool display; names and field paths only.
    expect(errorOf(repl.submit('let p = (1, 2.0)\n"{p}"'))).toMatchObject({
      kind: "check",
      line: 2,
    });
    expect(errorOf(repl.submit('let n = 1\n"x {n + 1}"'))).toMatchObject({
      kind: "syntax",
      line: 2,
    });
    expect(text(repl.submit("[1, 2, 3]"))).toBe("[1, 2, 3]");
    expect(text(repl.submit("List.map([1.0, 2.5], fn(x) { x * 2.0 })"))).toBe("[2.0, 5.0]");
    repl.submit(
      "fn total(items: List<Int>) -> Int {\n    mut t = 0\n    for n in items {\n        n > 3 ? {\n            break\n        }\n        t = t + n\n    }\n    t\n}",
    );
    expect(text(repl.submit("total([1, 2, 3, 4, 5])"))).toBe("6");
    repl.submit(
      "fn countdown(n: Int) -> Int {\n    mut i = n\n    mut steps = 0\n    while i > 0 {\n        i = i - 1\n        steps = steps + 1\n    }\n    steps\n}",
    );
    expect(text(repl.submit("countdown(1000)"))).toBe("1000");
    // Int and Float do not mix; the checker says so before anything runs.
    expect(errorOf(repl.submit("1 + 1.5")).kind).toBe("check");
    // Division by zero is a runtime error located in the input.
    const zero = errorOf(repl.submit("let z = 0\n10 / z"));
    expect(zero).toMatchObject({ kind: "runtime", line: 2 });
  });

  it("answers Float and List requests, typed", () => {
    const repl = newEngine();
    repl.submit(
      "effect Sensor =\n    | Read -> Float\n    | Batch -> List<Int>\nfn twice() -> Float { Sensor.Read * 2.0 }\nfn sum() -> Int {\n    mut t = 0\n    for n in Sensor.Batch {\n        t = t + n\n    }\n    t\n}",
    );
    expect(repl.submit("twice()")).toMatchObject({ type: "request", op: "Read" });
    // A whole number answers a Float.
    expect(text(repl.answer("2"))).toBe("4.0");
    expect(repl.submit("twice()")).toMatchObject({ type: "request", op: "Read" });
    expect(errorOf(repl.answer("fast")).message).toBe(
      "Sensor.Read expects a Float, like 3.14; got `fast`",
    );
    expect(text(repl.answer("2.25"))).toBe("4.5");
    expect(repl.submit("sum()")).toMatchObject({ type: "request", op: "Batch" });
    expect(errorOf(repl.answer("[1, 2.0]")).message).toBe(
      "Expected an Int, like 42, 2.0 is a Float at position 5 of the answer",
    );
    expect(text(repl.answer("[1, 2, 100000000000000000000]"))).toBe("100000000000000000003");
  });

  it("can cancel a pending request", () => {
    const repl = newEngine();
    repl.submit("effect Ask =\n    | Name -> String\nfn go() { Ask.Name }");
    expect(repl.submit("go()").type).toBe("request");
    expect(repl.cancel()).toEqual({ type: "cancelled" });
    expect(repl.hasPendingRequest()).toBe(false);
  });

  it("cancelling runs the cleanup; a release that asks comes back as a request", () => {
    const repl = newEngine();
    repl.submit(
      [
        "effect Log =",
        "    | Ev(label: String) -> Unit",
        "effect Ask =",
        "    | Name -> String",
        "fn go() -> String requires { Log, Ask } {",
        '    bracket(fn { () }, fn(_) { Log.Ev("rel") }, fn(_) { Ask.Name })',
        "}",
      ].join("\n"),
    );
    expect(repl.submit("go()")).toMatchObject({ type: "request", op: "Name" });
    expect(repl.cancel()).toMatchObject({ type: "request", op: "Ev", args: ['"rel"'] });
    expect(repl.answer("()")).toEqual({ type: "cancelled" });
    expect(repl.hasPendingRequest()).toBe(false);
    // Cancelling the release's request abandons the rest of the cleanup.
    repl.submit("go()");
    repl.cancel();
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
    expect(telos.stats()).toEqual({ programs: 0, executions: 0, graphs: 0 });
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
    expect(parseAnswer("1.5")).toBe(1.5);
    expect(Object.is(parseAnswer("-0.0"), -0)).toBe(true);
    expect(parseAnswer("1e16")).toBe(1e16);
    expect(parseAnswer("2.5e-7")).toBe(2.5e-7);
    expect(parseAnswer("[]")).toEqual([]);
    expect(formatValue(parseAnswer("[1, [2.0], (3, true)]"))).toBe("[1, [2.0], (3, true)]");
    expect(parseAnswer("-5..3")).toEqual(new RangeValue(-5n, 3n));
    expect(parseAnswer("-9..-1")).toEqual(new RangeValue(-9n, -1n));
    expect(formatValue(parseAnswer("[3..1, (0..0, 1)]"))).toBe("[3..1, (0..0, 1)]");
  });

  it("rejects junk", () => {
    expect(() => parseAnswer("")).toThrow();
    expect(() => parseAnswer("1 2")).toThrow(/trailing/);
    expect(() => parseAnswer('"open')).toThrow(/Unterminated/);
    expect(() => parseAnswer("(1,")).toThrow();
    expect(() => parseAnswer("[1, 2")).toThrow(/Expected '\]'/);
    expect(() => parseAnswer("1.")).toThrow(/trailing/);
    expect(() => parseAnswer("{ a: 1")).toThrow(/Expected '\}'/);
    expect(() => parseAnswer("{ 1: 2 }")).toThrow(/field name/);
    expect(() => parseAnswer("{ a: 1, a: 2 }")).toThrow(/repeat field a/);
    expect(() => parseAnswer("Some")).toThrow(/Expected '\('/);
    expect(() => parseAnswer("Circle(1)")).toThrow(/Cannot write Circle/);
    for (const bad of ["1..", "1..x", "1..2.5", "1..2..3"]) {
      expect(() => parseAnswer(bad), bad).toThrow(/Int literal after '\.\.'/);
    }
    expect(() => parseAnswer("1.5..2")).toThrow(/trailing/);
  });

  it("writes records, Option and declared constructors with their nominal identity", () => {
    const telos = TelosWasm.instantiateSync(module);
    const ctors = constructorsOf(
      telos,
      [
        "type Shape =\n    | Circle(r: Int)\n    | Rect(w: Int, h: Int)",
        "type Drawing =\n    | ..Shape\n    | Blank",
        "type Door =\n    | Open\n    | Shut",
        "type Valve =\n    | Open\n    | Closed",
        "error NotFound(id: String)",
      ].join("\n"),
    );
    // A spread-in constructor belongs to the union that declares it (spec §2.3.3).
    const circle = parseAnswer("Circle(2)", ctors);
    expect(circle).toEqual(new Variant("Shape", "Circle", [2n]));
    expect(parseAnswer("Blank", ctors)).toEqual(new Variant("Drawing", "Blank", []));
    // Two unions declaring `Open` stay distinct: the short name is ambiguous.
    expect(() => parseAnswer("Open", ctors)).toThrow(/ambiguous; write Door\.Open or Valve\.Open/);
    expect(parseAnswer("Valve.Open", ctors)).toEqual(new Variant("Valve", "Open", []));
    expect(() => parseAnswer("Door.Closed", ctors)).toThrow(
      /No constructor Closed in a union named Door/,
    );
    expect(formatValue(parseAnswer('Err(NotFound("x"))', ctors))).toBe('Err(NotFound("x"))');
    const record = parseAnswer('{ name: "Ada", age: 36, shapes: [Rect(1, 2)], }', ctors);
    expect(record).toBeInstanceOf(RecordValue);
    expect(formatValue(record)).toBe('{ age: 36, name: "Ada", shapes: [Rect(1, 2)] }');
    expect(formatValue(parseAnswer("{}"))).toBe("{}");
    expect(formatValue(parseAnswer("Some(Some(None))"))).toBe("Some(Some(None))");
    expect(parseAnswer("None")).toEqual(new Variant("Option", "None", []));
  });

  it("reads plain language as the operation's answer type", () => {
    const repl = newEngine();
    repl.submit(
      [
        "type Shape =\n    | Circle(r: Float)\n    | Blank",
        "type Name = String",
        "error Missing",
        "effect Host =\n    | AskName -> String\n    | Alias -> Name\n    | Age -> Int\n    | Flag -> Bool\n    | Pt -> { x: Float, y: Float }\n    | Names -> List<String>\n    | Pair -> (String, Int)\n    | Pick -> Option<Shape>\n    | Try -> Result<Int, Missing>",
        "effect Box<T> =\n    | Get -> T",
      ].join("\n"),
    );
    const ask = (input: string, answer: string): Outcome => {
      const o = repl.submit(input);
      if (o.type !== "request") throw new Error(`expected a request, got ${o.type}`);
      return repl.answer(answer);
    };
    // The tour's Host.AskName: plain text, numbers and Bool-looking text are Strings.
    expect(repl.submit("Host.AskName")).toMatchObject({
      expects: { type: "String", example: "Ada", help: expect.stringMatching(/plain text/) },
    });
    expect(text(repl.answer("test"))).toBe('"test"');
    expect(text(ask("Host.AskName", "  Ada Lovelace "))).toBe('"Ada Lovelace"');
    expect(text(ask("Host.AskName", "42"))).toBe('"42"');
    expect(text(ask("Host.AskName", "false"))).toBe('"false"');
    expect(text(ask("Host.Alias", "007"))).toBe('"007"');
    // An explicit literal keeps its meaning: quotes and escapes are read.
    expect(text(ask("Host.AskName", '"Ada"'))).toBe('"Ada"');
    expect(text(ask("Host.AskName", '"say \\"hi\\"\\n"'))).toBe('"say \\"hi\\"\\n"');
    expect(repl.submit("Host.AskName").type).toBe("request");
    expect(errorOf(repl.answer('"open')).message).toMatch(/Unterminated string/);
    expect(errorOf(repl.answer('"a" b')).message).toMatch(/leave out the quotes/);
    expect(errorOf(repl.answer("  ")).message).toMatch(/expects a String.*""/);
    expect(text(repl.answer('""'))).toBe('""');
    // Numbers keep their type: an Int is exact, a whole number answers a Float.
    expect(text(ask("Host.Age", "123456789012345678901234567890"))).toBe(
      "123456789012345678901234567890",
    );
    expect(repl.submit("Host.Age").type).toBe("request");
    expect(errorOf(repl.answer("test")).message).toBe(
      "Host.Age expects an Int, like 42; got `test`",
    );
    expect(errorOf(repl.answer("4.5")).message).toBe(
      "Host.Age expects an Int, like 42; 4.5 is a Float",
    );
    expect(errorOf(repl.answer('"42"')).message).toMatch(
      /expects an Int, like 42; got the String "42"/,
    );
    expect(text(repl.answer("-7"))).toBe("-7");
    expect(text(ask("Host.Flag", "false"))).toBe("false");
    // Structures: each part read as its type, a String part bare or quoted.
    expect(text(ask("Host.Pt", "{ x: 1, y: 2.5 }"))).toBe("{ x: 1.0, y: 2.5 }");
    expect(text(ask("Host.Names", '[Ada, Grace Hopper, "a, b"]'))).toBe(
      '["Ada", "Grace Hopper", "a, b"]',
    );
    expect(text(ask("Host.Pair", "(Ada, 36)"))).toBe('("Ada", 36)');
    expect(text(ask("Host.Pick", "Some(Circle(2))"))).toBe("Some(Circle(2.0))");
    expect(text(ask("Host.Pick", "None"))).toBe("None");
    expect(text(ask("Host.Try", "Ok(3)"))).toBe("Ok(3)");
    expect(text(ask("Host.Try", "Err(Missing)"))).toBe("Err(Missing)");
    expect(repl.submit("Host.Pt").type).toBe("request");
    expect(errorOf(repl.answer("{ x: 1 }")).message).toMatch(/Missing field y/);
    expect(errorOf(repl.answer("{ x: 1, y: 2, z: 3 }")).message).toMatch(/No field z/);
    expect(errorOf(repl.answer("(1, 2)")).message).toMatch(
      /expects a \{ x: Float, y: Float \}, like \{ x: 3\.14, y: 3\.14 \}; got a tuple/,
    );
    expect(text(repl.answer("{ y: 0, x: 1 }"))).toBe("{ x: 1.0, y: 0.0 }");
    expect(repl.submit("Host.Pair").type).toBe("request");
    expect(errorOf(repl.answer("(Ada)")).message).toMatch(/got 1 item/);
    expect(errorOf(repl.answer("(Ada, x)")).message).toMatch(/Expected an Int, like 42, got `x`/);
    expect(repl.cancel().type).toBe("cancelled");
    // A generic answer type is unknown: a literal, a lone bare word a String.
    expect(repl.submit("Box.Get")).not.toHaveProperty("expects");
    expect(text(repl.answer("test"))).toBe('"test"');
    expect(text(ask("Box.Get", "42"))).toBe("42");
    expect(text(ask("Box.Get", "false"))).toBe("false");
    expect(text(ask("Box.Get", "1.5"))).toBe("1.5");
    expect(text(ask("Box.Get", "Circle(1.0)"))).toBe("Circle(1.0)");
    expect(repl.submit("Box.Get").type).toBe("request");
    expect(errorOf(repl.answer("hello world")).message).toMatch(
      /to answer the text "hello world", put it in quotes/,
    );
  });

  it("parses with an expectation and hints at it", () => {
    const op = "Host.Ask";
    expect(parseAnswer("test", undefined, { op, type: { kind: "string" } })).toBe("test");
    expect(parseAnswer("3", undefined, { op, type: { kind: "float" } })).toBe(3);
    expect(parseAnswer("3", undefined, { op, type: { kind: "int" } })).toBe(3n);
    expect(() => parseAnswer("()", undefined, { op, type: { kind: "bool" } })).toThrow(
      "Host.Ask expects a Bool, like true; got a tuple",
    );
    const types = {
      Id: {
        name: "Id",
        module: "main",
        visibility: "public",
        kind: "alias",
        type_params: [],
        target: { kind: "int" },
      },
    } as const;
    expect(
      parseAnswer("7", undefined, { op, type: { kind: "named", ref: "Id", args: [] }, types }),
    ).toBe(7n);
    expect(
      hintFor({ op, type: { kind: "list", item: { kind: "string" } }, written: "List<String>" }),
    ).toEqual({
      type: "List<String>",
      example: '["Ada"]',
      help: 'Write it as a Telos value, like ["Ada"].',
    });
  });

  it("error sets: a group's errors answer as constructors, a named set does not", () => {
    const telos = TelosWasm.instantiateSync(module);
    const ctors = constructorsOf(
      telos,
      "error Io {\n    Missing(path: String)\n    Denied\n}\nerror Lookup = ..Io | Gone\nerror Gone",
    );
    expect(formatValue(parseAnswer('Err(Missing("a"))', ctors))).toBe('Err(Missing("a"))');
    expect(formatValue(parseAnswer("Err(Denied)", ctors))).toBe("Err(Denied)");
    expect(formatValue(parseAnswer("Err(Gone)", ctors))).toBe("Err(Gone)");
    expect(() => parseAnswer("Err(Lookup)", ctors)).toThrow(/Cannot write Lookup/);
  });

  it("error sets, recovery, guards and caused_by across inputs", () => {
    const repl = newEngine();
    expect(repl.submit("error Io {\n    Missing(path: String)\n    Denied\n}")).toEqual({
      type: "defined",
      names: ["Io"],
    });
    expect(repl.definitions()).toMatchObject([
      { name: "Io", kind: "errorset", declares: ["Missing", "Denied"] },
    ]);
    repl.submit("error Gone\nerror Lookup = ..Io | Gone");
    repl.submit(
      'fn open(n: Int) -> Result<Int, Lookup> {\n    match n {\n        0 => Missing("x")\n        1 => Denied\n        2 => Gone\n        _ => n\n    }\n}',
    );
    repl.submit(
      'fn safe(n: Int) -> Result<Int, Gone> {\n    match ({\n        let v = open(n)!\n        v * 10\n    }) {\n        Ok(v) => v\n        Err(Missing(p)) ?> p == "x" => -1\n        Err(Missing(_)) => -2\n        Err(Denied as e) => Gone caused_by e\n        Err(e) => e\n    }\n}',
    );
    expect(text(repl.submit("safe(4)"))).toBe("Ok(40)");
    expect(text(repl.submit("safe(0)"))).toBe("Ok(-1)");
    expect(text(repl.submit("safe(1)"))).toBe("Err(Gone)");
    expect(text(repl.submit("safe(2)"))).toBe("Err(Gone)");
    expect(text(repl.submit("match open(3) {\n    Ok(v) => v\n    Err(_) => 0\n}"))).toBe("3");
    expect(errorOf(repl.submit("Lookup")).message).toMatch(/named error set/);
    // Redefining one error the group declares is a conflict the checker reports,
    // and the session keeps the group.
    expect(errorOf(repl.submit("error Denied(why: String)")).kind).toBe("check");
    expect(repl.definitions().map((d) => d.name)).toContain("Io");
  });
});

describe("classification", () => {
  it("tells definitions from expressions", () => {
    expect(isDefinition("fn f() { 1 }")).toBe(true);
    expect(isDefinition("// c\nmachine M for X {}")).toBe(true);
    expect(isDefinition("error Oops")).toBe(true);
    expect(isDefinition("error")).toBe(false);
    expect(isDefinition("let fn_x = 1\nfn_x")).toBe(false);
    expect(isDefinition("match x { _ => 1 }")).toBe(false);
  });
});

describe("REPL engine: indexed lists", () => {
  it("reads elements, with selectors and postfix operators chaining left to right", () => {
    const repl = newEngine();
    expect(text(repl.submit("let grid = [[1, 2], [3, 4]]\ngrid[1][0]"))).toBe("3");
    expect(text(repl.submit("let fs = [fn(x: Int) -> Int { x + 1 }]\nfs[0](41)"))).toBe("42");
    expect(text(repl.submit("let r = { rows: [[1, 2]] }\nr.rows[0][1]"))).toBe("2");
    expect(text(repl.submit("-[1, 2][0]"))).toBe("-1");
    expect(text(repl.submit("List.filled(2, List.filled(3, 0))"))).toBe("[[0, 0, 0], [0, 0, 0]]");
    expect(text(repl.submit("(List.filled(0, 1), [7][0])"))).toBe("([], 7)");
    expect(text(repl.submit("([1, 2] |> List.get(1), List.get([1], -1), List.get([1], 1))"))).toBe(
      "(Some(2), None, None)",
    );
  });

  it("reads a [ that starts a line as a list literal", () => {
    const repl = newEngine();
    expect(text(repl.submit("let xs = [1, 2]\nxs\n[0]"))).toBe("[0]");
    expect(text(repl.submit("let xs = [1, 2]\nlet y = xs[1]\n[y]"))).toBe("[2]");
    expect(text(repl.submit("let xs = [1, 2]\nxs[\n    1\n]"))).toBe("2");
  });

  it("updates places through mut bindings without touching copies", () => {
    const repl = newEngine();
    expect(text(repl.submit("let a = [1, 2]\nmut b = a\nb[0] = 9\n(a, b)"))).toBe(
      "([1, 2], [9, 2])",
    );
    expect(
      text(repl.submit("mut grid = List.filled(2, List.filled(2, 0))\ngrid[0][0] = 1\ngrid")),
    ).toBe("[[1, 0], [0, 0]]");
    expect(text(repl.submit("mut g = { rows: [[1, 2]] }\ng.rows[0][1] = 5\ng.rows"))).toBe(
      "[[1, 5]]",
    );
    expect(text(repl.submit('mut people = [{ name: "a" }]\npeople[0].name = "b"\npeople'))).toBe(
      '[{ name: "b" }]',
    );
    const order = [
      'mut order = ""',
      "mut grid = List.filled(2, List.filled(2, 0))",
      "let mark = fn(label: String, n: Int) -> Int {",
      '    order = "{order}{label}"',
      "    n",
      "}",
      'grid[mark("r", 1)][mark("c", 0)] = mark("v", 5)',
      "(order, grid)",
    ].join("\n");
    expect(text(repl.submit(order))).toBe('("rcv", [[0, 0], [5, 0]])');
  });

  it("reports out-of-range indices and negative counts at the input's [ and (", () => {
    const repl = newEngine();
    expect(errorOf(repl.submit("[10, 20, 30][3]"))).toMatchObject({
      kind: "runtime",
      line: 1,
      col: 13,
    });
    expect(errorOf(repl.submit("let xs = [1]\nxs[-1]"))).toMatchObject({
      kind: "runtime",
      line: 2,
      col: 3,
    });
    expect(
      errorOf(repl.submit("mut grid = List.filled(2, List.filled(2, 0))\ngrid[0][2] = 1")),
    ).toMatchObject({ kind: "runtime", line: 2, col: 8 });
    expect(errorOf(repl.submit("List.filled(-1, 0)"))).toMatchObject({
      kind: "runtime",
      line: 1,
      col: 12,
    });
    // REPL_LIMITS caps one list well below the runtime's default.
    expect(errorOf(repl.submit("List.filled(1000001, 0)"))).toMatchObject({
      kind: "runtime",
      line: 1,
      col: 12,
    });
    expect(text(repl.submit("List.filled(1000000, 0)[999999]"))).toBe("0");
    // Inside an earlier definition: attributed to it.
    repl.submit("fn at(xs: List<Int>, i: Int) -> Int {\n    xs[i]\n}");
    expect(errorOf(repl.submit("at([1], 1)"))).toMatchObject({
      kind: "runtime",
      inDefinition: "at",
      line: 2,
      col: 7,
    });
  });

  it("rejects bad indexing before anything runs", () => {
    const repl = newEngine();
    expect(errorOf(repl.submit('"abc"[0]'))).toMatchObject({ kind: "check", line: 1, col: 6 });
    expect(errorOf(repl.submit("[1][true]"))).toMatchObject({ kind: "check", line: 1 });
    expect(errorOf(repl.submit("List.filled(true, 0)"))).toMatchObject({ kind: "check", line: 1 });
    const immutable = errorOf(repl.submit("let xs = [1]\nxs[0] = 2"));
    expect(immutable).toMatchObject({ kind: "check", line: 2 });
    expect(immutable.message).toMatch(/mut/);
    expect(errorOf(repl.submit('mut xs = [1]\nxs[0] = "a"'))).toMatchObject({
      kind: "check",
      line: 2,
    });
  });

  it("rejects optional indexing, two indices and targets that are not places", () => {
    const repl = newEngine();
    expect(errorOf(repl.submit("let xs = Some([1])\nxs?[0]"))).toMatchObject({
      kind: "syntax",
      line: 2,
    });
    expect(errorOf(repl.submit("let g = [[1]]\ng[0, 0]"))).toMatchObject({
      kind: "syntax",
      line: 2,
    });
    expect(errorOf(repl.submit("[1][0] = 2"))).toMatchObject({ kind: "syntax", line: 1 });
  });
});

describe("starter examples", () => {
  // Steps that are meant to fail, hang or ask are listed explicitly.
  const answers: Record<string, string> = {
    host: "true",
    data: "Rect(3, 4)",
    ranges: "-2..5",
  };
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
    expect(run("lists")).toEqual([
      { type: "value", text: "(7, 0, None)" },
      { type: "value", text: "([1, 2, 3], [99, 2, 3], None)" },
      { type: "defined", names: ["replaced"] },
      { type: "value", text: '["a", "B", "c"]' },
      { type: "defined", names: ["without_ends"] },
      { type: "value", text: '["b", "c", "d", "a", "b"]' },
    ]);
    const ranges = EXAMPLES.find((e) => e.id === "ranges")?.steps ?? [];
    const repl = newEngine();
    expect(
      ranges.map((s) => {
        const o = repl.submit(s);
        return o.type === "request" ? repl.answer("-2..5") : o;
      }),
    ).toEqual([
      { type: "value", text: "(55, 0..0, 3..1, false)" },
      { type: "defined", names: ["size"] },
      { type: "value", text: '("negative digit", "zero", "digit", "small", "large")' },
      { type: "defined", names: ["Pick", "sum"] },
      { type: "value", text: "(-2..5, 12)" },
    ]);
    expect(run("recovery").slice(-2)).toEqual([
      { type: "value", text: "(Ok(40), Ok(-1), Err(Gone), Err(Gone))" },
      { type: "value", text: "3" },
    ]);
  });

  it("records and unions: values print with field names, answers name a union's constructor", () => {
    const repl = newEngine();
    const steps = EXAMPLES.find((e) => e.id === "data")?.steps ?? [];
    const outcomes = steps.map((s) => repl.submit(s));
    expect(outcomes.filter((o) => o.type === "value").map(text)).toEqual([
      '(12, "rect", "blank")',
      '{ langs: ["Telos", "Rust"], name: "Grace" }',
      "(Some(3), None, 7)",
    ]);
    expect(outcomes.at(-1)).toEqual({
      type: "request",
      effect: "Canvas",
      op: "Pick",
      args: ['"a shape?"'],
      expects: { type: "Shape", example: expect.any(String), help: expect.any(String) },
    });
    // Not a constructor of the session: refused, still waiting.
    expect(errorOf(repl.answer("Triangle")).message).toMatch(
      /^Canvas\.Pick expects a Shape, like .*; Triangle is not one of its constructors \(.*Rect.*\)$/,
    );
    expect(repl.answer("Rect(3, 4)")).toEqual({
      type: "value",
      text: "{ area: 12, shape: Rect(3, 4) }",
    });
    // Records and Option as answers, nested.
    repl.submit(
      [
        "effect Ask =",
        "    | Who -> { name: String, tags: List<String> }",
        "    | Hint -> Int??",
      ].join("\n"),
    );
    expect(repl.submit("(Ask.Who, Ask.Hint)").type).toBe("request");
    expect(repl.answer('{ tags: ["a"], name: "Ada" }').type).toBe("request");
    expect(repl.answer("Some(None)")).toEqual({
      type: "value",
      text: '({ name: "Ada", tags: ["a"] }, Some(None))',
    });
    // A record answer missing a field is refused and the run keeps waiting.
    expect(repl.submit("Ask.Who").type).toBe("request");
    expect(errorOf(repl.answer('{ name: "Ada" }')).kind).toBe("host");
    expect(repl.answer('{ name: "Bo", tags: [] }')).toEqual({
      type: "value",
      text: '{ name: "Bo", tags: [] }',
    });
  });
});

// Inclusive Int ranges `a..b` (spec §2.3.7).
describe("REPL engine: inclusive ranges", () => {
  const sum = (iterable: string): string =>
    text(newEngine().submit(`mut t = 0\nfor n in ${iterable} {\n    t = t + n\n}\nt`));

  it("loops over both bounds, with arithmetic binding tighter than ..", () => {
    expect(sum("1..3")).toBe("6");
    expect(sum("-2..-1")).toBe("-3");
    expect(sum("1 + 1..2 * 2")).toBe("9");
    expect(sum("3..1")).toBe("0");
  });

  it("matches integer literal range patterns, negative bounds included", () => {
    const repl = newEngine();
    repl.submit(
      'fn size(n: Int) -> String {\n    match n {\n        -9..-1 => "negative"\n        0 => "zero"\n        1..9 => "digit"\n        _ => "large"\n    }\n}',
    );
    expect(text(repl.submit("(size(-3), size(0), size(9), size(10))"))).toBe(
      '("negative", "zero", "digit", "large")',
    );
  });

  it("rejects chained ranges and ..=", () => {
    const repl = newEngine();
    expect(errorOf(repl.submit("1..2..3"))).toMatchObject({ kind: "syntax", line: 1 });
    expect(errorOf(repl.submit("1..=3"))).toMatchObject({ kind: "syntax", line: 1 });
  });
});

describe("REPL engine: tasks", () => {
  const LOG = "effect Log =\n    | Ev(label: String) -> Unit";
  const forkTwo = [
    "Task.scope(fn {",
    '    let a = Task.Fork(fn { Log.Ev("a") })',
    '    let b = Task.Fork(fn { Log.Ev("b") })',
    "    (a.Join, b.Join)",
    "})!",
  ].join("\n");

  it("asks for one request with its task, lists the others, and takes them in any order", () => {
    const repl = newEngine();
    repl.submit(LOG);
    expect(repl.submit(forkTwo)).toEqual({
      type: "request",
      effect: "Log",
      op: "Ev",
      args: ['"a"'],
      task: "0.0",
      waiting: [{ task: "0.1", effect: "Log", op: "Ev", args: ['"b"'] }],
      expects: { type: "Unit", example: "()", help: "Type () to continue." },
    });
    // Answer b first: choose it, then answer.
    expect(repl.choose(0)).toMatchObject({
      args: ['"b"'],
      task: "0.1",
      waiting: [{ task: "0.0" }],
    });
    expect(errorOf(repl.choose(5)).message).toMatch(/No such waiting request/);
    expect(repl.answer("()")).toEqual({
      type: "request",
      effect: "Log",
      op: "Ev",
      args: ['"a"'],
      task: "0.0",
      expects: { type: "Unit", example: "()", help: "Type () to continue." },
    });
    expect(text(repl.answer("()"))).toBe("((), ())");
  });

  it("a Wait: the chosen alternative wins and the other is reported withdrawn", () => {
    const repl = newEngine();
    repl.submit(
      [
        "type Next =",
        "    | Received(String)",
        "    | TimedOut",
        "fn next(incoming: Effect<Wait, String>) -> Effect<Wait, Next> {",
        "    let message = Effect<Wait>.Map(incoming, Received)",
        "    let timeout = Effect<Wait>.Map(Effect<Wait>.Sleep(seconds(5)), fn(unit) { TimedOut })",
        "    Effect<Wait>.Choose([message, timeout])",
        "}",
      ].join("\n"),
    );
    const ask = repl.submit('Effect.perform(next(Effect<Wait>.Receive("inbox")))');
    expect(ask).toMatchObject({ op: "Receive", task: "0", waiting: [{ op: "Sleep" }] });
    expect(repl.choose(0)).toMatchObject({ op: "Sleep", waiting: [{ op: "Receive" }] });
    expect(repl.answer("()")).toEqual({
      type: "value",
      text: "TimedOut",
      withdrawn: [{ task: "0", effect: "Wait", op: "Receive", args: ['"inbox"'] }],
    });
  });

  it("a failing task withdraws its sibling's request; cancel withdraws the others", () => {
    const telos = TelosWasm.instantiateSync(module);
    const repl = new ReplEngine(() => telos);
    repl.submit(`${LOG}\nerror Boom`);
    expect(
      repl.submit(
        [
          "Task.scope(fn {",
          '    let b = Task.Fork(fn { Log.Ev("b") })',
          "    let a = Task.Fork(fn { Boom })",
          "    (a.Join!, b.Join)",
          "})",
        ].join("\n"),
      ),
    ).toEqual({
      type: "value",
      text: "Err(Boom)",
      withdrawn: [{ task: "0.0", effect: "Log", op: "Ev", args: ['"b"'] }],
    });
    expect(repl.submit(forkTwo)).toMatchObject({ task: "0.0" });
    expect(repl.cancel()).toEqual({
      type: "cancelled",
      withdrawn: [{ task: "0.1", effect: "Log", op: "Ev", args: ['"b"'] }],
    });
    expect(telos.stats()).toEqual({ programs: 0, executions: 0, graphs: 0 });
  });
});
