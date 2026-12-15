// The evaluation corpus shared with the Rust runtime (crates/telos-runtime). Every
// program of the syntax corpus (test/syntax-corpus.ts) that parses and declares a
// zero-argument `main`, plus the hand-written cases below, is run with `call("main")`
// on this interpreter and recorded with its value or error.
// test/rust-runtime.test.ts checks that the fixture is current;
// crates/telos-runtime/tests/corpus.rs checks that the Rust runtime agrees with it.
// Regenerate with `node scripts/runtime-corpus.ts`.

import { TelosError } from "../src/errors.ts";
import { declarationsInScope } from "../src/machine.ts";
import { load } from "../src/program.ts";
import { parse } from "../src/parser.ts";
import { inferRequirements } from "../src/requirements.ts";
import { formatValue } from "../src/values.ts";
import { corpusSources } from "./syntax-corpus.ts";

export const RUNTIME_FIXTURE_PATH = "crates/telos-runtime/tests/fixtures/eval.txt";

// Values, closures, direct calls, holes, pipes, short-circuiting, evaluation order,
// expected errors and defects, each with the result or position the reference reports.
const HAND_WRITTEN: ReadonlyArray<string> = [
  // Values and operators.
  'fn main() { (1, -2, "a\\"b\\n", true, (), (3, (4, 5))) }',
  "fn main() { 9223372036854775807 + 1 }",
  "fn main() { -9223372036854775807 - 1 - 1 }",
  "fn main() { 123456789012345678901234567890 * 98765432109876543210 }",
  "fn main() { (2 * 3 + 4 - -5, 7 < 8, 8 <= 8, 9 > 10, 10 >= 11) }",
  "fn main() { -(99999999999999999999 - 99999999999999999998) }",
  'fn main() { (1 == 1, "a" != "b", (1, "x") == (1, "x"), () == (), true == false) }',
  "fn main() { 100000000000000000000 == 100000000000000000000 }",
  // Blocks, bindings, shadowing and mutable cells.
  "fn main() {\n  let x = 1\n  let y = { let x = 2\n x + 10 }\n  (x, y)\n}",
  "fn main() {\n  let x = 1\n  let f = fn() { x }\n  let x = 2\n  (f(), x)\n}",
  "fn main() {\n  mut n = 0\n  let inc = fn() { n = n + 1 }\n  inc()\n  inc()\n  n\n}",
  "fn counter() {\n  mut n = 0\n  fn(bump) {\n    if bump { n = n + 1 }\n    n\n  }\n}\nfn main() {\n  let c = counter()\n  let other = counter()\n  c(true)\n  c(true)\n  (c(false), other(false), other(true))\n}",
  "fn main() {\n  mut x = 1\n  x = 2\n}",
  "fn main() {\n  let _ = 5\n}",
  "fn main() { {} }",
  "fn main() { let a = 1 }",
  // Closures and higher-order functions.
  "fn compose(f, g) { fn(x) { g(f(x)) } }\nfn inc(x) { x + 1 }\nfn dbl(x) { x * 2 }\nfn main() { compose(inc, dbl)(5) }",
  "fn adder(n) { fn(x) { x + n } }\nfn main() {\n  let add2 = adder(2)\n  let add5 = adder(5)\n  (add2(1), add5(1), adder(10)(1))\n}",
  "fn main() { fn(x) { x } }",
  "fn f() { 1 }\nfn main() { (f, Ok, Err) }",
  "fn main() {\n  let make = fn(n) { fn() { n } }\n  let a = make(1)\n  let b = make(2)\n  (b(), a())\n}",
  // Recursion.
  "fn fact(n) { if n == 0 { 1 } else { n * fact(n - 1) } }\nfn main() { fact(30) }",
  "fn even(n) { if n == 0 { true } else { odd(n - 1) } }\nfn odd(n) { if n == 0 { false } else { even(n - 1) } }\nfn main() { (even(10), odd(7), even(3)) }",
  "fn fib(n) { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }\nfn main() { fib(15) }",
  // Holes and partial application.
  "fn f(a, b, c) { (a, b, c) }\nfn main() { (f(1, _, 3)(2), f(_, 2, _)(1, 3), f(1, _, _)(2, 3)) }",
  "fn f(a, b) { a - b }\nfn main() {\n  let g = f(_, 1)\n  let h = g(_)\n  (g, h(10))\n}",
  "error Bad(code: Int)\nfn main() { Bad(_)(3) }",
  "fn main() { Ok(_)(1) }",
  "fn f(a, b) { a }\nfn main() { f(_) }",
  "fn f(a, b) { a }\nfn main() { f(_, _)(1) }",
  "fn main() { 1(_) }",
  // Pipes.
  "fn sub(a, b) { a - b }\nfn main() { (10 |> sub(3), 3 |> sub(10, _), 10 <| sub(3), 3 <| sub(_, 10)) }",
  "fn twice(f) { f() + f() }\nfn main() {\n  mut n = 0\n  let r = { n = n + 1\n n } -> twice\n  (r, n)\n}",
  "fn pair(a, f) { (a, f()) }\nfn main() { 5 <- pair(1) }",
  "fn pair(f, a) { (f(), a) }\nfn main() { 5 -> pair(1) }",
  "fn inc(x) { x + 1 }\nfn dbl(x) { x * 2 }\nfn main() { 3 |> inc |> dbl |> inc }",
  "fn add(a, b) { a + b }\nfn mk() { add(100, _) }\nfn main() { 1 |> (mk()) }",
  'fn log(tag) {\n  fn(x) { (tag, x) }\n}\nfn main() {\n  mut order = ()\n  let input = { order = (order, "input")\n 1 }\n  let r = input |> (log("stage"))\n  (r, order)\n}',
  "fn f(a, b) { (a, b) }\nfn main() {\n  mut trace = 0\n  let r = { trace = trace * 10 + 1\n 1 } |> f({ trace = trace * 10 + 2\n 2 })\n  (r, trace)\n}",
  "fn f(a, b) { (a, b) }\nfn main() {\n  mut trace = 0\n  let r = { trace = trace * 10 + 1\n 1 } <| f({ trace = trace * 10 + 2\n 2 })\n  (r, trace)\n}",
  // Short-circuiting and evaluation order.
  "fn boom() { 1 + true }\nfn main() { (false && boom(), true || boom(), true && false, false || true) }",
  "fn main() {\n  mut t = 0\n  let step = fn(d) { t = t * 10 + d\n d }\n  let r = (step(1), step(2) + step(3), step(4))\n  (r, t)\n}",
  "fn main() {\n  mut t = 0\n  let f = { t = t * 10 + 1\n fn(a, b) { a + b } }\n  let r = f({ t = t * 10 + 2\n 2 }, { t = t * 10 + 3\n 3 })\n  (r, t)\n}",
  "fn main() { 1 && true }",
  "fn main() { true && 1 }",
  "fn main() { false || 1 }",
  // Expected errors and Ok-wrapping.
  'error NotFound(name: String)\nfn find(n) { if n == 0 { NotFound("zero") } else { n } }\nfn main() { (find(0), find(3)) }',
  "error E\nfn f(x) { if x { E } else { 1 } }\nfn main() { (f(true), f(false)) }",
  "error E\nfn f() { Err(E) }\nfn g() { let v = f()!\n v + 1 }\nfn main() { (f(), g()) }",
  "fn ok() { Ok(1) }\nfn g() { ok()! + 1 }\nfn main() { g() }",
  "fn g() { 1 }\nfn main() { g()! }",
  "error E\nfn h() { let e = Err(E)\n 7 }\nfn main() { h() }",
  "error E\nfn inner() { E }\nfn outer() { let v = inner()\n (v, 1) }\nfn main() { outer() }",
  "error E\nfn main() { Err(1) }",
  "fn main() { Err(Ok(1)) }",
  "error E(a: Int)\nfn main() { E(1, 2) }",
  "error E\nfn f() { fn() { E } }\nfn main() { (f(), f()()) }",
  "error E\nfn pick(e) { if false { e } else { 2 } }\nfn main() { pick(1) }",
  "error E\nfn ident(x) { x }\nfn main() { Err(ident(E)) }",
  // Defects and their positions.
  "fn main() {\n  let x = 1\n  y\n}",
  "fn main() {\n  let x = 1\n  x = 2\n}",
  "fn main() {\n  z = 2\n}",
  "fn f() { 1 }\nfn main() {\n  f = 2\n}",
  "fn main() { if 1 { 2 } }",
  "fn main() { -true }",
  'fn main() { 1 + "a" }',
  'fn main() { "a" < "b" }',
  "fn main() { fn() { 1 } == fn() { 1 } }",
  "fn main() { (1, fn() { 2 }) != (1, 2) }",
  "fn main() { 1(2) }",
  "fn f(a) { a }\nfn main() { f(1, 2) }",
  "fn main() { fn(a) { a }() }",
  "fn main() { Ok(1, 2) }",
  "fn f(a, b) { a }\nfn main() { f(_, 2)(1, 3) }",
  "fn main() { Ok(1)!(2) }",
  "fn f() { 1 }\nfn f() { 2 }\nfn main() { f() }",
  "effect E = | Op\nfn main() { 1 }",
];

