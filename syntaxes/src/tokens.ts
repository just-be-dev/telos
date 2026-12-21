// Print the TextMate tokens of a Telos file (or stdin with `-`), one per row:
// `line:col  "text"  scopes`. `mise run syntax:tokens examples/atm.telos`, or `npm run tokens -- -` in syntaxes/.
import { readFile } from "node:fs/promises";
import * as Console from "effect/Console";
import * as Effect from "effect/Effect";
import { layer, render, TextMate } from "./textmate.ts";

const readInput = (path: string) =>
  Effect.tryPromise(() => readFile(path === "-" ? "/dev/stdin" : path, "utf8"));

const main = Effect.gen(function* () {
  const path = process.argv[2];
  if (path === undefined) {
    return yield* Effect.fail(new Error("usage: tokens <file.telos | ->"));
  }
  const text = yield* readInput(path);
  const engine = yield* TextMate;
  const tokenized = yield* engine.tokenize(text);
  yield* Console.log(render(tokenized));
  if (tokenized.finalDepth !== 1) {
    yield* Console.error(`note: a region is still open at the end (depth ${tokenized.finalDepth})`);
  }
});

Effect.runPromise(main.pipe(Effect.provide(layer))).catch((error: unknown) => {
  console.error(String(error));
  process.exitCode = 1;
});
