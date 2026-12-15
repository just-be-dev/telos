// Node helper: instantiate the Telos Wasm module. Browsers fetch the bytes
// themselves and call `TelosWasm.instantiate` from ./runtime.ts.
//
// Which module: `path` if given, else $TELOS_WASM, else the local build
// (target/wasm/telos.wasm, from scripts/build-wasm.sh), else the committed
// artifacts/telos.wasm, so the examples run in a checkout without Cargo.
//
//   import { load } from "telos-js/wasm/node";
//   const program = load(source);   // one shared instance per process

import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { TelosWasm, type Program } from "./runtime.ts";

/** Where `scripts/build-wasm.sh` writes the module. */
export const DEFAULT_WASM_PATH = new URL("../../target/wasm/telos.wasm", import.meta.url);
/** The committed module (scripts/wasm-artifact.ts keeps it current). */
export const ARTIFACT_WASM_PATH = new URL("../../artifacts/telos.wasm", import.meta.url);

/** The module path `readWasm()` uses without an argument. */
export function defaultWasmPath(): string | URL {
  const env = process.env["TELOS_WASM"];
  if (env !== undefined && env !== "") return env;
  if (existsSync(fileURLToPath(DEFAULT_WASM_PATH))) return DEFAULT_WASM_PATH;
  return ARTIFACT_WASM_PATH;
}

/** The module's bytes; throws with the build command if there is none. */
export function readWasm(path: string | URL = defaultWasmPath()): Uint8Array {
  try {
    return readFileSync(path);
  } catch (error) {
    throw new Error(`No Telos Wasm module at ${String(path)}: run scripts/build-wasm.sh`, {
      cause: error,
    });
  }
}

/** Instantiate the module from `path` (default: see `defaultWasmPath`). */
export const loadTelosWasm = async (path?: string | URL): Promise<TelosWasm> =>
  TelosWasm.instantiate(readWasm(path));

let shared: TelosWasm | undefined;

/** One instance per process, instantiated on first use (a fresh one after a trap). */
export function sharedTelosWasm(): TelosWasm {
  if (shared === undefined || shared.trapped) shared = TelosWasm.instantiateSync(readWasm());
  return shared;
}

/** Parse, check and build `source` in the shared instance. */
export const load = (source: string, options?: { readonly name?: string }): Program =>
  sharedTelosWasm().load(source, options);