export interface RuntimeCase {
  readonly name: string;
  readonly source: string;
}

/** Programs with a zero-argument `main`, in a stable order. */
export function runtimeSources(): Array<RuntimeCase> {
  const out: Array<RuntimeCase> = [];
  for (const { name, source } of corpusSources()) {
    let hasMain = false;
    try {
      hasMain = parse(source).decls.some(
        (d) => d.kind === "FnDecl" && d.name === "main" && d.params.length === 0,
      );
    } catch {
      continue;
    }
    if (hasMain) out.push({ name, source });
  }
  HAND_WRITTEN.forEach((source, i) => out.push({ name: `runtime:${i + 1}`, source }));
  return out;
}

/** The reason the load-time requirement analysis rejects `source` with, if it does. */
function requirementsFailure(source: string): string | null {
  const program = parse(source);
  const effects = new Map();
  for (const d of declarationsInScope(program)) if (d.kind === "EffectDecl") effects.set(d.name, d);
  try {
    inferRequirements(program, effects);
    return null;
  } catch (e) {
    return e instanceof TelosError ? e.reason : String(e);
  }
}

/**
 * What `load(source).call("main")` gives: `value <formatValue>` or `error <kind> ...`.
 * A load error from the requirement analysis (not part of the runtime) has the kind
 * `requirements`.
 */
