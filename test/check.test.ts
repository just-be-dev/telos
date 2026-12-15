import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Check from "telos-js/reference/check";
import { load } from "telos-js/reference";
import { main as cli } from "../src/check/cli.ts";
import { parse } from "../src/parser.ts";

const example = (path: string) =>
  readFileSync(new URL(`../examples/${path}`, import.meta.url), "utf8");

const report = (source: string) => Check.checkProgram(parse(source));

/** `severity[code]@line` for each diagnostic. */
const found = (source: string) =>
  report(source).diagnostics.map((d) => `${d.severity}[${d.code}]@${d.loc?.line ?? "?"}`);

const verified = (source: string) => {
  const r = report(source);
  assert.strictEqual(
    r.status,
    "verified",
    r.diagnostics.map((d) => Check.formatDiagnostic(d)).join("\n"),
  );
  return r;
};

describe("static checker: accepted programs", () => {
  it("verifies every example without running it", () => {
    for (const file of ["approval.telos", "atm.telos", "checkers/checkers.telos"])
      verified(example(file));
  });

  it("infers and generalizes top-level functions", () => {
    const r = verified(`
fn id(x) { x }
fn pair() { (id(1), id("a")) }
fn even(n) { if n == 0 { true } else { odd(n - 1) } }
fn odd(n) { if n == 0 { false } else { even(n - 1) } }
fn apply(f, x) { f(x) }
fn inc() { apply(fn(n) { n + 1 }, 2) }
fn add(a: Int, b: Int) { a + b }
fn piped() { 1 |> add(2, _) }
fn counter() { mut x = 1
    x = x + 1
    let y: Int = x
    y }
`);
    assert.strictEqual(r.types["id"], "fn('a) -> 'a");
    assert.strictEqual(r.types["pair"], "fn() -> (Int, String)");
    assert.strictEqual(r.types["even"], "fn(Int) -> Bool");
    assert.strictEqual(r.types["inc"], "fn() -> Int");
  });

  it("infers error rows and checks them against Result declarations", () => {
    const r = verified(`
error A
error B
error NotFound(id: Int)
fn pick(n: Int) { if n == 0 { A } else { if n == 1 { B } else { n } } }
fn handled() { match pick(3) {
    Ok(n) => n
    Err(A) => 0
    Err(B) => 1
} }
fn find(n: Int) -> Result<Int, NotFound> { if n > 0 { n } else { NotFound(n) } }
fn propagate() -> Result<Int, NotFound> { find(1)! + 1 }
fn id_of() { match find(1) { Ok(n) => n
    Err(NotFound(id)) => id } }
fn captured() -> Result<Int, A> { Err(A) }
fn reraise() -> Result<Int, NotFound> { match find(1) { Ok(n) => n
    Err(e) => e } }
`);
    assert.strictEqual(r.types["pick"], "fn(Int) -> Result<Int, A | B>");
    assert.strictEqual(r.types["handled"], "fn() -> Int");
  });

  it("checks effects, implementations, resumes and live references", () => {
    const r = verified(`
error Nope
effect Ask =
    | Get -> Int
    | Put(n: Int) -> Unit
    | Try -> Result<Int, Nope>
impl const(n: Int) for Ask {
    Get => n
    Put(_) => ()
    Try => Nope
}
impl twice() for Ask {
    Get with resume => resume(1) + resume(2)
    Put(_) with resume => resume(())
    Try with resume => resume(Ok(0))
}
fn use() { Ask.Put(Ask.Get + 1)
    Ask.Get }
fn run() { (use() with const(3), use() with twice()) }
fn aliased() { (a.Get + 1) with const(3) as a }
fn live(a: Ask) { a.Get + 1 }
fn tried() { Ask.Try! with const(1) }
`);
    assert.strictEqual(r.types["use"], "fn() -> Int requires Ask");
    assert.strictEqual(r.types["tried"], "fn() -> Result<Int, Nope>");
  });

  it("checks machine transitions and replies", () => {
    verified(`
effect C =
    | Inc -> Unit
    | Read -> Int
machine counter() for C {
    state = Int
    initial 0
    n, Inc => n + 1
    n, Read => (n, n)
}
machine toggle() {
    effect =
        | Flip
        | Peek -> Bool
    state =
        | Off
        | On
    initial Off
    Off, Flip => On
    On, Flip => Off
    Off, Peek => (Off, false)
    On, Peek => (On, true)
}
fn f() { C.Inc
    C.Read }
fn h() { Toggle.Flip
    Toggle.Peek }
fn g() { (f() with counter(), h() with toggle()) }
`);
  });
});

