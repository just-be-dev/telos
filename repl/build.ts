// Bundles the REPL for the browser into dist/repl. Run with: bun repl/build.ts
//
// The compiler is the generated module, artifacts/telos-compiler.wasm, checked fresh
// against the Blood sources first (scripts/wasm-artifact.ts; the Projects runner has
// no Blood). It is copied in by name, as telos-compiler.<sha>.wasm, and the worker is built
// with that name and SHA-256: nothing else from artifacts/ or target/wasm/ is published. The worker
// also gets the sources of the libraries that a session can import (libraries.ts).
import { cp, mkdir, rm, writeFile } from "node:fs/promises";
import { verifiedArtifact } from "../scripts/wasm-artifact.ts";
import { librarySources } from "./libraries.ts";

const here = new URL(".", import.meta.url).pathname;
const out = new URL("../dist/repl/", import.meta.url).pathname;

/** What the compiler's module is called in dist/repl. */
export const wasmFile = ({ sha256 }: { readonly sha256: string }): string =>
  `telos-compiler.${sha256.slice(0, 16)}.wasm`;

export async function build(): Promise<string> {
  const { bytes, manifest } = verifiedArtifact("compiler");
  const file = wasmFile(manifest);
  await rm(out, { recursive: true, force: true });
  await mkdir(out, { recursive: true });
  await Bun.build({
    entrypoints: [`${here}main.ts`, `${here}worker.ts`],
    outdir: out,
    target: "browser",
    format: "esm",
    minify: true,
    sourcemap: "linked",
    naming: "[name].js",
    define: {
      TELOS_WASM_FILE: JSON.stringify(file),
      TELOS_WASM_SHA256: JSON.stringify(manifest.sha256),
      TELOS_LIBRARIES: JSON.stringify([...librarySources()]),
    },
  });
  await writeFile(`${out}${file}`, bytes);
  await cp(`${here}index.html`, `${out}index.html`);
  await cp(`${here}style.css`, `${out}style.css`);
  return out;
}

if (import.meta.main) {
  const dir = await build();
  console.log(`Built the REPL into ${dir}`);
}
