// Formats every Telos example in the repository with `telos fmt`, or checks that they
// already are: .telos files, ```telos fences in Markdown, and the programs the site and
// REPL embed (scripts/telos-examples.ts says what counts and what is skipped).
//
//   node scripts/format-examples.ts            check; exit 1 on drift or invalid code
//   node scripts/format-examples.ts --write    rewrite what drifted
//   node scripts/format-examples.ts --list     also list every snippet and skipped fence
//
// Uses target/debug/telos ($TELOS overrides); `mise run format:telos[:check]` builds it.

import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import * as Effect from "effect/Effect";
import {
  apply,
  cliFormatter,
  collect,
  examine,
  type Outcome,
  type Snippet,
} from "./telos-examples.ts";

const ROOT = resolve(import.meta.dirname, "..");
const TELOS = process.env.TELOS ?? join(ROOT, "target/debug/telos");
const args = new Set(process.argv.slice(2));
const write = args.has("--write");
const list = args.has("--list");

const where = (s: Snippet): string =>
  `${s.file}${s.line > 0 ? `:${s.line}` : ""}${s.kind === "file" ? "" : ` (${s.label})`}`;

const program = Effect.gen(function* () {
  const { snippets, excluded, fixtures } = yield* Effect.sync(() => collect(ROOT));
  const outcomes: ReadonlyArray<Outcome> = yield* Effect.forEach(snippets, examine, {
    concurrency: 8,
  });

  const drift = outcomes.flatMap((o) => (o._tag === "Drift" ? [o] : []));
  const invalid = outcomes.flatMap((o) => (o._tag === "Invalid" ? [o] : []));
  let failed = invalid.length > 0;

  for (const o of invalid) {
    yield* Effect.logError(
      `${where(o.snippet)}: not valid Telos; fix it, or mark the fence \`telos nofmt\`\n${o.message}`,
    );
  }
  if (write) {
    const files = new Set(drift.map((d) => d.snippet.file));
    const contents = new Map([...files].map((f) => [f, readFileSync(join(ROOT, f), "utf8")]));
    const updated = apply(contents, drift);
    for (const [file, text] of updated) writeFileSync(join(ROOT, file), text);
    for (const d of drift) {
      if (d.snippet.span === undefined) {
        failed = true;
        yield* Effect.logError(
          `${where(d.snippet)}: needs formatting, but is built from parts; format it by hand:\n${d.expected}`,
        );
      } else yield* Effect.log(`formatted ${where(d.snippet)}`);
    }
  } else if (drift.length > 0) {
    failed = true;
    for (const d of drift) yield* Effect.logError(`${where(d.snippet)}: needs formatting`);
    yield* Effect.logError("run `mise run format:telos` to format them");
  }

  const count = (kind: Snippet["kind"]) => snippets.filter((s) => s.kind === kind).length;
  const expectedInvalid = outcomes.filter((o) => o._tag === "ExpectedInvalid").length;
  if (list) {
    for (const o of outcomes) yield* Effect.log(`${o._tag.padEnd(15)} ${where(o.snippet)}`);
    for (const e of excluded) yield* Effect.log(`nofmt           ${e.file}:${e.line} ${e.reason}`);
  }
  yield* Effect.log(
    `${snippets.length} Telos examples (${count("file")} files, ${count("fence")} Markdown fences, ` +
      `${count("embedded")} site/REPL strings): ${drift.length} ${write ? "formatted" : "need formatting"}, ` +
      `${invalid.length} invalid; skipped ${excluded.length} nofmt fences, ` +
      `${expectedInvalid} deliberately invalid REPL steps and ${fixtures} test fixture files`,
  );
  return failed ? 1 : 0;
});

process.exitCode = await Effect.runPromise(program.pipe(Effect.provide(cliFormatter(TELOS))));
