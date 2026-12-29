// Rewrites the chains of older Telos sources so that they go on meaning what they did before each
// pipe pointed at the call it feeds (spec §3.2). Run it once for each file: the old and the new
// spelling are both valid, so a second run would change the meaning.
//
//   mise run grammar:wasm
//   node scripts/mirror-pipes.mjs FILE.telos...
//   telos fmt --write FILE.telos...
//
// Before, every chain grouped from the left. `x <- f(a)` was `f(a, fn { x })`, `x -> f(a)` was
// `f(fn { x }, a)` and `x <| f(a)` was `f(a, x)`. Now `->` and `|>` group from the left, so
//
//   x <- f(a)   becomes   x -> f(a)
//   x -> f(a)   becomes   x -> f(_, a)
//   x <| f(a)   becomes   x |> f(a, _)
import { readFileSync, writeFileSync } from "node:fs";
import {
  Language,
  Parser,
} from "../tree-sitter-telos/node_modules/web-tree-sitter/web-tree-sitter.js";

const wasm = new URL("../tree-sitter-telos/build/tree-sitter-telos.wasm", import.meta.url);
await Parser.init();
const parser = new Parser();
parser.setLanguage(await Language.load(new Uint8Array(readFileSync(wasm))));

const isComment = (node) => node.type === "comment";

/** The operators and stages of a chain, whichever way the grammar groups it. */
function stages(node) {
  if (node.type !== "pipe_expression") return [node];
  return [
    ...stages(node.childForFieldName("left")),
    node.childForFieldName("operator"),
    ...stages(node.childForFieldName("right")),
  ];
}

/** `[start, end, text]` for each change to the chain at `node`. */
function changes(node) {
  const [, ...rest] = stages(node);
  const out = [];
  for (let i = 0; i < rest.length; i += 2) {
    const [operator, stage] = [rest[i], rest[i + 1]];
    const list = stage.type === "call_expression" ? stage.childForFieldName("arguments") : null;
    const args = list?.namedChildren.filter((child) => !isComment(child)) ?? [];
    const hole = args.some((arg) => arg.type === "hole");
    const callee = stage.childForFieldName("function");
    const trailing =
      stage.type === "call_expression" &&
      stage.namedChildren.some(
        (child) => !isComment(child) && !child.equals(callee) && !(list && child.equals(list)),
      );
    const replace = (text) => out.push([operator.startIndex, operator.endIndex, text]);
    if (operator.text === "<-") replace("->");
    else if (operator.text === "<|") {
      replace("|>");
      const last = args.at(-1);
      if (last && !hole) out.push([last.endIndex, last.endIndex, ", _"]);
    } else if (operator.text === "->" && !hole) {
      if (args.length > 0) out.push([args[0].startIndex, args[0].startIndex, "_, "]);
      else if (trailing && list) out.push([list.startIndex, list.endIndex, "(_)"]);
      else if (trailing) out.push([callee.endIndex, callee.endIndex, "(_)"]);
    }
  }
  return out;
}

for (const file of process.argv.slice(2)) {
  const source = readFileSync(file, "utf8");
  const tree = parser.parse(source);
  if (tree.rootNode.hasError) {
    console.error(`${file}: does not parse; left as it is`);
    process.exitCode = 1;
    continue;
  }
  const edits = tree.rootNode
    .descendantsOfType("pipe_expression")
    .filter((node) => node.parent?.type !== "pipe_expression")
    .flatMap(changes)
    .sort((a, b) => b[0] - a[0]);
  let text = source;
  for (const [start, end, replacement] of edits)
    text = text.slice(0, start) + replacement + text.slice(end);
  if (text !== source) {
    writeFileSync(file, text);
    console.log(`rewrote ${file}`);
  }
}
