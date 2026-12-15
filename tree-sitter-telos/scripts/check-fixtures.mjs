#!/usr/bin/env node
// Checks the Telos grammar and the Zed queries against real programs.
//
//   [TELOS_INTERPRETER_ROOT=/path/to/telos] node scripts/check-fixtures.mjs [path/to/telos.wasm]
//
// 1. Records every Telos source the interpreter test suite parses (by running
//    `node --test` with a hook around src/parser.ts), and adds
//    examples/*.telos and test/fixtures/*.telos.
// 2. Every test/fixtures/*.telos file is grammar-owned and must parse without
//    ERROR or MISSING nodes, whatever the interpreter supports. (Files whose
//    first line is `// grammar-only` use syntax the prototype interpreter does
//    not implement yet, such as `machine`; they are exempt from step 3.)
// 3. Parity with the interpreter: for every other source the JS prototype
//    parser accepts, the Tree-sitter parse must have no ERROR or MISSING
//    nodes, and every block must contain the same number of statements at the
//    same position as in the JS AST. This catches newline mistakes such as
//    `let x = f()` + `(a, b)` parsed as a call. It runs only when the
//    interpreter speaks the direct-call syntax (see `interpreterIsDirect`);
//    an interpreter that still needs `run` and trailing closures is reported
//    and skipped, since this grammar deliberately no longer accepts them.
// 4. Every query file in editors/zed/languages/telos compiles.
// 5. Highlight assertions in test/highlight/*.telos hold, resolving overlapping
//    captures the way Zed does (the later pattern wins).
//
// Uses the WASM build (default: build/tree-sitter-telos.wasm), i.e. the same
// artifact kind Zed loads.

import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname, basename, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { Parser, Language, Query } from "web-tree-sitter";

const here = dirname(fileURLToPath(import.meta.url));
const grammarDir = resolve(here, "..");
const repoRoot = resolve(grammarDir, "..");
const queryDir = join(repoRoot, "editors/zed/languages/telos");
// The interpreter checkout to compare with: this repository unless
// TELOS_INTERPRETER_ROOT points at another one (for example a git archive of
// the interpreter migration commit).
const interpreterRoot = resolve(process.env.TELOS_INTERPRETER_ROOT ?? repoRoot);
const wasmPath = resolve(process.argv[2] ?? join(grammarDir, "build/tree-sitter-telos.wasm"));

const failures = [];
const fail = (msg) => failures.push(msg);

if (!existsSync(wasmPath)) {
  console.error(`missing ${wasmPath}; run \`npm run wasm\` first`);
  process.exit(2);
}

// --- collect sources -------------------------------------------------------

function recordTestSources() {
  const dir = mkdtempSync(join(tmpdir(), "telos-record-"));
  const file = join(dir, "sources.jsonl");
  const run = spawnSync(
    process.execPath,
    ["--import", pathToFileURL(join(here, "record-hook.mjs")).href, "--test", "test/**/*.test.js"],
    { cwd: interpreterRoot, env: { ...process.env, TELOS_RECORD_FILE: file, TELOS_INTERPRETER_ROOT: interpreterRoot }, encoding: "utf8" },
  );
  if (run.status !== 0) fail(`interpreter tests failed under the recording hook:\n${run.stdout}\n${run.stderr}`);
  const lines = existsSync(file) ? readFileSync(file, "utf8").split("\n").filter(Boolean) : [];
  rmSync(dir, { recursive: true, force: true });
  return [...new Set(lines.map((l) => JSON.parse(l)))];
}

const telosFiles = (dir) =>
  existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith(".telos")).map((f) => join(dir, f)) : [];

const fixtureDir = join(grammarDir, "test/fixtures");
const fileSource = (f) => {
  const text = readFileSync(f, "utf8");
  return {
    name: relative(repoRoot, f),
    text,
    fixture: f.startsWith(fixtureDir),
    grammarOnly: /^\/\/ grammar-only\b/.test(text),
  };
};
const sources = [
  ...[...telosFiles(join(interpreterRoot, "examples")), ...telosFiles(fixtureDir)].map(fileSource),
  ...recordTestSources().map((text, i) => ({ name: `test/interpreter.test.js source #${i + 1}`, text })),
];

// --- set up the parser -----------------------------------------------------

await Parser.init();
const language = await Language.load(wasmPath);
const parser = new Parser();
parser.setLanguage(language);
const { parse: jsParse } = await import(pathToFileURL(join(interpreterRoot, "src/parser.ts")).href);

// The grammar follows the direct-call spec. Parity with the interpreter only
// makes sense once the interpreter parses that syntax too: probe it with a
// program that needs a requires clause, a pipe, a hole and `with ... as`.
const interpreterIsDirect = (() => {
  try {
    jsParse("fn f() requires Log { 1 |> g(_, 2) with h() as x }");
    return true;
  } catch {
    return false;
  }
})();

// --- structural comparison -------------------------------------------------

