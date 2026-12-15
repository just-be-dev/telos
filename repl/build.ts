// Bundles the REPL for the browser into dist/repl. Run with: bun repl/build.ts
import { cp, mkdir, rm } from "node:fs/promises";

const here = new URL(".", import.meta.url).pathname;
const out = new URL("../dist/repl/", import.meta.url).pathname;

export async function build(): Promise<string> {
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
  });
  if (!result.success) {
    for (const log of result.logs) console.error(String(log));
    throw new Error("REPL build failed");
  }
  await cp(`${here}index.html`, `${out}index.html`);
  await cp(`${here}style.css`, `${out}style.css`);
  await cp(`${here}_headers`, `${out}_headers`);
  return out;
}

if (import.meta.main) {
  const dir = await build();
  console.log(`Built the REPL into ${dir}`);
}
