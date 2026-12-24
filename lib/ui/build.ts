// Bundles the task list demo into dist/ui. Run with: mise run ui:build
//
// The Telos modules (lib/ui/telos/) are embedded in the bundle as source text; the
// runtime is the generated artifacts/telos.wasm, checked fresh against the Blood
// sources and copied in as telos.<sha>.wasm, as the REPL does.
import { cp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { verifiedArtifact } from "../../scripts/wasm-artifact.ts";
import { MODULES, fileOf } from "./host/modules.ts";

const here = new URL(".", import.meta.url).pathname;
export const out = new URL("../../dist/ui/", import.meta.url).pathname;

export async function build(): Promise<string> {
  const { bytes, manifest } = verifiedArtifact();
  const wasmFile = `telos.${manifest.sha256.slice(0, 16)}.wasm`;
  const sources: Record<string, string> = {};
  for (const module of MODULES) {
    sources[module] = await readFile(`${here}telos/${fileOf(module)}`, "utf8");
  }
  await rm(out, { recursive: true, force: true });
  await mkdir(out, { recursive: true });
  const result = await Bun.build({
    entrypoints: [`${here}host/main.ts`],
    outdir: out,
    target: "browser",
    format: "esm",
    minify: true,
    sourcemap: "linked",
    naming: "[name].js",
    define: {
      TELOS_WASM_FILE: JSON.stringify(wasmFile),
      TELOS_WASM_SHA256: JSON.stringify(manifest.sha256),
      TELOS_UI_SOURCES: JSON.stringify(sources),
    },
  });
  if (!result.success) {
    for (const log of result.logs) console.error(String(log));
    throw new Error("UI demo build failed");
  }
  await writeFile(`${out}${wasmFile}`, bytes);
  await cp(`${here}index.html`, `${out}index.html`);
  await cp(`${here}style.css`, `${out}style.css`);
  return out;
}

if (import.meta.main) {
  console.log(`Built the UI demo into ${await build()}`);
}
