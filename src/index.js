// Compatibility entry for JavaScript code that imports "src/index.js" by path.
// It is the default entry, on the Rust runtime in Wasm; Node 22.18+ loads the
// TypeScript source directly. New code should import the package name
// "telos-js" (or "telos-js/reference" for the TypeScript reference).
export * from "./index.ts";
