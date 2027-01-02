// Bundles the live view of the tour's UI lessons: a page for a frame, and the worker that runs the program in it. Nothing
// else on the site loads any of it.
import { cp, mkdir, rm } from "node:fs/promises";
import { join } from "node:path";
import { uiLibrarySources } from "../../../repl/libraries.ts";

const here = new URL(".", import.meta.url).pathname;

export interface Compiler {
  /** The address of the module, relative to the worker's script. */
  readonly file: string;
  readonly sha256: string;
}

export async function buildLive(out: string, { file, sha256 }: Compiler): Promise<void> {
  await rm(out, { recursive: true, force: true });
  await mkdir(out, { recursive: true });
  await Bun.build({
    entrypoints: [`${here}frame.ts`, `${here}worker.ts`],
    outdir: out,
    target: "browser",
    format: "esm",
    minify: true,
    sourcemap: "linked",
    naming: "[name].js",
    define: {
      TELOS_WASM_FILE: JSON.stringify(file),
      TELOS_WASM_SHA256: JSON.stringify(sha256),
      TELOS_LIBRARIES: JSON.stringify([...uiLibrarySources()]),
    },
  });
  for (const file of ["index.html", "style.css"]) await cp(`${here}${file}`, join(out, file));
}
