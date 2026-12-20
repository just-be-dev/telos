// The default Telos Wasm module for Node (and Bun): read from disk. Selected by the
// "node" condition of the `#telos-wasm/default-module` import in package.json;
// browsers get ./module.browser.ts instead, which has no file system access.
//
// Which module: $TELOS_WASM if set, else the local build (target/wasm/telos.wasm,
// from scripts/build-wasm.sh), else the release asset in artifacts/.

import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** Where `scripts/build-wasm.sh` writes the module. */
export const DEFAULT_WASM_PATH = new URL("../../target/wasm/telos.wasm", import.meta.url);
/**
 * Where `scripts/build-wasm.sh runtime` writes the runtime-only module: it loads
 * trusted artifacts (`TelosWasm#loadArtifact`) and has no parser or checker.
 */
export const RUNTIME_WASM_PATH = new URL("../../target/wasm/telos-runtime.wasm", import.meta.url);
/** The release module (scripts/wasm-artifact.ts keeps it current). */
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
    const build =
      String(path) === String(RUNTIME_WASM_PATH)
        ? "mise run build:wasm:runtime"
        : "mise run build:wasm";
    throw new Error(`No Telos Wasm module at ${String(path)}: run ${build}`, {
      cause: error,
    });
  }
}

/** The platform's default module, compiled; `undefined` where there is none. */
export const defaultModule = (): WebAssembly.Module | undefined =>
  new WebAssembly.Module(readWasm());
