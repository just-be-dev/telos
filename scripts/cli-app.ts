// Runs a command-line app written in Telos with std/cli: the host side of the
// contract, and the only part that touches the process.
//
//   node scripts/cli-app.ts FILE [ARG...]      (mise run telos:app FILE [ARG...])
//
// FILE's entry `main` is called with one argument, every ARG as a raw string in a
// `List<String>` (no Telos literal syntax, nothing evaluated), and must return a
// std/cli `Output` record `{ code: Int, stdout: String, stderr: String }`. This
// script writes `stdout` and `stderr` as they are and exits with `code`. The
// program gets no other capability: no environment, files, clock or network.
//
// FILE is loaded through the Wasm module (target/wasm/telos.wasm, see
// src/wasm/module.node.ts) with its imports resolved like `telos run` does: a path
// `a/b` names `a/b.telos` under FILE's directory, without `.` or `..` segments;
// `std/...` comes from the bundled standard library.
//
// Exit status when the app itself cannot run (as for `telos run`): 1 FILE does not
// load (syntax, check or import error), 4 a defect ended the run, 64 bad usage or no
// fitting `main`, 70 `main` returned something other than an `Output`.

import { existsSync, readFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import * as Effect from "effect/Effect";
import {
  RecordValue,
  moduleFailed,
  type ModuleLoadRequest,
  type ModuleResolveRequest,
} from "../src/wasm/index.ts";
import * as Telos from "../src/wasm/effect.ts";

const ENTRY_ID = "main";
const SEGMENT = /^[A-Za-z_][A-Za-z0-9_]*$/;

/** Resolves imports under `root`, the entry file's directory. */
const fileLoader = (file: string): Telos.ModuleLoader => {
  const root = dirname(file);
  return {
    resolve: (request: ModuleResolveRequest) =>
      Effect.sync(() => {
        if (request.importer === null) return ENTRY_ID;
        const segments = request.specifier.split("/");
        if (!segments.every((s) => SEGMENT.test(s)))
          return moduleFailed(`${request.specifier} is not a path under ${root}`);
        const path = join(root, ...segments) + ".telos";
        return existsSync(path) ? request.specifier : moduleFailed(`no file ${path}`);
      }),
    load: (request: ModuleLoadRequest) =>
      Effect.try({
        try: () => {
          const path =
            request.module === ENTRY_ID
              ? file
              : join(root, ...request.module.split("/")) + ".telos";
          return { origin: path, text: readFileSync(path, "utf8") };
        },
        catch: (cause) => cause,
      }).pipe(Effect.orElseSucceed(() => moduleFailed(`cannot read ${request.module}`))),
  };
};

interface Output {
  readonly code: number;
  readonly stdout: string;
  readonly stderr: string;
}

/** The `Output` record `main` returned, or why it is not one. */
const toOutput = (value: unknown): Output | string => {
  if (!(value instanceof RecordValue)) return "main must return a std/cli Output record";
  const { code, stdout, stderr } = value.fields;
  if (typeof code !== "bigint" || typeof stdout !== "string" || typeof stderr !== "string")
    return "main must return { code: Int, stdout: String, stderr: String }";
  if (code < 0n || code > 255n) return `exit code ${code} is outside 0..255`;
  return { code: Number(code), stdout, stderr };
};

const failed = (status: number, message: string) =>
  Effect.sync(() => {
    process.stderr.write(`telos:app: ${message}\n`);
    return status;
  });

const write = (stream: NodeJS.WriteStream, text: string) =>
  Effect.callback<void>((resume) => {
    if (text === "") resume(Effect.void);
    else stream.write(text, () => resume(Effect.void));
  });

const program = (file: string, args: ReadonlyArray<string>) =>
  Effect.gen(function* () {
    const loaded = yield* Telos.loadModules(ENTRY_ID, fileLoader(file));
    const value = yield* Telos.call(loaded, "main", [args]);
    const output = toOutput(value);
    if (typeof output === "string") return yield* failed(70, output);
    yield* write(process.stdout, output.stdout);
    yield* write(process.stderr, output.stderr);
    return output.code;
  }).pipe(
    Effect.scoped,
    Effect.catchTags({
      TelosSyntaxError: (e) => failed(1, `${basename(file)}: ${e.message}`),
      TelosRuntimeError: (e) => failed(4, `${basename(file)}: ${e.message}`),
      TelosHostError: (e) => failed(64, `${basename(file)}: ${e.message}`),
    }),
    Effect.provide(Telos.layerDefault),
    Effect.catchTag("TelosWasmUnavailable", (e) => failed(70, e.message)),
  );

const [file, ...args] = process.argv.slice(2);
process.exitCode = await Effect.runPromise(
  file === undefined
    ? failed(64, "usage: mise run telos:app FILE [ARG...]")
    : program(resolve(file), args),
);
