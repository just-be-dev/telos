import { Effect } from "effect";
import { describe, expect, it } from "vitest";
import { ReplEngine, isDefinition } from "../repl/engine.ts";
import { EXAMPLES } from "../repl/examples.ts";
import { TelosWasm } from "../src/wasm/index.ts";
import { readWasm } from "../src/wasm/node.ts";
import { LANDING_RESULT, LANDING_SOURCE } from "../site/source.ts";
import { lessons, pathFor } from "../site/tour/lessons.ts";
import { initialValues, sourceOf, trace, type Example, type Values } from "../site/tour/trace.ts";

// The page runs the Rust runtime (Wasm); the static checks use its checker too.
const module = new WebAssembly.Module(readWasm());
const telos = TelosWasm.instantiateSync(module);

const expectVerified = (label: string, source: string) => {
  const report = telos.check(source);
  expect(
    report.status,
    `${label}:\n${report.diagnostics.map((d) => d.rendered ?? d.message).join("\n")}`,
  ).toBe("verified");
};

describe("landing example", () => {
  it("prints what the page says it prints", () => {
    const repl = ReplEngine.fromModule(module);
    expect(repl.submit(LANDING_SOURCE).type).toBe("defined");
    expect(repl.submit("main()")).toEqual({ type: "value", text: LANDING_RESULT });
  });

  it("passes the static checker", () => {
    expectVerified("landing", LANDING_SOURCE);
  });

  // The edits the page suggests under the editor, and what it says each one does.
  const edited = (from: string, to: string) => {
    expect(LANDING_SOURCE).toContain(from);
    return LANDING_SOURCE.replace(from, to);
  };

  it("answers differently with another handler value", () => {
    const repl = ReplEngine.fromModule(module);
    repl.submit(edited("fixed_stock(1)", "fixed_stock(12)"));
    expect(repl.submit("main()")).toEqual({ type: "value", text: '"tea: 12 left"' });
  });

  it("asks the host when the handler is deleted", () => {
    const repl = ReplEngine.fromModule(module);
    repl.submit(edited(" given fixed_stock(1)", ""));
    expect(repl.submit("main()")).toMatchObject({ type: "request", effect: "Shop", op: "Stock" });
    expect(repl.answer("12")).toEqual({ type: "value", text: '"tea: 12 left"' });
  });

  it("rejects a signature that hides the effect", () => {
    const report = telos.check(edited("requires Shop", "requires {}"));
    expect(report.status).toBe("rejected");
  });
});

describe("language tour", () => {
  const results: Record<string, string> = {
    "": '"Hello, Ada!"',
    values: "(42, false)",
    choices:
      '{ alert: "plenty left", perk: Some("free poster"), price: 12, queue: "almost there", seat: "come in", size: "small" }',
    functions: '{ delayed: "skipped", named: 7, partial: 8, passed: 45, piped: 7, trailing: 45 }',
    patterns: '{ decision: "discuss", pack: "sunglasses", queue: "almost there" }',
    unions: "3",
    effects: "(42, true)",
    handlers: '"Hello, Ada!"',
    state: "((10, 11), (12, 13))",
    machines: "(true, false)",
    errors: "(Ok(40), Err(Missing))",
    recovery: "(20, 15)",
  };
  it("gives each lesson its own URL", () => {
    expect(new Set(lessons.map(pathFor)).size).toBe(lessons.length);
  });
  for (const { slug, source } of lessons) {
    it(`runs ${slug || "the opening lesson"} in a fresh interpreter`, () => {
      const repl = ReplEngine.fromModule(module);
      let out = repl.submit(source);
      if (out.type === "defined") {
        expectVerified(slug, source);
        out = repl.submit("main()");
      }
      if (slug === "" || slug === "effects") {
        expect(out).toMatchObject({
          type: "request",
          effect: slug === "" ? "Host" : "Seats",
          expects: { type: slug === "" ? "String" : "Int" },
        });
        // The opening lesson's name is plain text: no quotes needed.
        out = repl.answer(slug === "" ? "Ada" : "42");
      }
      expect(out).toEqual({ type: "value", text: results[slug] });
    });
  }
});

