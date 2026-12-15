#!/usr/bin/env node
// `telos-check [--types] [--allow-incomplete] [--reference] FILE...`: statically
// check Telos scripts without running them, with the Rust checker in Wasm
// ("telos-js/check"), or with --reference the TypeScript reference checker
// ("telos-js/reference/check").
//
// Exit status: 0 when every file is verified (or incomplete with
// --allow-incomplete), 1 when any file is rejected or does not parse,
// 2 when no file is rejected but some part could not be checked, 64 on
// bad usage.

import { readFile } from "node:fs/promises";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import type { TelosSyntaxError } from "../failures.ts";
import * as RustCheck from "../wasm/check.ts";
import * as ReferenceCheck from "./index.ts";

const USAGE = "usage: telos-check [--types] [--allow-incomplete] [--reference] FILE.telos...";
const FLAGS = new Set(["--types", "--allow-incomplete", "--reference"]);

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

const rust: Checker = (source, file) =>
  RustCheck.check(source, { name: file }).pipe(
    Effect.map((report) => ({
      lines: report.diagnostics.map((d) => RustCheck.formatDiagnostic(d, file)),
      types: report.types,
      status: asStatus(report.status),
    })),
    Effect.provide(RustCheck.layerDefault),
    Effect.catchTag(["TelosWasmUnavailable", "TelosHostError"], (e) => Effect.die(e)),
  );

const reference: Checker = (source, file) =>
  ReferenceCheck.check(source).pipe(
    Effect.map((report) => ({
      lines: report.diagnostics.map((d) => ReferenceCheck.formatDiagnostic(d, file)),
      types: report.types,
      status: report.status,
    })),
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
        for (const line of report.lines) console.log(line);
        if (showTypes)
          for (const [name, type] of Object.entries(report.types))
            console.log(`  ${name}: ${type}`);
        console.log(`${file}: ${report.status}`);
        return { file, status: report.status };
      }),
      Effect.catchTag("TelosSyntaxError", (e) => {
        const where = e.loc ? `${file}:${e.loc.line}:${e.loc.col}` : file;
        console.log(`${where}: error[syntax]: ${e.reason}`);
        console.log(`${file}: rejected`);
        return Effect.succeed<Outcome>({ file, status: "syntax" });
      }),
    );
  }).pipe(
    Effect.catchTag("ReadError", (e) => {
      console.log(`${e.file}: error[read]: ${e.reason}`);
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
    const checker = flags.has("--reference") ? reference : rust;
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
