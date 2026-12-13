// Compatibility entry for JavaScript code that imports "src/index.js" by path
// (for example examples/checkers). Node 22.18+ loads the TypeScript source
// directly; new code should import the package name "telos-js" instead.
export * from "./index.ts";
