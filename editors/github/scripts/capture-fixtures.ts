// Refresh test/fixtures/*.html from live github.com (needs the network; run by hand when
// GitHub changes its markup): `npm run fixtures`. Each fixture keeps GitHub's markup for
// one view, trimmed to the parts the extension reads, inside a small page shell that sets
// GitHub's syntax colour variables for light and dark (read from the live page).
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, type Page } from "playwright-core";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const out = join(root, "test/fixtures");
const REPO = "https://github.com/just-be-dev/telos";
// Pinned revisions, so a fixture does not change unless the markup does.
const COMMIT = "a3e5101f6669e8f5bba060b8b4b0794da8dbc1b5";
const PR = 43;
const FILE_REF = "6ef18b3d376d2ece5a3e8300b792cde8e5196d69";

interface Fixture {
  readonly name: string;
  /** The page to capture. */
  readonly source: string;
  /** Where the test serves the fixture (the content script decides by URL for blobs). */
  readonly url: string;
  /** Runs in the page: the trimmed body HTML. */
  readonly extract: () => string;
}

const fixtures: ReadonlyArray<Fixture> = [
  {
    name: "blob",
    source: `${REPO}/blob/${FILE_REF}/examples/atm.telos`,
    url: `${REPO}/blob/${FILE_REF}/examples/atm.telos`,
    extract: () => {
      const area = document.querySelector("textarea#read-only-cursor-text-area");
      const lines = document.querySelector(".react-code-lines");
      if (area === null || lines === null) throw new Error("no code view");
      return `${area.outerHTML}\n${lines.outerHTML}`;
    },
  },
  {
    name: "pr-unified",
    source: `${REPO}/pull/${PR}/files?diff=unified`,
    url: `${REPO}/pull/${PR}/files`,
    extract: () => {
      const files = [...document.querySelectorAll("div.file")];
      const telos = files.filter((f) => f.getAttribute("data-tagsearch-path")?.endsWith(".telos")).slice(0, 2);
      const other = files.find((f) => !f.getAttribute("data-tagsearch-path")?.endsWith(".telos"));
      if (telos.length === 0 || other === undefined) throw new Error("no diff files");
      return [...telos, other].map((f) => f.outerHTML).join("\n");
    },
  },
  {
    name: "pr-split",
    source: `${REPO}/pull/${PR}/files?diff=split`,
    url: `${REPO}/pull/${PR}/files?diff=split`,
    extract: () => {
      const files = [...document.querySelectorAll("div.file")];
      const telos = files.filter((f) => f.getAttribute("data-tagsearch-path")?.endsWith(".telos")).slice(0, 2);
      if (telos.length === 0) throw new Error("no diff files");
      return telos.map((f) => f.outerHTML).join("\n");
    },
  },
  {
    name: "commit",
    source: `${REPO}/commit/${COMMIT}`,
    url: `${REPO}/commit/${COMMIT}`,
    extract: () => {
      const tables = [...document.querySelectorAll("table[data-diff-anchor]")].slice(0, 2);
      // The file block: the nearest ancestor holding the table and its one h3 header.
      const blocks = tables.map((t) => {
        let el: Element | null = t;
        while (el !== null && el.querySelectorAll("h3").length !== 1) el = el.parentElement;
        if (el === null) throw new Error("no file header");
        return el.outerHTML;
      });
      if (blocks.length === 0) throw new Error("no React diff");
      return blocks.join("\n");
    },
  },
  {
    name: "markdown",
    source: REPO,
    url: `${REPO}/blob/${FILE_REF}/README.md`,
    extract: () => {
      const article = document.querySelector("article.markdown-body");
      if (article === null) throw new Error("no README");
      return article.outerHTML;
    },
  },
];

const VARS = [
  "comment",
  "constant",
  "entity",
  "storage-modifier-import",
  "entity-tag",
  "keyword",
  "string",
  "variable",
  "string-regexp",
  "invalid-illegal-text",
  "invalid-illegal-bg",
].map((v) => `--color-prettylights-syntax-${v}`);

const readVars = (page: Page) =>
  page.evaluate((names) => {
    const style = getComputedStyle(document.documentElement);
    const fg = getComputedStyle(document.body);
    return [
      ...names.map((n) => `${n}: ${style.getPropertyValue(n).trim()};`),
      `--fixture-fg: ${fg.color};`,
      `--fixture-bg: ${fg.backgroundColor};`,
    ].join(" ");
  }, VARS);

const shell = (fixture: Fixture, light: string, dark: string, body: string) => `<!doctype html>
<!-- Captured from ${fixture.source} by scripts/capture-fixtures.ts; served at ${fixture.url}. -->
<html lang="en" data-color-mode="auto" data-light-theme="light" data-dark-theme="dark">
<head>
<meta charset="utf-8">
<title>fixture: ${fixture.name}</title>
<style>
:root { ${light} }
@media (prefers-color-scheme: dark) { :root { ${dark} } }
body { color: var(--fixture-fg); background: var(--fixture-bg); font: 12px ui-monospace, SFMono-Regular, Menlo, monospace; }
.react-file-line, .blob-code-inner, .diff-text-inner, pre { white-space: pre; }
td { padding: 0 6px; }
</style>
</head>
<body>
${body}
</body>
</html>
`;

mkdirSync(out, { recursive: true });
const browser = await chromium.launch({ headless: true });
try {
  for (const fixture of fixtures) {
    const vars: Array<string> = [];
    let body = "";
    for (const scheme of ["light", "dark"] as const) {
      const page = await browser.newPage({ colorScheme: scheme, viewport: { width: 1400, height: 1000 } });
      await page.goto(fixture.source, { waitUntil: "load", timeout: 60_000 });
      await page.waitForTimeout(3000);
      vars.push(await readVars(page));
      if (scheme === "light") body = await page.evaluate(fixture.extract);
      await page.close();
    }
    // Scripts and inline handlers are not part of what the extension reads.
    body = body.replace(/<script\b[\s\S]*?<\/script>/gi, "").replace(/\son[a-z]+="[^"]*"/gi, "");
    writeFileSync(join(out, `${fixture.name}.html`), shell(fixture, vars[0] ?? "", vars[1] ?? "", body));
    console.log(`${fixture.name}: ${(body.length / 1024).toFixed(1)} KB`);
  }
} finally {
  await browser.close();
}
