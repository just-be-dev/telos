// Node helper: read and instantiate the Telos Wasm module. The default entry
// ("telos-js") already does this on Node; this module is for hosts that want the
// file path or a separate instance. Browsers fetch the bytes themselves and call
// `initTelos` (from "telos-js") or `TelosWasm.instantiate` (from "telos-js/wasm").
//
// Which module: `path` if given, else $TELOS_WASM, else the local build
// (target/wasm/telos.wasm, from scripts/build-wasm.sh), else artifacts/telos.wasm from a release.
//
//   import { load } from "telos-js/wasm/node";
//   const program = load(source);   // one shared instance per process, as "telos-js"

import { RUNTIME_WASM_PATH, readWasm } from "./module.node.ts";
import { TelosWasm } from "./runtime.ts";

export {
  ARTIFACT_WASM_PATH,
  DEFAULT_WASM_PATH,
  RUNTIME_WASM_PATH,
  defaultWasmPath,
  readWasm,
} from "./module.node.ts";
// The same shared instance as `load` from "telos-js".
export { load, sharedTelosWasm } from "./shared.ts";

/** Instantiate a new instance from `path` (default: see `defaultWasmPath`). */
export const loadTelosWasm = async (path?: string | URL): Promise<TelosWasm> =>
  TelosWasm.instantiate(readWasm(path));

/**
 * Instantiate the runtime-only module (`path`, default `RUNTIME_WASM_PATH` from
 * `mise run build:wasm:runtime`): it runs trusted artifacts with `loadArtifact`
 * and has no parser or checker.
 */
export const loadTelosRuntimeWasm = async (
  path: string | URL = RUNTIME_WASM_PATH,
): Promise<TelosWasm> => TelosWasm.instantiate(readWasm(path));
