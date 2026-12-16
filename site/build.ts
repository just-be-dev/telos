// Builds the whole static site into dist/: the landing page, then the REPL in dist/repl.
// Run with: bun site/build.ts
import { HtmlServer } from "@effect/ui/html";
import { Effect } from "effect";
import { cp, mkdir, rm } from "node:fs/promises";
import { build as buildRepl } from "../repl/build.ts";
import { Landing } from "./Landing.ts";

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
</head>
<body>${page.html}</body>
</html>
`;
  yield* Effect.promise(async () => {
    await Bun.write(`${dist}index.html`, html);
    await cp(`${here}site.css`, `${dist}site.css`);
    for (const asset of ["mark.svg", "lockup.svg"]) {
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
    await buildRepl();
    await cp(`${here}../repl/_headers`, `${dist}_headers`);
  });
  return dist;
});

if (import.meta.main) {
  const out = await Effect.runPromise(buildSite());
  console.log(`Built the site into ${out}`);
}
