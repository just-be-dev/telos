// Public entry point ("telos-js"): the Promise/synchronous embedding API on the
// Telos runtime, compiled to WebAssembly. Effect users import "telos-js/effect",
// the checker is "telos-js/check".
//
// On Node and Bun, `load` works with no setup (the module is read from disk on
// first use). In a browser, call `await initTelos(fetch(wasmUrl))` once first.

export * from "./wasm/index.ts";
export {
  TelosWasmNotInitialized,
  defaultTelosModule,
  initTelos,
  load,
  sharedTelosWasm,
  type TelosWasmSource,
} from "./wasm/shared.ts";
