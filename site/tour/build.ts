// Builds the tour into OUT/tour. site/build.ts does that for the site. To have it alone, as test/tour-live.test.ts does:
// bun site/tour/build.ts OUT SHA256, with the SHA-256 of the compiler's module that will be in OUT/repl.
import { cp, mkdir } from "node:fs/promises";
import { wasmFile } from "../../repl/build.ts";
import { lessonSocial, withSocialTags } from "../social.ts";
import { lessons, pathFor } from "./lessons.ts";
import { buildLive } from "./live/build.ts";

const here = new URL(".", import.meta.url).pathname;

/** `out` ends in a slash. */
export async function buildTour(
  out: string,
  { sha256 }: { readonly sha256: string },
): Promise<void> {
  await Bun.build({
    entrypoints: [`${here}main.ts`],
    outdir: `${out}tour`,
    target: "browser",
    format: "esm",
    minify: true,
    sourcemap: "linked",
    naming: "[name].js",
  });
  await cp(`${here}style.css`, `${out}tour/style.css`);
  // The worker of the live view takes the compiler that the REPL's build puts beside its own.
  await buildLive(`${out}tour/live`, { file: `/repl/${wasmFile({ sha256 })}`, sha256 });
  // Real static paths: a reload, a shared link and Back all work without a router.
  const html = await Bun.file(`${here}index.html`).text();
  for (const lesson of lessons) {
    const dir = out + pathFor(lesson).slice(1);
    await mkdir(dir, { recursive: true });
    await Bun.write(`${dir}index.html`, withSocialTags(html, lessonSocial(lesson)));
  }
}

if (import.meta.main) {
  const [out = "", sha256 = ""] = process.argv.slice(2);
  await buildTour(`${out}/`, { sha256 });
}
