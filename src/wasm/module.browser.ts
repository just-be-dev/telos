// The default Telos Wasm module in browsers and other hosts without the "node"
// condition: there is none. Nothing here touches a file system; the host passes
// the module to `initTelos` (or `layer`) itself, for example
// `await initTelos(fetch(wasmUrl))`. See ./shared.ts.

/** The platform's default module, compiled; `undefined` where there is none. */
export const defaultModule = (): WebAssembly.Module | undefined => undefined;