describe("static checker: rejected programs", () => {
  const rejects = (source: string, ...expected: Array<string>) => {
    assert.strictEqual(report(source).status, "rejected");
    assert.deepStrictEqual(found(source), expected);
  };

  it("names, declarations and annotations", () => {
    rejects(`fn f() { y }`, "error[unknown-name]@1");
    rejects(`fn f() { 1 }\nfn f() { 2 }`, "error[duplicate-declaration]@2");
    rejects(`fn f(x: Foo) { x }`, "error[unknown-type]@1");
    rejects(`error A\nfn f(x: A) { x }`, "error[error-type-position]@2");
    rejects(`fn f() -> String { 1 }`, "error[type-mismatch]@1");
    rejects(`fn f() { let x: String = 1\n x }`, "error[type-mismatch]@1");
    rejects(`fn f() { let x = 1\n x = 2 }`, "error[immutable-assign]@2");
    rejects(`fn f() { mut x = 1\n x = "s" }`, "error[type-mismatch]@2");
  });

  it("operators, conditionals and calls", () => {
    rejects(`fn f() { 1 + "a" }`, "error[type-mismatch]@1");
    rejects(`fn f() { -"a" }`, "error[type-mismatch]@1");
    rejects(`fn f() { 1 == "a" }`, "error[type-mismatch]@1");
    rejects(`fn f() { f == f }`, "error[not-comparable]@1");
    rejects(`fn f(b: Bool) { if b { 1 } }`, "error[if-without-else]@1");
    rejects(`fn f(b: Bool) { if b { 1 } else { "a" } }`, "error[type-mismatch]@1");
    rejects(`fn f() { if 1 { 1 } else { 2 } }`, "error[type-mismatch]@1");
    rejects(`fn g(a, b) { a }\nfn f() { g(1) }`, "error[arity]@2");
    rejects(`fn f() { 1(2) }`, "error[not-callable]@1");
    rejects(
      `fn apply(f, x) { f(x) }\nfn main() { apply(fn(n) { n + 1 }, "s") }`,
      "error[type-mismatch]@2",
    );
  });

  it("errors, results and propagation", () => {
    rejects(`error Boom\nfn f() -> Int { Boom }`, "error[no-error-layer]@2");
    rejects(
      `error Boom\nerror Bang\nfn f(b: Bool) -> Result<Int, Boom> { if b { 1 } else { Bang } }`,
      "error[undeclared-error]@3",
    );
    rejects(`fn g() { 1! }`, "error[propagate-non-result]@1");
    rejects(
      `error Boom\nfn f() -> Result<Int, Boom> { Boom }\nfn g() -> Result<Int, Never> { f()! }`,
      "error[undeclared-error]@3",
    );
    rejects(`error A\nfn f() -> Result<Int, A> { 1 }`, "error[missing-ok]@2");
    rejects(`fn f() { Err(1) }`, "error[err-operand]@1");
    rejects(`error N(id: Int)\nfn f() -> Result<Int, N> { N("x") }`, "error[type-mismatch]@2");
  });

  it("patterns and coverage", () => {
    rejects(
      `error A\nerror B\nfn f(n: Int) { if n == 0 { A } else { if n == 1 { B } else { n } } }\nfn g() { match f(3) { Ok(n) => n\n Err(A) => 0 } }`,
      "error[non-exhaustive]@4",
    );
    rejects(`fn g(n: Int) { match n { _ => 0\n 1 => 1 } }`, "error[unreachable]@2");
    rejects(`fn g(b: Bool) { match b { true => 0 } }`, "error[non-exhaustive]@1");
    rejects(`fn g(n: Int) { match n { "a" => 0\n _ => 1 } }`, "error[pattern]@1");
  });

  it("effects, implementations and machines", () => {
    const ask = `effect Ask =\n    | Get -> Int\n    | Put(n: Int) -> Unit\n`;
    rejects(`${ask}fn f() { Ask.Put("x") }`, "error[type-mismatch]@4");
    rejects(`${ask}fn f() { Ask.Nope }`, "error[unknown-operation]@4");
    rejects(`impl x() for Nope { Get => 1 }`, "error[unknown-effect]@1");
    rejects(`${ask}impl x() for Ask { Get => 1 }`, "error[handler]@4");
    rejects(
      `${ask}impl x(n: String) for Ask {\n Get => n\n Put(_) => () }`,
      "error[type-mismatch]@5",
    );
    rejects(`fn f() { 1 with 2 }`, "error[handler]@1");
    rejects(
      `${ask}impl k(n: Int) for Ask {\n Get => n\n Put(_) => () }\nfn f() { Ask.Get with k }`,
      "error[handler]@7",
    );
    rejects(
      `error Nope\neffect E =\n    | Get -> Int\nimpl x() for E { Get => Nope }`,
      "error[no-error-layer]@4",
    );
    const tick = `effect T =\n    | Tick -> Unit\n    | Read -> Int\n`;
    const machine = (clauses: string) =>
      `${tick}machine m() for T {\n    state =\n        | A\n        | B\n    initial A\n${clauses}\n}`;
    rejects(
      machine(`    A, Tick => 3\n    B, Tick => A\n    s, Read => (s, 0)`),
      "error[machine]@9",
    );
    rejects(machine(`    A, Tick => B\n    s, Read => (s, 0)`), "error[non-exhaustive]@4");
    rejects(machine(`    _, Tick => A\n    s, Read => s`), "error[machine]@10");
    rejects(machine(`    _, Tick => A\n    s, Read => (s, "x")`), "error[type-mismatch]@10");
  });
});

