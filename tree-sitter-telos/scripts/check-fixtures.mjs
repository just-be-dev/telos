#!/usr/bin/env node
// Checks the Telos grammar and the Zed queries against real programs.
//
//   node scripts/check-fixtures.mjs [path/to/telos.wasm]
//
// 1. Collects test/fixtures/*.telos and the sources of the syntax corpus shared
//    with Telos's parser (test/programs.txt). The
//    corpus was recorded from the TypeScript reference parser before it was
//    removed; it holds the examples, the programs of the interpreter test suites
//    and the spec's code blocks, and says which of them the reference accepted.
// 2. Every test/fixtures/*.telos file is grammar-owned and must parse without
//    ERROR or MISSING nodes. (Files whose first line is `// grammar-only` are
//    exempt from step 3.)
// 3. Parity with Telos's parser (blood/syntax, through blood/out/dump, which
//    `mise run grammar:check` builds first), over the fixtures and the corpus
//    programs the reference accepted (the language the grammar was written
//    for; the checker tests' programs are left out, as the parity check never
//    recorded them): when Telos accepts a source, the Tree-sitter parse
//    must have no ERROR or MISSING nodes, the same declarations, the same impl
//    init/clauses, and every block must contain the same number of statements
//    at the same position. This catches newline mistakes such as
//    `let x = f()` + `(a, b)` parsed as a call.
//    The current examples and conformance programs are parsed too, and the ones
//    Telos accepts but Tree-sitter does not are counted as grammar
//    gaps (syntax the grammar does not cover yet), without failing the check.
// 4. Every query file in editors/zed/languages/telos compiles.
// 5. Highlight assertions in test/highlight/*.telos hold, resolving overlapping
//    captures the way Zed does (the later pattern wins).
//
// Uses the WASM build (default: build/tree-sitter-telos.wasm), i.e. the same
// artifact kind Zed loads.

import { spawnSync } from "node:child_process";
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { join, dirname, basename, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { Parser, Language, Query } from "web-tree-sitter";

const here = dirname(fileURLToPath(import.meta.url));
const grammarDir = resolve(here, "..");
const repoRoot = resolve(grammarDir, "..");
const queryDir = join(repoRoot, "editors/zed/languages/telos");
const wasmPath = resolve(process.argv[2] ?? join(grammarDir, "build/tree-sitter-telos.wasm"));

const failures = [];
const fail = (msg) => failures.push(msg);

if (!existsSync(wasmPath)) {
  console.error(`missing ${wasmPath}; run \`mise run grammar:wasm\` first`);
  process.exit(2);
}

// --- collect sources -------------------------------------------------------

/**
 * The sources recorded in the syntax corpus that the reference parser accepted
 * (no `error` line), but for the checker tests' programs.
 */
function corpusSources() {
  const file = join(grammarDir, "test/programs.txt");
  const out = [];
  for (const line of readFileSync(file, "utf8").split("\n")) {
    if (line.startsWith("case ")) out.push({ name: `programs.txt ${line.slice("case ".length)}`, text: "", accepted: true });
    else if (line.startsWith("source ")) out.at(-1).text = JSON.parse(line.slice("source ".length));
    else if (line.startsWith("error ")) out.at(-1).accepted = false;
  }
  return out
    .filter((c) => c.accepted && !c.name.startsWith("programs.txt test/check.test.ts"))
    .map(({ name, text }) => ({ name, text, parity: true }));
}

const telosFiles = (dir) =>
  existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith(".telos")).map((f) => join(dir, f)) : [];
const telosTree = (dir) =>
  existsSync(dir)
    ? readdirSync(dir, { recursive: true })
        .filter((f) => f.endsWith(".telos"))
        .sort()
        .map((f) => join(dir, f))
    : [];