export function runOnce(source: string): string {
  let program;
  try {
    program = load(source);
  } catch (e) {
    if (e instanceof TelosError && requirementsFailure(source) === e.reason) {
      return `error requirements ${e.loc ? `${e.loc.line}:${e.loc.col}` : "-"} ${JSON.stringify(e.reason)}`;
    }
    return describe(e);
  }
  try {
    return `value ${formatValue(program.call("main"))}`;
  } catch (e) {
    return describe(e);
  }
}

function describe(e: unknown): string {
  if (!(e instanceof TelosError)) return `error internal - ${JSON.stringify(String(e))}`;
  const at = e.loc ? `${e.loc.line}:${e.loc.col}` : "-";
  return `error ${e.kind} ${at} ${JSON.stringify(e.reason)}`;
}

export function runtimeFixture(): string {
  const lines = [
    "# Generated by `node scripts/runtime-corpus.ts` from test/runtime-corpus.ts; do not edit.",
    '# `case <name>`, `source <JSON>`, then the result of `call("main")`: `value <formatValue>`',
    "# or `error <syntax|runtime|host|requirements|internal> <line>:<col>|- <JSON message>`.",
  ];
  for (const { name, source } of runtimeSources()) {
    lines.push(`case ${name}`, `source ${JSON.stringify(source)}`, runOnce(source));
  }
  return lines.join("\n") + "\n";
}
