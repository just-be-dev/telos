// The syntax corpus shared with the Rust parser (crates/telos-syntax). Every Telos
// program in the repository (examples, tree-sitter fixtures, spec fences, test
// snippets) plus the hand-written cases below is parsed by src/parser.ts and
// recorded with its tree, in the S-expression format of crates/telos-syntax/src/dump.rs,
// or its error. test/rust-syntax.test.ts checks that the fixture is current;
// crates/telos-syntax/tests/corpus.rs checks that the Rust parser agrees with it.
// Regenerate with `node scripts/syntax-corpus.ts`.

import { readdirSync, readFileSync } from "node:fs";
import type * as Ast from "../src/ast.ts";
import { TelosError, type Loc } from "../src/errors.ts";
import { parse } from "../src/parser.ts";

export const FIXTURE_PATH = "crates/telos-syntax/tests/fixtures/corpus.txt";

// Syntax the reference rejects or treats specially, with the position it reports.
const HAND_WRITTEN: ReadonlyArray<string> = [
  "",
  "// only a comment\n",
  "fn main() { 1 }\nfn f() { 2 } fn g() { 3 }",
  "type T = Int",
  "let x = 1",
  "fn main() {\n  let x = 1.5\n}",
  'fn main() {\n  "abc\n}',
  'fn main() { "a{b}" }',
  'fn main() { "\\q" }',
  "fn main() { x # y }",
  "fn main() { é }",
  'fn main() { "中" + ü }',
  "effect E<T> = | Op",
  "effect E =",
  "effect E = | ..F",
  "effect E = | A | A",
  "effect E = | A(Int, name: String) -> Int?\n  | B -> Result<Int, E1 | E2>",
  "effect E = | A(..R)",
  "fn f<T>() { 1 }",
  "fn f() -> Effect<Int> { 1 }",
  "fn f(x: Option<List<Int>>?, y: (Int, _), z: ()) -> (Int) requires A | B | A { x }",
  "fn f() requires _ { 1 }\nfn g() requires {} { 1 }",
  "fn f() requires a { 1 }",
  "fn main() {\n  return 1\n}",
  "fn main() { loop }",
  "fn main() { mut _ = 1 }",
  "fn main() {\n  mut x = 1\n  x = 2\n  let _ = x\n  let y: Int = x\n}",
  "fn main() { let mut x = 1 }",
  "fn main() { 1 2 }",
  "fn main() { 1 +\n}",
  "fn main() {\n  1\n  - 2\n}",
  "fn main() { f(1, _, x.y.Z)!(2) }",
  "fn main() { x? }",
  "fn main() { x. 1 }",
  "fn main() { (1, (2), ()) }",
  "fn main() { -(-1) * 2 + 3 == 4 || a && b != c }",
  "fn main() { a < b <= c > d >= e - f }",
  "fn main() { 1 / 2 }",
  "fn main() { if a { 1 } else if b { 2 } else { 3 } }",
  "fn main() { if a { 1 }\n}",
  'fn main() {\n  match x {\n    0 | -1 => a\n    (p, _) as t => b\n    Some(y as z) | None => c\n    "s" => d\n    true => e\n    () => f\n  }\n}',
  "fn main() { match x {} }",
  "fn main() { match x { _ => 1 _ => 2 } }",
  "fn main() { match x { y if y => 1 } }",
  "fn main() { match x { - => 1 } }",
  "fn main() { match x { a as B => 1 } }",
  "fn main() { match x {\n  1 => 2",
  "fn main() { x |> f |> g(1) |> h(_, 2) }",
  "fn main() { x <| f(1) <| (g(_)) }",
  "fn main() { x -> f(1) <- g }",
  "fn main() { x |> f(_, _) }",
  "fn main() { x -> f(_) }",
  "fn main() { run() with h(1) as a with k }",
  "fn main() { fn(x: Int) -> Int requires E { x } }",
  "error Oops\nerror Bad(code: Int, why: String)\nfn error() { error }",
  "impl h(n: Int) for E {\n  mut c = n\n  A(x, _) with k => k(x)\n  B => c\n}",
  "impl h() for E {\n  A => 1\n  let x = 2\n}",
  "impl h() for E { A as a => 1 }",
  "impl h() for E { A => 1 B => 2 }",
  "machine m() for E {\n  state = | S | T(n: Int)\n  initial = S\n  S, A => T(1)\n  T(n) | S { B(x) => S\n    C => T(n) }\n}",
  "machine counter(start: Int) {\n  effect = | Inc | Get -> Int\n  state = Int\n  let base = start\n  initial base\n  _, Inc => 1\n}",
  "machine m() for E requires F | G {\n  state = Int\n  initial 0\n  s as t, A => t\n}",
  "machine M() for E { }",
  "machine m { }",
  "machine m() { state = Int }",
  "machine m() for E {\n  effect = | A\n}",
  "machine m() for E {\n  state = Int\n  _, A => 1\n}",
  "machine m() for E {\n  stat = Int\n}",
  "machine m() for E {\n  state = | S | S\n}",
  "machine m() for E {\n  state = Int\n  initial 0\n}",
  "machine m() for E {\n  state = Int\n  initial 0\n  S { }\n}",
  "machine m() for E {\n  state = Int\n  initial 0\n  S { S { A => 1 } }\n}",
  "machine m() for E {\n  state = Int\n  initial 0\n  S { T, A => 1 }\n}",
  "machine m() for E {\n  state = Int\n  initial 0\n  S, A with k => 1\n}",
  "machine m() for E {\n  state = Int\n  initial 0\n  S A => 1\n}",
  "machine m() for E {\n  state = Int\n  initial 0\n  S, A => 1",
  "machine m() for E {\n  state = Int\n  initial 0\n  S {\n    A => 1",
  "machine m() {\n  effect = | A\n  state = Int\n  initial 0\n  _, A => 1\n}",
  "fn main() {",
  "fn main() { f(",
  "fn main() { (1, 2 }",
  "fn",
];

