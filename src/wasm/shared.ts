// The default instance behind `load` from "telos-js": one Telos Wasm instance per
// JS realm, created from the platform's default module on first use.
//
// Node and Bun read the module from disk (./module.node.ts), so `load` works with
// no setup. Browsers and other hosts have no default module (./module.browser.ts):
// they call `initTelos` once with the module, then use `load` as on Node:
//
//   import { initTelos, load } from "telos-js";
//   await initTelos(fetch(new URL("telos.wasm", location.href)));
//   const program = load(source);
//
// Which file is used is decided by the `#telos-wasm/default-module` import
// conditions in package.json, so a browser bundle never pulls in `node:fs`.

import { defaultModule as platformModule } from "#telos-wasm/default-module";
import { TelosWasm, type Program } from "./runtime.ts";

/** What `initTelos` accepts: the module's bytes, a compiled module, or a fetch response. */
export type TelosWasmSource =
  | BufferSource
  | WebAssembly.Module
  | Response
  | PromiseLike<Response | BufferSource | WebAssembly.Module>;

/** There is no default module on this platform and `initTelos` was not called. */
export class TelosWasmNotInitialized extends Error {
  constructor() {
    super(
      "No Telos Wasm module: this platform has no default module. Call " +
        '`await initTelos(fetch(wasmUrl))` (from "telos-js") before `load`, ' +
        'or provide `layer(bytes)` (from "telos-js/effect") to the Effect API.',
    );
    this.name = "TelosWasmNotInitialized";
  }
}

let compiled: WebAssembly.Module | undefined;
let shared: TelosWasm | undefined;

const isResponse = (x: unknown): x is Response =>
  typeof Response !== "undefined" && x instanceof Response;

async function compile(source: TelosWasmSource): Promise<WebAssembly.Module> {
  const resolved = await source;
  if (resolved instanceof WebAssembly.Module) return resolved;
  if (isResponse(resolved)) {
    if (!resolved.ok) {
      throw new Error(`Could not fetch the Telos Wasm module: HTTP ${resolved.status}`);
    }
    return WebAssembly.compile(await resolved.arrayBuffer());
  }
  return WebAssembly.compile(resolved);
}

/**
 * The compiled default module: the one `initTelos` was given, else the platform's
 * (Node reads it from disk). Throws `TelosWasmNotInitialized` where there is none.
 */
export function defaultTelosModule(): WebAssembly.Module {
  if (compiled === undefined) {
    const module = platformModule();
    if (module === undefined) throw new TelosWasmNotInitialized();
    compiled = module;
  }
  return compiled;
}

/**
 * Set the module behind `load` and instantiate it. Optional on Node and Bun
 * (without an argument it loads the default module eagerly); required once in
 * browsers. Programs loaded before keep their old instance.
 */
export async function initTelos(source?: TelosWasmSource): Promise<TelosWasm> {
  const module = source === undefined ? defaultTelosModule() : await compile(source);
  compiled = module;
  shared = await TelosWasm.instantiate(module);
  return shared;
}

/** The shared instance, created on first use (and again after a trap). */
export function sharedTelosWasm(): TelosWasm {
  if (shared === undefined || shared.trapped) {
    shared = TelosWasm.instantiateSync(defaultTelosModule());
  }
  return shared;
}

/**
 * Parse, check and build `source` on the Telos runtime (the shared instance).
 * Throws `TelosWasmError` for a syntax error or a checker rejection, and
 * `TelosWasmNotInitialized` in a browser before `initTelos`.
 */
export const load = (source: string, options?: { readonly name?: string }): Program =>
  sharedTelosWasm().load(source, options);
