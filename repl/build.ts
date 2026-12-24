// Bundles the REPL for the browser into dist/repl. Run with: bun repl/build.ts
//
// The compiler is the generated module, artifacts/telos-compiler.wasm, checked fresh
// against the Blood sources first (scripts/wasm-artifact.ts; the Projects runner has
// no Blood). It is copied in by name, as telos-compiler.<sha>.wasm, and the worker is built
// with that name and SHA-256: nothing else from artifacts/ or target/wasm/ is published.
import { cp, mkdir, rm, writeFile } from "node:fs/promises";
import { verifiedArtifact } from "../scripts/wasm-artifact.ts";

const here = new URL(".", import.meta.url).pathname;
const out = new URL("../dist/repl/", import.meta.url).pathname;

export async function build(): Promise<string> {
  const { bytes, manifest } = verifiedArtifact("compiler");
  const wasmFile = `telos-compiler.${manifest.sha256.slice(0, 16)}.wasm`;
  await rm(out, { recursive: true, force: true });
  await mkdir(out, { recursive: true });
  const result = await Bun.build({
    entrypoints: [`${here}main.ts`, `${here}worker.ts`],
    outdir: out,
    target: "browser",
    format: "esm",
    minify: true,
    sourcemap: "linked",
    naming: "[name].js",
    define: {
      TELOS_WASM_FILE: JSON.stringify(wasmFile),
      TELOS_WASM_SHA256: JSON.stringify(manifest.sha256),
    },
  });
  if (!result.success) {
    for (const log of result.logs) console.error(String(log));
    throw new Error("REPL build failed");
  }
  await writeFile(`${out}${wasmFile}`, bytes);
  await cp(`${here}index.html`, `${out}index.html`);
  await cp(`${here}style.css`, `${out}style.css`);
  await cp(`${here}_headers`, `${out}_headers`);
  return out;
}

if (import.meta.main) {
  const dir = await build();
  console.log(`Built the REPL into ${dir}`);
}
