// The engine in a web worker: the REPL's (worker.ts) and the one of the tour's live view (site/tour/live/worker.ts).
import type { CompiledModule } from "../src/compiled.ts";
import { ReplEngine } from "./engine.ts";

const hex = (buffer: ArrayBuffer): string =>
  Array.from(new Uint8Array(buffer), (b) => b.toString(16).padStart(2, "0")).join("");

/**
 * What the compiler wrote, as a module. A blob is the only way to that without `eval`; a
 * worker's policy allows them as scripts (_headers), and the page's doesn't.
 */
async function evaluate(javascript: string): Promise<CompiledModule> {
  const url = URL.createObjectURL(new Blob([javascript], { type: "text/javascript" }));
  try {
    return await import(url);
  } finally {
    URL.revokeObjectURL(url);
  }
}

/**
 * Fetches the compiler's module from `file`, an address relative to the worker's script, and checks that it's the one with
 * `sha256` that the script was built with.
 */
export async function loadEngine(
  file: string,
  sha256: string,
  libraries: ReadonlyArray<readonly [path: string, source: string]>,
): Promise<ReplEngine> {
  const url = new URL(file, self.location.href);
  const response = await fetch(url);
  if (!response.ok) throw new Error(`HTTP ${response.status} for ${url.pathname}`);
  const bytes = await response.arrayBuffer();
  if (hex(await crypto.subtle.digest("SHA-256", bytes)) !== sha256)
    throw new Error(`${url.pathname} is not the module this page was built with`);
  return ReplEngine.fromModule(await WebAssembly.compile(bytes), evaluate, new Map(libraries));
}
