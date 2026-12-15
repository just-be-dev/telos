// Node helper: read and instantiate the Telos Wasm module. The default entry
// ("telos-js") already does this on Node; this module is for hosts that want the
// file path or a separate instance. Browsers fetch the bytes themselves and call
// `initTelos` (from "telos-js") or `TelosWasm.instantiate` (from "telos-js/wasm").
//
// Which module: `path` if given, else $TELOS_WASM, else the local build
// (target/wasm/telos.wasm, from scripts/build-wasm.sh), else the committed
// artifacts/telos.wasm, so the examples run in a checkout without Cargo.
//
//   import { load } from "telos-js/wasm/node";
//   const program = load(source);   // one shared instance per process, as "telos-js"

import { readWasm } from "./module.node.ts";
import { TelosWasm } from "./runtime.ts";

export { ARTIFACT_WASM_PATH, DEFAULT_WASM_PATH, defaultWasmPath, readWasm } from "./module.node.ts";
// The same shared instance as `load` from "telos-js".
export { load, sharedTelosWasm } from "./shared.ts";

/** Instantiate a new instance from `path` (default: see `defaultWasmPath`). */
export const loadTelosWasm = async (path?: string | URL): Promise<TelosWasm> =>
  TelosWasm.instantiate(readWasm(path));
