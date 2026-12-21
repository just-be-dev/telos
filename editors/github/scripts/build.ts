// Build the unpacked extension into editors/github/dist/: content.js (the bundle, grammar
// included), content.css and manifest.json (version from package.json). Load that
// folder with "Load unpacked" on chrome://extensions.
import { cpSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(root, "dist");

rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });

await build({
  entryPoints: [join(root, "src/content.ts")],
  outfile: join(dist, "content.js"),
  bundle: true,
  format: "iife",
  target: "chrome105",
  minify: true,
  legalComments: "none",
  logLevel: "warning",
});
cpSync(join(root, "src/content.css"), join(dist, "content.css"));

const pkg = JSON.parse(readFileSync(join(root, "package.json"), "utf8")) as { version: string };
const manifest = JSON.parse(readFileSync(join(root, "src/manifest.json"), "utf8")) as Record<string, unknown>;
writeFileSync(join(dist, "manifest.json"), `${JSON.stringify({ ...manifest, version: pkg.version }, null, 2)}\n`);

const kb = (file: string) => `${(statSync(join(dist, file)).size / 1024).toFixed(1)} KB`;
console.log(`built ${dist} (content.js ${kb("content.js")})`);