/** `{ name, source }` for every program in the corpus, in a stable order. */
export function corpusSources(): Array<{ readonly name: string; readonly source: string }> {
  const out: Array<{ name: string; source: string }> = [];
  const telosFiles = (dir: string): Array<string> =>
    readdirSync(dir, { recursive: true, encoding: "utf8" })
      .filter((f) => f.endsWith(".telos"))
      .map((f) => `${dir}/${f}`)
      .sort();
  for (const file of [...telosFiles("examples"), ...telosFiles("tree-sitter-telos/test")]) {
    out.push({ name: file, source: readFileSync(file, "utf8") });
  }
  const looksLikeTelos = (src: string): boolean => /\b(fn|effect|machine|impl|error)\s/.test(src);
  for (const file of readdirSync("spec")
    .filter((f) => f.endsWith(".md"))
    .sort()) {
    const text = readFileSync(`spec/${file}`, "utf8");
    for (const m of text.matchAll(/^```(telos|text)?\n([\s\S]*?)^```$/gm)) {
      const src = m[2] ?? "";
      if (!looksLikeTelos(src)) continue;
      const line = text.slice(0, m.index).split("\n").length;
      out.push({ name: `spec/${file}:${line}`, source: src });
    }
  }
  const testFiles = readdirSync("test")
    .filter((f) => /\.test\.(js|ts)$/.test(f) && f !== "rust-syntax.test.ts")
    .sort();
  for (const file of testFiles) {
    const text = readFileSync(`test/${file}`, "utf8");
    for (const m of text.matchAll(/`([^`]*)`/g)) {
      const src = m[1] ?? "";
      if (src.includes("${") || !looksLikeTelos(src)) continue;
      const line = text.slice(0, m.index).split("\n").length;
      out.push({ name: `test/${file}:${line}`, source: src });
    }
  }
  HAND_WRITTEN.forEach((source, i) => out.push({ name: `hand-written:${i + 1}`, source }));
  return out;
}

/** The fixture file's content. */
export function corpusFixture(): string {
  const lines = [
    "# Generated by `node scripts/syntax-corpus.ts` from test/syntax-corpus.ts; do not edit.",
    "# `case <name>`, `source <JSON>`, then one `ast <declaration>` line per declaration",
    "# (format: crates/telos-syntax/src/dump.rs) or `error <line>:<col> <JSON message>`.",
  ];
  for (const { name, source } of corpusSources()) {
    lines.push(`case ${name}`, `source ${JSON.stringify(source)}`);
    let program: Ast.Program;
    try {
      program = parse(source);
    } catch (e) {
      if (!(e instanceof TelosError) || e.kind !== "syntax") throw e;
      const at = e.loc ? `${e.loc.line}:${e.loc.col}` : "-";
      lines.push(`error ${at} ${JSON.stringify(e.reason)}`);
      continue;
    }
    for (const decl of program.decls) lines.push(`ast ${dumpDecl(decl)}`);
  }
  return lines.join("\n") + "\n";
}

// --- S-expressions, as crates/telos-syntax/src/dump.rs prints them -----------------

const at = (loc: Loc): string => ` @${loc.line}:${loc.col}`;
const list = <T>(head: string, items: ReadonlyArray<T>, f: (t: T) => string): string =>
  `(${head}${items.map((i) => " " + f(i)).join("")})`;
const opt = <T>(value: T | null | undefined, f: (t: T) => string): string =>
  value === null || value === undefined ? "-" : f(value);

const literal = (v: Ast.Literal): string => (typeof v === "string" ? JSON.stringify(v) : String(v));

function type(t: Ast.TypeNode): string {
  switch (t.kind) {
    case "TypeName":
      return t.args.length === 0 ? t.name : list(t.name, t.args, type);
    case "TypeTuple":
      return list("tuple", t.items, type);
    case "TypeHole":
      return "_";
    case "TypeUnion":
      return list("union", t.items, type);
  }
}

const params = (ps: ReadonlyArray<Ast.Param>): string =>
  list("params", ps, (p) => `(${p.name} ${opt(p.type, type)})`);
const requires = (r: ReadonlyArray<string> | null): string =>
  r === null ? "-" : list("requires", r, (n) => n);

function pattern(p: Ast.Pattern): string {
  switch (p.kind) {
    case "PWild":
      return "_";
    case "PBind":
      return `(bind ${p.name})`;
    case "PLit":
      return `(lit ${literal(p.value)})`;
    case "PTuple":
      return list("ptuple", p.items, pattern);
    case "PCtor":
      return list(`ctor ${p.name}${at(p.loc)}`, p.args, pattern);
    case "PAlias":
      return `(alias${at(p.loc)} ${p.name} ${pattern(p.pattern)})`;
    case "POr":
      return list(`or${at(p.loc)}`, p.alternatives, pattern);
  }
}

const block = (b: Ast.Block): string => list(`block${at(b.loc)}`, b.stmts, stmt);

function ifExpr(e: Ast.If): string {
  const otherwise = opt(e.otherwise, (o) => (o.kind === "If" ? ifExpr(o) : block(o)));
  return `(if${at(e.loc)} ${expr(e.cond)} ${block(e.then)} ${otherwise})`;
}

function expr(e: Ast.Expr): string {
  switch (e.kind) {
    case "Int":
      return `(int ${e.value}${at(e.loc)})`;
    case "Str":
      return `(str ${JSON.stringify(e.value)}${at(e.loc)})`;
    case "Bool":
      return `(bool ${e.value}${at(e.loc)})`;
    case "Unit":
      return `(unit${at(e.loc)})`;
    case "Tuple":
      return list(`tuple${at(e.loc)}`, e.items, expr);
    case "Var":
      return `(var ${e.name}${at(e.loc)})`;
    case "Block":
      return block(e);
    case "Lambda":
      return `(lambda${at(e.loc)} ${params(e.params)} ${opt(e.ret, type)} ${requires(e.requires)} ${block(e.body)})`;
    case "If":
      return ifExpr(e);
    case "Negate":
      return `(neg${at(e.loc)} ${expr(e.operand)})`;
    case "Binary":
      return `(binary ${e.op}${at(e.loc)} ${expr(e.left)} ${expr(e.right)})`;
    case "Member":
      return `(member ${e.name}${at(e.loc)} ${expr(e.object)})`;
    case "Propagate":
      return `(prop${at(e.loc)} ${expr(e.operand)})`;
    case "Call":
      return list(`call${at(e.loc)} ${expr(e.callee)}`, e.args, (a) =>
        a === null ? "_" : expr(a),
      );
    case "With":
      return `(with${at(e.loc)} ${expr(e.body)} ${expr(e.implementation)} ${opt(e.alias, (a) => a)})`;
    case "Match":
      return list(
        `match${at(e.loc)} ${expr(e.scrutinee)}`,
        e.arms,
        (arm) => `(arm${at(arm.loc)} ${pattern(arm.pattern)} ${expr(arm.body)})`,
      );
  }
}

function stmt(s: Ast.Stmt): string {
  switch (s.kind) {
    case "Let":
      return `(${s.mutable ? "let-mut" : "let"} ${s.name}${at(s.loc)} ${opt(s.type, type)} ${expr(s.init)})`;
    case "Assign":
      return `(assign ${s.name}${at(s.loc)} ${expr(s.value)})`;
    case "ExprStmt":
      return `(expr${at(s.loc)} ${expr(s.expr)})`;
  }
}

function effect(d: Ast.EffectDecl): string {
  return list(
    `effect ${d.name}${at(d.loc)}`,
    d.cases,
    (c) =>
      `(op ${c.name}${at(c.loc)} ${list("params", c.params, (p) => `(${p.name ?? "_"} ${type(p.type)})`)} ${type(c.answer)})`,
  );
}

function dumpDecl(d: Ast.Decl): string {
  switch (d.kind) {
    case "EffectDecl":
      return effect(d);
    case "ErrorDecl":
      return `(error ${d.name}${at(d.loc)} ${params(d.fields)})`;
    case "ImplDecl":
      return list(
        `impl ${d.name}${at(d.loc)} ${params(d.params)} ${d.effect} ${list("init", d.init, stmt)}`,
        d.clauses,
        (c) =>
          `(clause ${c.op}${at(c.loc)} ${list("pats", c.patterns, pattern)} ${opt(c.resume, (r) => r)} ${expr(c.body)})`,
      );
    case "FnDecl":
      return `(fn ${d.name}${at(d.loc)} ${params(d.params)} ${opt(d.ret, type)} ${requires(d.requires)} ${block(d.body)})`;
    case "MachineDecl": {
      const states =
        d.stateCases === null
          ? "-"
          : list(
              "states",
              d.stateCases,
              (c) => `(state ${c.name}${at(c.loc)} ${params(c.fields)})`,
            );
      const head = [
        `machine ${d.name}${at(d.loc)}`,
        params(d.params),
        d.effect,
        opt(d.inlineEffect, effect),
        requires(d.requires),
        states,
        opt(d.stateType, type),
        list("init", d.init, stmt),
        expr(d.initial),
      ].join(" ");
      return list(
        head,
        d.clauses,
        (c) =>
          `(mclause${at(c.loc)} ${pattern(c.state)} ${c.op} ${list("pats", c.patterns, pattern)} ${expr(c.body)} ${c.grouped ? "grouped" : "paired"})`,
      );
    }
  }
}