// JS AST: every source Block as "line:col=count", count = statements.
function jsBlocks(ast, text) {
  const lines = text.split("\n");
  const out = [];
  const seen = new Set();
  const walk = (node) => {
    if (!node || typeof node !== "object" || seen.has(node)) return;
    seen.add(node);
    if (Array.isArray(node)) return node.forEach(walk);
    // Blocks the parser synthesises (a lowered pipe) do not start at a `{`.
    if (node.kind === "Block" && lines[node.loc.line - 1]?.[node.loc.col - 1] === "{") out.push(`${node.loc.line}:${node.loc.col}=${node.stmts.length}`);
    for (const value of Object.values(node)) walk(value);
  };
  walk(ast);
  return out;
}

// JS impl bodies have no loc of their own; compare them by name instead.
function jsImpls(ast) {
  return ast.decls
    .filter((d) => d.kind === "ImplDecl")
    .map((d) => `${d.name}: ${d.init.length} init, clauses ${d.clauses.map((c) => c.op).join(",")}`);
}

const STATEMENTS = new Set(["let_declaration", "assignment", "expression_statement"]);

function tsBlocks(root) {
  const out = [];
  const walk = (node) => {
    if (node.type === "block") {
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
for (const { name, text, fixture, grammarOnly } of sources) {
  const tree = parser.parse(text);
  const err = firstError(tree.rootNode);
  if (fixture) {
    fixtures++;
    if (err) {
      const p = err.startPosition;
      fail(`${name}: ${err.isMissing ? "MISSING" : "ERROR"} node at ${p.row + 1}:${p.column + 1} (${err.toString().slice(0, 120)})`);
    }
  }
  if (!interpreterIsDirect || grammarOnly) {
    skipped++;
    continue;
  }
  let ast = null;
  try {
    ast = jsParse(text);
  } catch {
    rejected++;
  }
  if (!ast) {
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
  const [jb, tb] = [jsBlocks(ast, text), tsBlocks(tree.rootNode)];
  if (!sameList(jb, tb)) fail(`${name}: block statements differ\n  js: ${jb.join(" ")}\n  ts: ${tb.join(" ")}`);
  const [ji, ti] = [jsImpls(ast), tsImpls(tree.rootNode)];
  if (!sameList(ji, ti)) fail(`${name}: impl bodies differ\n  js: ${ji.join(" | ")}\n  ts: ${ti.join(" | ")}`);
  const jsDecls = ast.decls.map((d) => d.name);
  const tsDecls = tree.rootNode.namedChildren.filter((n) => n.type !== "comment").map((n) => n.childForFieldName("name").text);
  if (!sameList(jsDecls, tsDecls)) fail(`${name}: declarations differ: js ${jsDecls} / ts ${tsDecls}`);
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
  "machine atm",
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
  "machine game",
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
  "machine ledger",
  "balance Deposit",
  "balance Balance",
  "machine toggle",
  "| Flip",
  "| Peek",
  "| Off",
  "| On",
  "Off Flip",
  "On Flip",
  "Off Peek",
  "On Peek",
  "fn shared",
  "machine grouped",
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
  "impl handler for ATM",
  "Withdraw",
  "Logout",
  "effect G",
  "| Op",
  "| Winner",
  "machine wild",
  "| A",
  "| B",
  "A Op",
  "A",
  "Op",
  "(A | B) as e Winner",
  "A as e | B as e Winner",
];
if (queries.outline) {
  const items = queries.outline.matches(exampleTree.rootNode)
    .filter((m) => m.captures.some((c) => c.name === "item"))
    .sort((a, b) => a.captures.find((c) => c.name === "item").node.startIndex - b.captures.find((c) => c.name === "item").node.startIndex)
    .map((m) => m.captures.filter((c) => c.name === "context" || c.name === "name").map((c) => c.node.text).join(" "));
  if (JSON.stringify(items) !== JSON.stringify(EXPECTED_OUTLINE)) {
    fail(`outline of test/fixtures/machines.telos:\n  expected ${JSON.stringify(EXPECTED_OUTLINE)}\n  got      ${JSON.stringify(items)}`);
  }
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
  for (const kind of [...wanted, "pipe_expression", "with_expression"]) {
    if (!found.has(kind)) fail(`indents: expected @indent on ${kind}`);
  }
}

// --- report ----------------------------------------------------------------

console.log(`wasm: ${relative(process.cwd(), wasmPath) || wasmPath}`);
console.log(`sources: ${sources.length}; grammar fixtures parsed cleanly: ${fixtures}`);
console.log(
  interpreterIsDirect
    ? `interpreter parity: ${accepted} accepted by the JS parser and checked, ${skipped} grammar-only skipped; ${rejected} rejected, ${rejectedClean} of them parse without errors in Tree-sitter`
    : `interpreter parity: SKIPPED, ${skipped} sources; the JS parser does not speak the direct-call syntax yet`,
);
console.log(`queries compiled: ${Object.keys(queries).sort().join(", ")}`);
console.log(`highlight assertions: ${assertions}`);
if (failures.length) {
  console.error(`\n${failures.length} failure(s):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("ok");
