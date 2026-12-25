// Build the landing page, REPL and interactive tour into dist/.
// Run with: bun site/build.ts
import { HtmlServer } from "@effect/ui/html";
import { Effect } from "effect";
import { cp, mkdir, rm } from "node:fs/promises";
import { build as buildRepl } from "../repl/build.ts";
import { Landing } from "./Landing.ts";
import { lessonSocial, REPL_SOCIAL, SOCIAL_IMAGE, withSocialTags } from "./social.ts";
import { lessons, pathFor } from "./tour/lessons.ts";

const here = new URL(".", import.meta.url).pathname;
const dist = new URL("../dist/", import.meta.url).pathname;

export const buildSite = Effect.fn("Site.build")(function* () {
  yield* Effect.promise(async () => {
    await rm(dist, { recursive: true, force: true });
    await mkdir(`${dist}fonts`, { recursive: true });
  });
  const page = yield* HtmlServer.renderToHtml(Landing, {}, { static: true });
  const html = `<!doctype html>
<html ${page.htmlAttributes}>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
${page.head}
<script type="module" src="/home.js"></script>
</head>
<body>${page.html}</body>
</html>
`;
  yield* Effect.promise(async () => {
    await Bun.write(`${dist}index.html`, html);
    await cp(`${here}site.css`, `${dist}site.css`);
    for (const asset of ["mark.svg", "lockup.svg", SOCIAL_IMAGE.file]) {
      await cp(`${here}../design/telos/${asset}`, `${dist}${asset}`);
    }
    await cp(
      `${here}../node_modules/@fontsource/ibm-plex-mono/files/ibm-plex-mono-latin-400-normal.woff2`,
      `${dist}fonts/plex-400.woff2`,
    );
    await cp(
      `${here}../node_modules/@fontsource/ibm-plex-mono/files/ibm-plex-mono-latin-700-normal.woff2`,
      `${dist}fonts/plex-700.woff2`,
    );
    await cp(
      `${here}../node_modules/@fontsource/ibm-plex-mono/files/ibm-plex-mono-symbols2-400-normal.woff2`,
      `${dist}fonts/plex-lines-400.woff2`,
    );
    // The homepage script; its fallback is a separate chunk that only browsers
    // without CSS scroll-driven animations load.
    const home = await Bun.build({
      entrypoints: [`${here}home.ts`],
      outdir: dist,
      target: "browser",
      format: "esm",
      splitting: true,
      minify: true,
      sourcemap: "linked",
      naming: "[name].js",
    });
    if (!home.success) throw new AggregateError(home.logs, "Homepage script build failed");
    const repl = `${await buildRepl()}index.html`;
    await Bun.write(repl, withSocialTags(await Bun.file(repl).text(), REPL_SOCIAL));
    const tour = await Bun.build({
      entrypoints: [`${here}tour/main.ts`],
      outdir: `${dist}tour`,
      target: "browser",
      format: "esm",
      minify: true,
      sourcemap: "linked",
      naming: "[name].js",
    });
    if (!tour.success) throw new AggregateError(tour.logs, "Tour build failed");
    await cp(`${here}tour/style.css`, `${dist}tour/style.css`);
    // Real static paths: a reload, a shared link and Back all work without a router.
    const tourHtml = await Bun.file(`${here}tour/index.html`).text();
    for (const lesson of lessons) {
      const dir = dist + pathFor(lesson).slice(1);
      await mkdir(dir, { recursive: true });
      await Bun.write(`${dir}index.html`, withSocialTags(tourHtml, lessonSocial(lesson)));
    }
    await cp(`${here}../repl/_headers`, `${dist}_headers`);
  });
  return dist;
});

if (import.meta.main) {
  const out = await Effect.runPromise(buildSite());
  console.log(`Built the site into ${out}`);
}
