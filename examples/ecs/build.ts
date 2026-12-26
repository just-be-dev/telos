// Compiles meadow.telos to JavaScript and puts it into one page, dist/ecs/index.html, which opens without a server.
// Run with: mise run example:ecs
import { execFileSync } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { TELOS } from "../../scripts/telos-command.ts";

const here = fileURLToPath(new URL(".", import.meta.url));
const out = fileURLToPath(new URL("../../dist/ecs/", import.meta.url));

export const build = async (): Promise<string> => {
  await mkdir(out, { recursive: true });
  execFileSync(TELOS, ["compile", "--js", "--out", `${out}meadow.js`, `${here}meadow.telos`]);
  await writeFile(
    `${out}main.js`,
    `import * as program from "./meadow.js";\nimport { start } from ${JSON.stringify(`${here}host/page.ts`)};\nawait start(program);\n`,
  );
  await Bun.build({
    entrypoints: [`${out}main.js`],
    outdir: `${out}bundle/`,
    target: "browser",
    format: "esm",
    minify: true,
    sourcemap: "linked",
    naming: "[name].js",
  });
  const script = await readFile(`${out}bundle/main.js`, "utf8");
  const page = await readFile(`${here}host/index.html`, "utf8");
  // In a script element `</script` would end it.
  const safe = script
    .replace(/\n\/\/# sourceMappingURL=.*/, "")
    .replaceAll("</script", "<\\/script");
  const file = `${out}index.html`;
  await writeFile(
    file,
    page.replace("<!-- script -->", () => `<script type="module">${safe}</script>`),
  );
  return file;
};

if (import.meta.main) console.log(`Open ${await build()}`);
