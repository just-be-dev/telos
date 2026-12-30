// Compiles a Telos program for a Worker ("telos-js/worker/build"), on Node or Bun.
//
//   await buildWorker("app.telos"); // writes app.telos.js, for `import * as app from "./app.telos.js"`
//
// Any bundler takes it from there, alchemy's too. It needs artifacts/telos-compiler.wasm
// (`bun scripts/ensure-wasm.ts`) and not Blood, so a deploy can run it.

import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  moduleFailed,
  TelosWasmError,
  type Program,
  type SyncModuleLoader,
  type TelosWasm,
} from "../../src/wasm/index.ts";
import { loadTelosWasm } from "../../src/wasm/node.ts";

/** What `import http` and `import actor` find. */
export const workerModules: Readonly<Record<string, string>> = Object.freeze({
  http: readFileSync(new URL("http.telos", import.meta.url), "utf8"),
  actor: readFileSync(new URL("../actor/actor.telos", import.meta.url), "utf8"),
});

export interface CompileOptions {
  /**
   * The functions that the host calls, and the module has only what they use. All of the main file's
   * unless given.
   */
  readonly entries?: ReadonlyArray<string>;
  /** Libraries besides `http` and `actor`, by the name that `import` has. */
  readonly modules?: Readonly<Record<string, string>>;
  /** What to compile as the main file, in place of the text of `file`, which need not exist then. */
  readonly text?: string;
  /** The Telos that compiles: the one in artifacts/, or $TELOS_COMPILER_WASM, unless given. */
  readonly compiler?: TelosWasm;
}

export interface CompiledFile {
  readonly code: string;
  /** Its TypeScript types: the text of a `.d.ts` file. */
  readonly types: string;
  /** Every file it was made from. */
  readonly files: ReadonlyArray<string>;
}

const SEGMENT = /^[A-Za-z_][A-Za-z0-9_]*$/;

/**
 * Checks the program in `file` and gives it as a JavaScript module, for `worker`. An import is a file under
 * the folder of `file`, as for the `telos` command, or else one of `modules`. A program with an
 * error throws, with the error as `telos check` shows it.
 */
export const compileFile = async (
  file: string,
  options: CompileOptions = {},
): Promise<CompiledFile> => {
  const { code, types, sources } = await compile(file, options);
  return { code, types, files: [...sources.keys()] };
};

const compile = async (
  file: string,
  options: CompileOptions,
): Promise<Omit<CompiledFile, "files"> & { readonly sources: ReadonlyMap<string, string> }> => {
  const selected = options.entries === undefined ? {} : { entries: options.entries };
  const { value, sources } = await loadFile(file, options, (program) => ({
    code: named(program.compile(selected)),
    types: program.declarations(selected),
  }));
  return { ...value, sources };
};

/**
 * `code` with a name for its program, which the journal of a job is tied to (jobs.ts). `telos compile` writes the SHA-256 of the
 * artifact there. The WebAssembly module makes none, so here it's that of the code.
 */
const named = (code: string): string => {
  const none = '\nartifact: "",\n';
  const at = code.indexOf(none);
  if (at < 0) throw new Error("The compiled module has no place for its name");
  const name = createHash("sha256").update(code).digest("hex");
  return `${code.slice(0, at)}\nartifact: "${name}",\n${code.slice(at + none.length)}`;
};

/** Checks the program in `file` as `compileFile` does, and gives what `use` makes of it. */
export const loadFile = async <A>(
  file: string,
  options: CompileOptions,
  use: (program: Program) => A,
): Promise<{ readonly value: A; readonly sources: ReadonlyMap<string, string> }> => {
  const main = resolve(file);
  const libraries: ReadonlyMap<string, string> = new Map(
    Object.entries({ ...workerModules, ...options.modules }),
  );
  const pathOf = (module: string) => join(dirname(main), `${module}.telos`);
  const isFile = (module: string) =>
    module.split("/").every((s) => SEGMENT.test(s)) && existsSync(pathOf(module));
  const sources = new Map<string, string>();
  const drawn = new Map<string, string>();
  const read = (path: string) => {
    const text = readFileSync(path, "utf8");
    sources.set(path, text);
    return { origin: path, text };
  };
  const loader: SyncModuleLoader = {
    resolve: ({ importer, specifier }) =>
      importer === null || isFile(specifier) || libraries.has(specifier)
        ? specifier
        : moduleFailed(`no file ${pathOf(specifier)}`),
    load: ({ module }) => {
      if (module === main)
        return options.text === undefined ? read(main) : { origin: main, text: options.text };
      if (isFile(module)) return read(pathOf(module));
      const [origin, text] = [`${module}.telos`, libraries.get(module) ?? ""];
      drawn.set(origin, text);
      return { origin, text };
    },
  };
  const telos = options.compiler ?? (await compiler());
  try {
    const program = telos.loadModulesSync(main, loader);
    try {
      return { value: use(program), sources };
    } finally {
      program.dispose();
    }
  } catch (error) {
    if (!(error instanceof TelosWasmError) || error.diagnostics.length === 0) throw error;
    // As `telos check` shows it: the file, the line and the source around it.
    const texts = Array.from([...sources, ...drawn], ([name, text]) => ({ name, text }));
    const shown = error.diagnostics.map((d) => telos.draw(d, texts).trimEnd());
    throw new Error(shown.join("\n\n"), { cause: error });
  }
};

let shared: Promise<TelosWasm> | undefined;
const compiler = (): Promise<TelosWasm> =>
  (shared ??= loadTelosWasm(
    process.env["TELOS_COMPILER_WASM"] ??
      fileURLToPath(new URL("../../artifacts/telos-compiler.wasm", import.meta.url)),
  ));

export interface BuildOptions extends CompileOptions {
  /** Build again whenever one of the files is saved, as `alchemy dev` needs. An error is only logged then. */
  readonly watch?: boolean;
}

/** Compiles `file` beside itself, and gives the files it was made from, with their text. */
const write = async (
  file: string,
  options: CompileOptions,
): Promise<ReadonlyMap<string, string>> => {
  const { code, types, sources } = await compile(file, options);
  writeFileSync(`${file}.js`, code);
  writeFileSync(`${file}.d.ts`, types);
  return sources;
};

/** Compiles `file`, say app.telos, to app.telos.js beside it, with its types in app.telos.d.ts. */
export const buildWorker = async (file: string, options: BuildOptions = {}): Promise<void> => {
  const build = () => write(file, options);
  const sources = await build();
  if (options.watch === true) watchSources(sources, build);
};

/** The text at `path`, or `before` when it can't be read, as in the middle of a save. */
const textOf = (path: string, before: string): string => {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return before;
  }
};

/**
 * Calls `build` whenever one of the files that the last one was made from is saved. It compares the text that was
 * compiled, so that a save while the compiler runs isn't missed.
 */
export const watchSources = (
  compiled: ReadonlyMap<string, string>,
  build: () => Promise<ReadonlyMap<string, string>>,
): void => {
  const look = async (): Promise<void> => {
    let now = new Map(Array.from(compiled, ([path, text]) => [path, textOf(path, text)]));
    if (Array.from(now).some(([path, text]) => text !== compiled.get(path))) {
      try {
        now = new Map(await build());
      } catch (error) {
        console.error(error);
      }
    }
    watchSources(now, build);
  };
  setTimeout(look, 200).unref();
};
