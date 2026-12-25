#!/usr/bin/env node
// `telos-check [--types] [--allow-incomplete] FILE...`: statically check Telos
// scripts without running them, with the checker in Wasm ("telos-js/check").
//
// Exit status: 0 when every file is verified (or incomplete with
// --allow-incomplete), 1 when any file is rejected or does not parse,
// 2 when no file is rejected but some part could not be checked, 64 on
// bad usage.

import { readFile } from "node:fs/promises";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import type { TelosSyntaxError } from "../failures.ts";
import * as WasmCheck from "../wasm/check.ts";

const USAGE = "usage: telos-check [--types] [--allow-incomplete] FILE.telos...";
const FLAGS = new Set(["--types", "--allow-incomplete"]);

type Status = "verified" | "incomplete" | "rejected";

interface Outcome {
  readonly file: string;
  readonly status: Status | "syntax";
}

/** One checker's report, rendered. */
interface Checked {
  readonly lines: ReadonlyArray<string>;
  readonly types: Readonly<Record<string, string>>;
  readonly status: Status;
}

type Checker = (source: string, file: string) => Effect.Effect<Checked, TelosSyntaxError>;

const asStatus = (status: string): Status =>
  status === "verified" || status === "incomplete" ? status : "rejected";

/** Print a line, with signs for the characters of a file or its name that a terminal obeys (as `core.visible` in blood/core). */
const say = (line: string) =>
  console.log(
    line.replace(/[^\P{Cc}\t\n]|[\u2028-\u202e\u2066-\u2069]/gu, (c) =>
      c < " " ? String.fromCharCode(0x2400 + c.charCodeAt(0)) : "\ufffd",
    ),
  );

const checker: Checker = (source, file) =>
  WasmCheck.check(source, { name: file }).pipe(
    Effect.map((report) => ({
      lines: report.diagnostics.map((d) => WasmCheck.formatDiagnostic(d, file)),
      types: report.types,
      status: asStatus(report.status),
    })),
    Effect.provide(WasmCheck.layerDefault),
    Effect.catchTag(["TelosWasmUnavailable", "TelosHostError"], (e) => Effect.die(e)),
  );

class ReadError extends Schema.TaggedError<ReadError, { readonly brand: unique symbol }>()(
  "ReadError",
  { file: Schema.String, reason: Schema.String },
) {}

const checkFile = (checker: Checker, file: string, showTypes: boolean) =>
  Effect.gen(function* () {
    const source = yield* Effect.tryPromise({
      try: () => readFile(file, "utf8"),
      catch: (cause) => new ReadError({ file, reason: String(cause) }),
    });
    return yield* checker(source, file).pipe(
      Effect.map((report): Outcome => {
        for (const line of report.lines) say(line);
        if (showTypes)
          for (const [name, type] of Object.entries(report.types)) say(`  ${name}: ${type}`);
        say(`${file}: ${report.status}`);
        return { file, status: report.status };
      }),
      Effect.catchTag("TelosSyntaxError", (e) => {
        const where = e.loc ? `${file}:${e.loc.line}:${e.loc.col}` : file;
        say(`${where}: error[syntax]: ${e.reason}`);
        say(`${file}: rejected`);
        return Effect.succeed<Outcome>({ file, status: "syntax" });
      }),
    );
  }).pipe(
    Effect.catchTag("ReadError", (e) => {
      say(`${e.file}: error[read]: ${e.reason}`);
      return Effect.succeed<Outcome>({ file: e.file, status: "syntax" });
    }),
  );

export const main = (argv: ReadonlyArray<string>) =>
  Effect.gen(function* () {
    const flags = new Set(argv.filter((a) => a.startsWith("--")));
    const files = argv.filter((a) => !a.startsWith("--"));
    const unknown = [...flags].filter((f) => !FLAGS.has(f));
    if (!files.length || unknown.length) {
      console.error(USAGE);
      return 64;
    }
    const outcomes: Array<Outcome> = [];
    for (const file of files) outcomes.push(yield* checkFile(checker, file, flags.has("--types")));
    if (outcomes.some((o) => o.status === "rejected" || o.status === "syntax")) return 1;
    if (outcomes.some((o) => o.status === "incomplete") && !flags.has("--allow-incomplete"))
      return 2;
    return 0;
  });

if (import.meta.main) {
  Effect.runPromise(main(process.argv.slice(2))).then(
    (code) => {
      process.exitCode = code;
    },
    (error: unknown) => {
      console.error(String(error));
      process.exitCode = 1;
    },
  );
}