const fixtureDir = join(grammarDir, "test/fixtures");
const fileSource = (f) => {
  const text = readFileSync(f, "utf8");
  return {
    name: relative(repoRoot, f),
    text,
    fixture: f.startsWith(fixtureDir),
    grammarOnly: /^\/\/ grammar-only\b/.test(text),
    parity: f.startsWith(fixtureDir),
  };
};
const sources = [
  ...[
    ...telosTree(join(repoRoot, "examples")),
    ...telosFiles(fixtureDir),
    ...telosTree(join(repoRoot, "conformance/cases")),
    ...telosTree(join(repoRoot, "conformance/spec/cases")),
    ...telosTree(join(repoRoot, "conformance/extensions/cases")),
  ].map(fileSource),
  ...corpusSources(),
];

// --- set up the parser -----------------------------------------------------

await Parser.init();
const language = await Language.load(wasmPath);
const parser = new Parser();
parser.setLanguage(language);
// Telos's own verdict on every source: its dump lines, or null when it rejects it.
function telosParse(texts) {
  const run = spawnSync(join(repoRoot, "blood/out/dump"), [], {
    input: texts.map((t) => `${t}\0`).join(""),
    encoding: "utf8",
    maxBuffer: 1 << 28,
  });
  if (run.status !== 0) {
    console.error(`blood/out/dump failed (\`mise run build:dump\` builds it):\n${run.error ?? ""}${run.stderr}`);
    process.exit(2);
  }
  const lines = run.stdout.split("\n");
  const out = [];
  for (let i = 0; i < lines.length && out.length < texts.length; i++) {
    const line = lines[i];
    if (line.startsWith("error ")) out.push(null);
    else if (line.startsWith("ok ")) {
      const n = Number(line.slice("ok ".length));
      out.push(lines.slice(i + 1, i + 1 + n).map(readSexp));
      i += n;
    } else throw new Error(`unexpected dump line: ${line}`);
  }
  if (out.length !== texts.length) throw new Error(`dump answered ${out.length} of ${texts.length} sources`);
  return out;
}

// One dump line as nested arrays of atoms; JSON strings stay quoted.
function readSexp(text) {
  const tokens = text.match(/"(?:[^"\\]|\\.)*"|[()]|[^\s()"]+/g) ?? [];
  let i = 0;
  const read = () => {
    const token = tokens[i++];
    if (token !== "(") return token;
    const list = [];
    while (tokens[i] !== ")") list.push(read());
    i++;
    return list;
  };
  return read();
}

// --- structural comparison -------------------------------------------------

// Telos tree: every source block as "line:col=count", count = statements.
function telosBlocks(decls, text) {
  const lines = text.split("\n");
  const out = [];
  const walk = (node) => {
    if (!Array.isArray(node)) return;
    if (node[0] === "block" && node[1]?.startsWith("@")) {
      const [line, col] = node[1].slice(1).split(":").map(Number);
      // Only blocks written with a `{`, as Tree-sitter sees them.
      if (lines[line - 1]?.[col - 1] === "{") out.push(`${line}:${col}=${node.length - 2}`);
    }
    node.forEach(walk);
  };
  decls.forEach(walk);
  return out;
}

// Impl bodies, compared by name.
function telosImpls(decls) {
  return decls
    .filter((d) => d[0] === "impl")
    .map((d) => {
      const init = d.find((c) => Array.isArray(c) && c[0] === "init") ?? ["init"];
      const clauses = d.filter((c) => Array.isArray(c) && c[0] === "clause").map((c) => c[1]);
      return `${d[1]}: ${init.length - 1} init, clauses ${clauses.join(",")}`;
    });
}

const STATEMENTS = new Set(["let_declaration", "assignment", "expression_statement"]);

function tsBlocks(root) {
  const out = [];
  const walk = (node) => {
    // A bare-block trailing closure (`twice() { ... }`) is a zero-argument
    // lambda whose body block Telos reports at the `{`.
    if (node.type === "block" || node.type === "trailing_closure") {
      const count = node.namedChildren.filter((c) => STATEMENTS.has(c.type)).length;
      out.push(`${node.startPosition.row + 1}:${node.startPosition.column + 1}=${count}`);
    }
    node.namedChildren.forEach(walk);
  };
  walk(root);
  return out;
}

