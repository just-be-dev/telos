#!/usr/bin/env node
// `telos-check [--types] [--allow-incomplete] FILE...`: statically check Telos
// scripts without running them, with the checker in Wasm ("telos-js/check").
// Imports are files under the script's own folder, as `telos check` finds them.
//
// Exit status: 0 when every file is verified (or incomplete with
// --allow-incomplete), 1 when any file is rejected or does not parse,
// 2 when no file is rejected but some part could not be checked, 64 on
// bad usage.

import { readFileSync, realpathSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { dirname, join, parse, sep } from "node:path";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as WasmCheck from "../wasm/check.ts";
import { moduleFailed, type SyncModuleLoader } from "../wasm/modules.ts";

const USAGE = "usage: telos-check [--types] [--allow-incomplete] FILE.telos...";
const FLAGS = new Set(["--types", "--allow-incomplete"]);

type Status = "verified" | "incomplete" | "rejected";

interface Outcome {
  readonly file: string;
  readonly status: Status;
}

const asStatus = (status: string): Status =>
  status === "verified" || status === "incomplete" ? status : "rejected";

/** Print a line, with signs for the characters of a file or its name that a terminal obeys (as `core.visible` in blood/core). */
const say = (line: string) =>
  console.log(
    line.replace(/[^\P{Cc}\t\n]|[\u2028-\u202e\u2066-\u2069]/gu, (c) =>
      c < " " ? String.fromCharCode(0x2400 + c.charCodeAt(0)) : "\ufffd",
    ),
  );

const reasonOf = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

/** The modules of the script `file`, whose text is `source`: each path is a file under its folder. */
const modulesOf = (file: string, entry: string, source: string): SyncModuleLoader => {
  const root = dirname(file);
  const pathOf = (id: string): string => `${join(root, id)}.telos`;
  return {
    resolve({ importer, specifier }) {
      if (importer === null || specifier === entry) return entry;
      if (specifier.split("/").some((name) => name === "" || name === "." || name === "..")) {
        return moduleFailed(
          "telos looks for modules from the folder of the main file, so a path has names between slashes and no `.` or `..`",
        );
      }
      const path = pathOf(specifier);
      try {
        // A symbolic link may lead out of the folder.
        const inside = realpathSync(path).startsWith(join(realpathSync(root), sep));
        return inside ? specifier : moduleFailed(`${path} is outside ${root}`);
      } catch {
        return moduleFailed(`no file ${path}`);
      }
    },
    load({ module }) {
      if (module === entry) return { origin: file, text: source };
      const path = pathOf(module);
      try {
        return { origin: path, text: readFileSync(path, "utf8") };
      } catch (error) {
        return moduleFailed(reasonOf(error));
      }
    },
  };
};

class ReadError extends Schema.TaggedError<ReadError, { readonly brand: unique symbol }>()(
  "ReadError",
  { file: Schema.String, reason: Schema.String },
) {}

const checkFile = (file: string, showTypes: boolean) =>
  Effect.gen(function* () {
    const source = yield* Effect.tryPromise({
      try: () => readFile(file, "utf8"),
      catch: (cause) => new ReadError({ file, reason: String(cause) }),
    });
    const telos = yield* WasmCheck.TelosWasm;
    const { name } = parse(file);
    const report = telos.checkModulesSync(name, modulesOf(file, name, source));
    for (const d of report.diagnostics) say(WasmCheck.formatDiagnostic(d, d.origin ?? file));
    if (showTypes)
      for (const [declared, type] of Object.entries(report.types)) say(`  ${declared}: ${type}`);
    const status = asStatus(report.status);
    say(`${file}: ${status}`);
    return { file, status };
  }).pipe(
    Effect.catchTag("ReadError", (e) => {
      say(`${e.file}: error[read]: ${e.reason}`);
      return Effect.succeed<Outcome>({ file: e.file, status: "rejected" });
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
    for (const file of files) outcomes.push(yield* checkFile(file, flags.has("--types")));
    if (outcomes.some((o) => o.status === "rejected")) return 1;
    if (outcomes.some((o) => o.status === "incomplete") && !flags.has("--allow-incomplete"))
      return 2;
    return 0;
  }).pipe(Effect.provide(WasmCheck.layerDefault), Effect.orDie);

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
