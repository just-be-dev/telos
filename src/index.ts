// Public entry point ("telos-js"): the Promise/synchronous embedding API on the
// Rust runtime, compiled to WebAssembly. Effect users import "telos-js/effect",
// the checker is "telos-js/check".
//
// On Node and Bun, `load` works with no setup (the module is read from disk on
// first use). In a browser, call `await initTelos(fetch(wasmUrl))` once first.
//
// The TypeScript reference interpreter, the oracle the conformance corpus and
// differential tests compare against, is "telos-js/reference" (and
// "telos-js/reference/effect", "telos-js/reference/check").

export * from "./wasm/index.ts";
export {
  TelosWasmNotInitialized,
  defaultTelosModule,
  initTelos,
  load,
  sharedTelosWasm,
  type TelosWasmSource,
} from "./wasm/shared.ts";