function tsImpls(root) {
  return root.namedChildren
    .filter((n) => n.type === "impl_declaration")
    .map((n) => {
      const body = n.childForFieldName("body");
      const init = body.namedChildren.filter((c) => STATEMENTS.has(c.type)).length;
      const clauses = body.namedChildren
        .filter((c) => c.type === "operation_clause")
        .map((c) => c.childForFieldName("operation").text);
      return `${n.childForFieldName("name").text}: ${init} init, clauses ${clauses.join(",")}`;
    });
}

function firstError(node) {
  if (node.type === "ERROR" || node.isMissing) return node;
  for (const child of node.children) {
    const found = firstError(child);
    if (found) return found;
  }
  return null;
}

const sameList = (a, b) => JSON.stringify([...a].sort()) === JSON.stringify([...b].sort());

let accepted = 0;
let rejected = 0;
let rejectedClean = 0;
let fixtures = 0;
let skipped = 0;
let gapChecked = 0;
let gapRejected = 0;
const gaps = [];
const telosTrees = telosParse(sources.map((s) => s.text));
for (const [index, { name, text, fixture, grammarOnly, parity }] of sources.entries()) {
  const tree = parser.parse(text);
  const err = firstError(tree.rootNode);
  if (fixture) {
    fixtures++;
    if (err) {
      const p = err.startPosition;
      fail(`${name}: ${err.isMissing ? "MISSING" : "ERROR"} node at ${p.row + 1}:${p.column + 1} (${err.toString().slice(0, 120)})`);
    }
  }
  if (grammarOnly) {
    skipped++;
    continue;
  }
  const decls = telosTrees[index];
  if (!parity) {
    if (decls) {
      gapChecked++;
      if (err) gaps.push(name);
    } else gapRejected++;
    continue;
  }
  if (!decls) {
    rejected++;
    if (!err) rejectedClean++;
    continue;
  }
  accepted++;
  if (err) {
    if (!fixture) {
      const p = err.startPosition;
      fail(`${name}: ${err.isMissing ? "MISSING" : "ERROR"} node at ${p.row + 1}:${p.column + 1} (${err.toString().slice(0, 120)})`);
    }
    continue;
  }
  const [rb, tb] = [telosBlocks(decls, text), tsBlocks(tree.rootNode)];
  if (!sameList(rb, tb)) fail(`${name}: block statements differ\n  telos: ${rb.join(" ")}\n  tree-sitter: ${tb.join(" ")}`);
  const [ri, ti] = [telosImpls(decls), tsImpls(tree.rootNode)];
  if (!sameList(ri, ti)) fail(`${name}: impl bodies differ\n  telos: ${ri.join(" | ")}\n  tree-sitter: ${ti.join(" | ")}`);
  const telosDecls = decls.map((d) => d[1]);
  const tsDecls = tree.rootNode.namedChildren.filter((n) => n.type !== "comment").map((n) => n.childForFieldName("name")?.text);
  if (!sameList(telosDecls, tsDecls)) fail(`${name}: declarations differ: telos ${telosDecls} / tree-sitter ${tsDecls}`);
}

// --- queries ---------------------------------------------------------------

const queries = {};
for (const file of readdirSync(queryDir).filter((f) => f.endsWith(".scm"))) {
  try {
    queries[basename(file, ".scm")] = new Query(language, readFileSync(join(queryDir, file), "utf8"));
  } catch (e) {
    fail(`${file}: query does not compile: ${e.message}`);
  }
}

// --- highlight assertions --------------------------------------------------
//
// Same syntax as `tree-sitter test` highlight files: a comment line whose
// carets point at the line above (`//  ^ keyword`), or `// <- keyword` for
// the comment's own column. Assertions name the winning capture exactly.

function winningCaptures(tree) {
  // For each node, the capture from the highest pattern index wins (Zed).
  const best = new Map();
  for (const c of queries.highlights.captures(tree.rootNode)) {
    const key = `${c.node.startIndex}:${c.node.endIndex}`;
    const prev = best.get(key);
    if (!prev || c.patternIndex >= prev.patternIndex) best.set(key, c);
  }
  return [...best.values()];
}

