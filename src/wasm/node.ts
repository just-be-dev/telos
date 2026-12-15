// Node helper: instantiate the module built by `scripts/build-wasm.sh`
// (dist/wasm/telos.wasm) or one at `path`. Browsers fetch the bytes themselves and
// call `TelosWasm.instantiate` from ./runtime.ts.

import { readFileSync } from "node:fs";
import { TelosWasm } from "./runtime.ts";

/** Where `scripts/build-wasm.sh` writes the module. */
export const DEFAULT_WASM_PATH = new URL("../../dist/wasm/telos.wasm", import.meta.url);

/** The module's bytes; throws with the build command if it was not built. */
export function readWasm(path: string | URL = DEFAULT_WASM_PATH): Uint8Array {
  try {
    return readFileSync(path);
  } catch (error) {
    throw new Error(`No Telos Wasm module at ${String(path)}: run scripts/build-wasm.sh`, {
      cause: error,
    });
  }
}

/** Instantiate the module from `path` (default: the build output). */
export const loadTelosWasm = async (path?: string | URL): Promise<TelosWasm> =>
  TelosWasm.instantiate(readWasm(path));
