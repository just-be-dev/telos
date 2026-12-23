// Public entry point ("telos-js"): the Promise/synchronous embedding API on the
// Telos runtime, compiled to WebAssembly. Effect users import "telos-js/effect",
// the checker is "telos-js/check".
//
// On Node and Bun, `load` works with no setup (the module is read from disk on
// first use). In a browser, call `await initTelos(fetch(wasmUrl))` once first.
//
// This is the only implementation. The TypeScript interpreter that used to ship
// as "telos-js/reference" is gone; see the migration note in README.md.

export * from "./wasm/index.ts";
export {
  TelosWasmNotInitialized,
  defaultTelosModule,
  initTelos,
  load,
  sharedTelosWasm,
  type TelosWasmSource,
} from "./wasm/shared.ts";