function captureAt(captures, row, column) {
  // The innermost (smallest) captured node containing the position.
  let found = null;
  for (const c of captures) {
    const { startPosition: s, endPosition: e } = c.node;
    const after = s.row < row || (s.row === row && s.column <= column);
    const before = e.row > row || (e.row === row && e.column > column);
    if (after && before && (!found || c.node.endIndex - c.node.startIndex < found.node.endIndex - found.node.startIndex)) {
      found = c;
    }
  }
  return found?.name ?? "(none)";
}

let assertions = 0;
if (queries.highlights) {
  for (const file of telosFiles(join(grammarDir, "test/highlight"))) {
    const text = readFileSync(file, "utf8");
    const tree = parser.parse(text);
    const err = firstError(tree.rootNode);
    if (err) fail(`${relative(repoRoot, file)}: parse error at ${err.startPosition.row + 1}`);
    const captures = winningCaptures(tree);
    const lines = text.split("\n");
    let target = -1;
    lines.forEach((line, row) => {
      const caret = /^(\s*)\/\/(\s*)(\^+)\s+(\S+)\s*$/.exec(line);
      const arrow = /^(\s*)\/\/\s*<-\s+(\S+)\s*$/.exec(line);
      if (caret) {
        const col = line.indexOf("^");
        const expected = caret[4];
        assertions++;
        const actual = captureAt(captures, target, col);
        if (actual !== expected) fail(`${relative(repoRoot, file)}:${target + 1}:${col + 1} expected ${expected}, got ${actual} ("${lines[target].slice(col)}")`);
      } else if (arrow) {
        // `// <- x` asserts on the first column of the line above.
        const col = arrow[1].length;
        assertions++;
        const actual = captureAt(captures, target, col);
        if (actual !== arrow[2]) fail(`${relative(repoRoot, file)}:${target + 1}:${col + 1} expected ${arrow[2]}, got ${actual}`);
      } else {
        target = row;
      }
    });
  }
}

// --- outline, brackets and indents on the machines fixture -------------------

