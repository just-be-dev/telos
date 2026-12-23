// Compatibility entry for JavaScript code that imports "src/index.js" by path.
// It is the default entry, on the Telos runtime in Wasm; Node 22.18+ loads the
// TypeScript source directly. New code should import the package name
// "telos-js".
export * from "./index.ts";
