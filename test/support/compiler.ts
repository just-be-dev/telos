// The REPL's engine as the browser's worker has it: on the module that compiles to JavaScript, which the
// global setup builds ($TELOS_COMPILER_WASM names another).
import type { CompiledModule } from "../../src/compiled.ts";
import { readFileSync } from "node:fs";
import { ReplEngine } from "../../repl/engine.ts";
import { librarySources } from "../../repl/libraries.ts";

export const COMPILER_PATH: string | URL =
  process.env["TELOS_COMPILER_WASM"] ??
  new URL("../../target/wasm/telos-compiler.wasm", import.meta.url);

export const COMPILER = new WebAssembly.Module(readFileSync(COMPILER_PATH));

/** What the compiler wrote, as a module. Node imports no blobs; a number keeps two of the same text apart. */
export const evaluate = (javascript: string): Promise<CompiledModule> =>
  import(/* @vite-ignore */ `data:text/javascript;n=${made++},${encodeURIComponent(javascript)}`);
let made = 0;

/** What `repl/build.ts` gives the worker. */
const LIBRARIES = librarySources();

export const newEngine = (): ReplEngine => ReplEngine.fromModule(COMPILER, evaluate, LIBRARIES);