const example = readFileSync(join(fixtureDir, "machines.telos"), "utf8");
const exampleTree = parser.parse(example);
const EXPECTED_OUTLINE = [
  "error BankError",
  "error NotAuthenticated",
  "error IllegalMove",
  "error GameOver",
  "error InProgress",
  "effect ATM",
  "| Authenticate",
  "| Withdraw",
  "| Logout",
  "machine Atm",
  "| Locked",
  "| Authenticated",
  "Locked Authenticate",
  "Authenticated(account) Withdraw",
  "Locked Withdraw",
  "Authenticated(account) Authenticate",
  "_ Logout",
  "fn session",
  "fn main",
  "effect Game",
  "| Move",
  "| Resign",
  "| Winner",
  "machine Checkers",
  "| Choosing",
  "| Jumping",
  "| Over",
  "Choosing(player) Move",
  "Jumping(player, piece) Move",
  "Over(_) Move",
  "Choosing(player) | Jumping(player, _) Resign",
  "Over(winner) Resign",
  "Over(winner) Winner",
  "Choosing(_) | Jumping(_, _) Winner",
  "machine Ledger",
  "balance Deposit",
  "balance Balance",
  "machine Toggle",
  "| Flip",
  "| Peek",
  "| Off",
  "| On",
  "Off Flip",
  "On Flip",
  "Off Peek",
  "On Peek",
  "machine Ticker",
  "Tick", // a first operation without `|` keeps its outline item
  "n Tick",
  "fn shared",
  "machine GroupedGame",
  "| Locked",
  "| Authenticated",
  "Locked Authenticate",
  "Authenticated(account) as s",
  "Withdraw",
  "Logout",
  "(Locked | Authenticated(_)) as s Authenticate",
  "Locked as s",
  "Withdraw",
  "Logout",
  "Over(winner) as s Winner",
  "Choosing(p) | Jumping(p, _) as s Resign",
  "fn aliases",
  "impl Handler for ATM",
  "Withdraw",
  "Logout",
  "effect G",
  "| Op",
  "| Winner",
  "machine Wild",
  "| A",
  "| B",
  "A Op",
  "A",
  "Op",
  "(A | B) as e Winner",
  "A as e | B as e Winner",
];
function checkOutline(what, tree, expected) {
  const items = queries.outline.matches(tree.rootNode)
    .filter((m) => m.captures.some((c) => c.name === "item"))
    .sort((a, b) => a.captures.find((c) => c.name === "item").node.startIndex - b.captures.find((c) => c.name === "item").node.startIndex)
    .map((m) => m.captures.filter((c) => c.name === "context" || c.name === "name").map((c) => c.node.text).join(" "));
  if (JSON.stringify(items) !== JSON.stringify(expected)) {
    fail(`outline of ${what}:\n  expected ${JSON.stringify(expected)}\n  got      ${JSON.stringify(items)}`);
  }
}
if (queries.outline) {
  checkOutline("test/fixtures/machines.telos", exampleTree, EXPECTED_OUTLINE);
  const impls = `effect Show<T> = | show(value: T) -> String
impl Loud for Show<Int> { show(v) => "{v}" }
impl Far(at: Int) for area.Area { Of(x) => at }
impl<T> Show<List<T>> { show(v) => "" }
impl Either<F> for F { [k](args) => 0 }
machine lamp { effect = | flip state = Int initial 0 n, flip => (n, n) }`;
  checkOutline("implementations", parser.parse(impls), [
    "effect Show",
    "| show",
    "impl Loud for Show<Int>",
    "show",
    "impl Far for area.Area",
    "Of",
    "impl Show<List<T>>",
    "show",
    "impl Either for F",
    "[k]",
    "machine lamp",
    "| flip",
    "n flip",
  ]);
}
if (queries.brackets) {
  const pairs = queries.brackets.matches(exampleTree.rootNode).map((m) => m.captures.map((c) => c.node.text).join(""));
  const bad = pairs.filter((p) => !["()", "{}", "[]", "<>", '""'].includes(p));
  if (bad.length || pairs.length === 0) fail(`brackets: unexpected pairs ${JSON.stringify(bad)} (of ${pairs.length})`);
}
if (queries.indents) {
  const indents = queries.indents.captures(exampleTree.rootNode).filter((c) => c.name === "indent");
  const effectIndent = indents.some((c) => c.node.type === "effect_declaration");
  const blockIndent = indents.some((c) => c.node.type === "block");
  if (!effectIndent || !blockIndent) fail("indents: expected @indent on effect declarations and blocks");
  const wanted = ["inline_effect", "state_declaration", "machine_body", "inline_machine_body", "match_expression"];
  const direct = parser.parse(readFileSync(join(fixtureDir, "direct.telos"), "utf8"));
  const found = new Set([...indents, ...queries.indents.captures(direct.rootNode).filter((c) => c.name === "indent")].map((c) => c.node.type));
  for (const kind of [...wanted, "pipe_expression", "given_expression"]) {
    if (!found.has(kind)) fail(`indents: expected @indent on ${kind}`);
  }
}

// --- report ----------------------------------------------------------------

console.log(`wasm: ${relative(process.cwd(), wasmPath) || wasmPath}`);
console.log(`sources: ${sources.length}; grammar fixtures parsed cleanly: ${fixtures}`);
console.log(
  `Telos parity: ${accepted} accepted by Telos and checked, ${skipped} grammar-only skipped; ${rejected} rejected, ${rejectedClean} of them parse without errors in Tree-sitter`,
);
console.log(
  `grammar gaps: ${gaps.length} of ${gapChecked} current example and conformance programs Telos accepts have ERROR or MISSING nodes, and ${gapRejected} it rejects are left out${
    gaps.length && process.env.VERBOSE ? `:\n  ${gaps.join("\n  ")}` : gaps.length ? " (VERBOSE=1 lists them)" : ""
  }`,
);
console.log(`queries compiled: ${Object.keys(queries).sort().join(", ")}`);
console.log(`highlight assertions: ${assertions}`);
if (failures.length) {
  console.error(`\n${failures.length} failure(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("ok");