describe("tour sections", () => {
  // Each lesson's forms, their inputs, the watched expressions in the order they ran (by position
  // in the source; the ones left out never ran) and the result.
  type Row = readonly [ReadonlyArray<string>, ReadonlyArray<number>, string];
  const expected: Record<string, Record<string, ReadonlyArray<Row>>> = {
    choices: {
      "condition ? value": [
        [["3"], [0, 1], 'Some("selling fast")'],
        [["8"], [0], "None"],
      ],
      "value ?> condition": [
        [["3"], [1, 0], 'Some("selling fast")'],
        [["8"], [1], "None"],
      ],
      "condition ? value ?? fallback": [
        [["6", "4"], [0, 1], '"come in"'],
        [["6", "7"], [0, 2], '"join the waitlist"'],
        [["2", "4"], [0, 2], '"join the waitlist"'],
        [["2", "7"], [0, 2], '"join the waitlist"'],
      ],
      "value ?> condition ?? fallback": [
        [["8"], [1, 0], "72"],
        [["2"], [1, 2], "24"],
      ],
      "optional ?? fallback": [
        [["None", 'Some("Ada")'], [0, 1], '"Ada"'],
        [["None", "None"], [0, 1, 2], '"Guest"'],
        [['Some("Ace")', 'Some("Ada")'], [0], '"Ace"'],
        [['Some("Ace")', "None"], [0], '"Ace"'],
      ],
      "condition ? return value": [
        [["0"], [0, 1], '"sold out"'],
        [["5"], [0, 2], '"5 seats left"'],
      ],
      "match { condition => value }": [
        [["15"], [0, 2, 3], '"teen"'],
        [["8"], [0, 1], '"child"'],
        [["40"], [0, 2, 4], '"adult"'],
      ],
      "pattern ?> condition => value": [
        [["Some(2)"], [0, 1], '"almost there"'],
        [["Some(9)"], [0, 2], '"number 9 in line"'],
        [["None"], [3], '"not in the queue"'],
      ],
    },
    functions: {
      "fn name(param: Type) -> Type { body }": [
        [["2"], [1, 2, 0], "12"],
        [["5"], [1, 2, 0], "24"],
      ],
      "fn(param) { body }": [
        [["20"], [1, 0], "17"],
        [["12"], [1, 0], "9"],
      ],
      "fn { body }": [
        [["6"], [1, 0, 2], '"6 seats left"'],
        [["0"], [1, 3], '"sold out"'],
      ],
      "f(a, fn(x) { body })": [
        [["5"], [0, 0], "45"],
        [["2"], [0, 0], "18"],
      ],
      "f(a) { body }": [
        [["true"], [1], '"sent"'],
        [["false"], [0], '"skipped"'],
      ],
      "f(a) fn(x) { body }": [
        [["5"], [0, 0], "45"],
        [["2"], [0, 0], "18"],
      ],
      "f(a, _)": [
        [["4"], [1, 2, 0], "8"],
        [["9"], [1, 2, 0], "18"],
      ],
      "value |> f(a)": [
        [["|>"], [1, 2, 0], "7"],
        [["<|"], [1, 2, 0], "-7"],
      ],
      "body <- f(a)": [
        [["true"], [2, 1], '"sent"'],
        [["false"], [2, 0], '"skipped"'],
      ],
      "body -> f(a)": [
        [["1"], [1, 0, 0], "43"],
        [["10"], [1, 0, 0], "52"],
      ],
      "value |> f <- g": [
        [["3"], [1, 0, 1, 0], "16"],
        [["8"], [1, 0, 1, 0], "36"],
      ],
    },
    patterns: {
      "match value { pattern => result }": [
        [['"amber"'], [1], '"slow down"'],
        [['"red"'], [0], '"stop"'],
        [['"blue"'], [3], '"call for repairs"'],
      ],
      "match { condition => result }": [
        [["false", "31"], [0, 2, 3], '"sunglasses"'],
        [["false", "12"], [0, 2, 4], '"jacket"'],
        [["true", "31"], [0, 1], '"umbrella"'],
        [["true", "12"], [0, 1], '"umbrella"'],
      ],
      "pattern ?> condition => result": [
        [['("tea", 12)'], [0, 1], '"12 teas, in an urn"'],
        [['("tea", 2)'], [0, 2], '"2 teas, in cups"'],
        [['("cake", 12)'], [3], '"no cake today"'],
      ],
      "low..high => result": [
        [["9"], [1], '"take the stairs"'],
        [["0"], [0], '"lobby"'],
        [["14"], [2], '"take the lift to 14"'],
      ],
      "pattern | pattern => result": [
        [["(0, 3)"], [0], '"a shutout, by 3"'],
        [["(2, 0)"], [0], '"a shutout, by 2"'],
        [["(1, 1)"], [1], '"both sides scored"'],
      ],
      "(pattern, pattern) => result": [
        [["true", "3"], [1], '"borrow 3"'],
        [["true", "0"], [0], '"nothing to borrow"'],
        [["false", "3"], [2], '"join first"'],
        [["false", "0"], [0], '"nothing to borrow"'],
      ],
      "Variant(pattern) => result": [
        [["Shipped(3)"], [1], '"3 days away"'],
        [["Packed"], [0], '"waiting for the van"'],
        [['Returned("torn")'], [2], '"came back: torn"'],
      ],
      "{ field, field: pattern, ..rest } => result": [
        [['{ name: "Ada", vip: true, seat: 4 }'], [0], '("front row, Ada", { seat: 4 })'],
        [['{ name: "Bo", vip: false, seat: 9 }'], [1], '("welcome, Bo", { seat: 9 })'],
      ],
      "Some((pattern, pattern)) => result": [
        [['Some(("key", 1))'], [0], '"one key"'],
        [['Some(("coin", 5))'], [1], '"5 of coin"'],
        [["None"], [2], '"nothing"'],
      ],
      "pattern as name => result": [
        [["Some((3, 4))"], [0], "(3, (3, 4))"],
        [["None"], [1], "(0, (0, 0))"],
      ],
      "let pattern = value": [
        [["(6, 7)"], [0, 1], '(210, { currency: "EUR" })'],
        [["(2, 9)"], [0, 1], '(90, { currency: "EUR" })'],
      ],
    },
  };
  const sections = lessons.flatMap(({ slug, sections = [] }) =>
    sections.map((section) => ({ slug, ...section })),
  );

  const combinations = ({ inputs }: Example): ReadonlyArray<Values> =>
    inputs.reduce<ReadonlyArray<Values>>(
      (all, { name, values }) =>
        all.flatMap((rest) => values.map((value) => ({ ...rest, [name]: value }))),
      [{}],
    );

  /** What the source the reader sees gives, without any probes. */
  const plain = (source: string) => {
    const repl = ReplEngine.fromModule(module);
    return source
      .split("\n\n")
      .map((input) => repl.submit(input))
      .at(-1);
  };

  it("covers every section, starting from the first inputs", () => {
    expect(sections.map(({ slug, form }) => [slug, form])).toEqual(
      Object.entries(expected).flatMap(([slug, forms]) =>
        Object.keys(forms).map((form) => [slug, form]),
      ),
    );
    for (const { example } of sections) {
      expect(combinations(example)[0]).toEqual(initialValues(example));
    }
  });

  // The page's sections share one session, so these do too.
  const shared = ReplEngine.fromModule(module);
  const run = (example: Example, values: Values) =>
    trace(example, values, (step) =>
      Effect.sync(() =>
        step.type === "submit" ? shared.submit(step.input) : shared.answer(step.text),
      ),
    );

  for (const { slug, form, example } of sections) {
    it(`${slug}: \`${form}\` runs only what the page says it runs`, async () => {
      const rows = [];
      for (const values of combinations(example)) {
        const traced = await Effect.runPromise(run(example, values));
        expect(plain(sourceOf(example, values))).toEqual({ type: "value", text: traced.result });
        rows.push([Object.values(values), traced.steps.map(({ mark }) => mark), traced.result]);
      }
      expect(rows).toEqual(expected[slug]?.[form]);
    });
  }

  it("reports an error in the example instead of a result", async () => {
    const broken = { code: "‹1› ? 2", inputs: [] };
    expect(await Effect.runPromise(run(broken, {}))).toMatchObject({ steps: [], ok: false });
  });
});

describe("REPL starter examples", () => {
  // A session accumulates definitions, so each example's definition steps are
  // checked together as one program.
  for (const example of EXAMPLES) {
    const definitions = example.steps.filter(isDefinition);
    if (definitions.length === 0) continue;
    it(`"${example.title}" definitions pass the static checker`, () => {
      expectVerified(example.id, definitions.join("\n"));
    });
  }
});