describe("static checker: warnings and incomplete checks", () => {
  it("warns about discarded results and literal-only clause coverage", () => {
    const discarded = report(`error A\nfn f() -> Result<Int, A> { Ok(1) }\nfn g() { f()\n 2 }`);
    assert.strictEqual(discarded.status, "verified");
    assert.deepStrictEqual(
      found(`error A\nfn f() -> Result<Int, A> { Ok(1) }\nfn g() { f()\n 2 }`),
      ["warning[unused-result]@3"],
    );
    assert.deepStrictEqual(
      found(
        `effect Ask =\n    | Get(n: Int) -> Int\nimpl x() for Ask {\n Get(1) => 1\n Get(2) => 2\n}`,
      ),
      ["warning[non-exhaustive]@3"],
    );
  });

  it("reports what it cannot establish instead of verifying it", () => {
    const failInSetup = report(
      `error A\neffect Ask =\n    | Get -> Int\nimpl x() for Ask {\n    let a = A\n    Get => 1\n}`,
    );
    assert.strictEqual(failInSetup.status, "incomplete");
    assert.deepStrictEqual(
      failInSetup.diagnostics.map((d) => d.code),
      ["unchecked"],
    );
    const ambiguous = report(
      `effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x) { x.Get }`,
    );
    assert.strictEqual(ambiguous.status, "incomplete");
  });
});

describe("static checker: Effect API and CLI", () => {
  it("never runs script code", () => {
    // Running main would not terminate; checking it returns at once.
    verified(`fn forever(n: Int) -> Int { forever(n + 1) }\nfn main() -> Int { forever(0) }`);
  });

  it.effect("check reports diagnostics without failing", () =>
    Effect.gen(function* () {
      const r = yield* Check.check(`fn f() { 1 + "a" }`);
      assert.strictEqual(r.status, "rejected");
      assert.strictEqual(r.diagnostics[0]?.loc?.line, 1);
    }),
  );

  it.effect("check fails with TelosSyntaxError on unparsable input", () =>
    Effect.gen(function* () {
      const error = yield* Effect.flip(Check.check(`fn (`));
      assert.strictEqual(error._tag, "TelosSyntaxError");
    }),
  );

  it.effect("loadChecked gates loading on the report; runtime is unchanged", () =>
    Effect.gen(function* () {
      const program = yield* Check.loadChecked(example("approval.telos"));
      assert.deepStrictEqual(program.call("main"), load(example("approval.telos")).call("main"));
      const rejected = yield* Effect.flip(Check.loadChecked(`fn f() -> Int { 1 + "one" }`));
      assert.strictEqual(rejected._tag, "TelosTypeError");
      assert.strictEqual(rejected._tag === "TelosTypeError" && rejected.status, "rejected");
      const unchecked = `effect A =\n    | Get -> Int\neffect B =\n    | Get -> Int\nfn f(x) { x.Get }`;
      const incomplete = yield* Effect.flip(Check.loadChecked(unchecked));
      assert.strictEqual(incomplete._tag === "TelosTypeError" && incomplete.status, "incomplete");
      yield* Check.loadChecked(unchecked, { allowIncomplete: true });
    }),
  );

  it.effect("the CLI exits 0, 1, 2 or 64", () =>
    Effect.gen(function* () {
      const quiet = <A, E>(eff: Effect.Effect<A, E>) =>
        Effect.acquireUseRelease(
          Effect.sync(() => {
            const log = console.log;
            console.log = () => {};
            return log;
          }),
          () => eff,
          (log) => Effect.sync(() => (console.log = log)),
        );
      const dir = new URL("../examples/", import.meta.url).pathname;
      assert.strictEqual(yield* quiet(cli(["--reference", `${dir}atm.telos`])), 0);
      assert.strictEqual(yield* quiet(cli(["--reference", `${dir}run.js`])), 1);
      const errs = console.error;
      console.error = () => {};
      try {
        assert.strictEqual(yield* quiet(cli([])), 64);
      } finally {
        console.error = errs;
      }
    }),
  );
});
