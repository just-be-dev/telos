// Lightweight consistency check for spec/ (no dependencies).
//
//   node scripts/check-spec.js                  structural checks only
//   node scripts/check-spec.js --source FILE    also require that the chapters,
//                                               with navigation stripped and
//                                               joined in filename order, equal
//                                               FILE byte for byte
//
// Structural checks: navigation blocks match filename order, fences balance,
// top-level sections run 1..N in order, heading anchors are unique per file,
// every relative link (file and #anchor) resolves, and spec/README.md links
// every chapter file and every `##`/`###` heading.

import { createHash } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const specDir = join(fileURLToPath(new URL("..", import.meta.url)), "spec");
const errors = [];
const fail = (msg) => errors.push(msg);

const NAV = /<!-- spec-nav:start -->\n([^\n]*)\n<!-- spec-nav:end -->\n/;
const sha256 = (s) => createHash("sha256").update(s, "utf8").digest("hex");

const chapters = readdirSync(specDir)
  .filter((f) => /^\d\d[a-z]?-.*\.md$/.test(f))
  .sort();
const readme = readFileSync(join(specDir, "README.md"), "utf8");

const slugOf = (h) =>
  h
    .toLowerCase()
    .replace(/[^\w\- ]/g, "")
    .replaceAll(" ", "-");

// Titles for navigation come from the README bullet for each file.
const titles = new Map();
for (const m of readme.matchAll(/^- \[`([^`]+)\.md`\]\([^)]*\): (.*)$/gm)) titles.set(m[1], m[2]);

const expectedNav = (i) => {
  const name = (j) => chapters[j].slice(0, -3);
  const bits = ["[Index](README.md)"];
  if (i > 0) bits.push(`Previous: [${titles.get(name(i - 1))}](${chapters[i - 1]})`);
  if (i < chapters.length - 1) bits.push(`Next: [${titles.get(name(i + 1))}](${chapters[i + 1]})`);
  return bits.join(" · ");
};

const anchors = new Map(); // file -> Set(anchor)
const headingsByFile = new Map(); // file -> [{level, text}]
let rebuilt = "";
const sectionNumbers = [];

chapters.forEach((file, i) => {
  if (!titles.has(file.slice(0, -3))) fail(`${file}: not listed in spec/README.md`);
  let text = readFileSync(join(specDir, file), "utf8");
  const nav = expectedNav(i);
  // header (absent in the first file, which starts with front matter)
  if (i > 0) {
    const m = text.match(NAV);
    if (!m || m.index !== 0 || m[1] !== nav) fail(`${file}: header navigation missing or wrong`);
    else text = text.slice(m[0].length + 1);
  }
  const tail = `\n<!-- spec-nav:start -->\n${nav}\n<!-- spec-nav:end -->\n`;
  if (!text.endsWith(tail)) fail(`${file}: footer navigation missing or wrong`);
  else text = text.slice(0, -tail.length);
  rebuilt += text;

  let fenced = false;
  const seen = new Map();
  const set = new Set();
  const hs = [];
  for (const line of text.split("\n")) {
    if (line.startsWith("```")) {
      fenced = !fenced;
      continue;
    }
    const m = !fenced && line.match(/^(#{1,6}) (.*)$/);
    if (!m) continue;
    hs.push({ level: m[1].length, text: m[2] });
    let slug = slugOf(m[2]);
    const n = seen.get(slug) ?? 0;
    seen.set(slug, n + 1);
    if (n > 0) slug += `-${n}`;
    set.add(slug);
    const sec = m[1] === "##" && m[2].match(/^(\d+)\. /);
    if (sec) sectionNumbers.push(Number(sec[1]));
  }
  if (fenced) fail(`${file}: unbalanced code fence`);
  anchors.set(file, set);
  headingsByFile.set(file, hs);
});

sectionNumbers.forEach((n, i) => {
  if (n !== i + 1) fail(`top-level section ${n} out of order (expected ${i + 1})`);
});

// links
const checkLinks = (file, text) => {
  let fenced = false;
  for (const line of text.split("\n")) {
    if (line.startsWith("```")) fenced = !fenced;
    if (fenced) continue;
    const stripped = line.replace(/`[^`]*`/g, "");
    for (const m of stripped.matchAll(/\]\(([^)\s]+)\)/g)) {
      const target = m[1];
      if (/^[a-z]+:/i.test(target) || target.startsWith("../")) continue;
      const [path, anchor] = target.split("#");
      const dest = path === "" ? file : path;
      if (dest !== "README.md" && !anchors.has(dest)) {
        fail(`${file}: link to missing file ${target}`);
      } else if (anchor && dest !== "README.md" && !anchors.get(dest).has(anchor)) {
        fail(`${file}: link to missing anchor ${target}`);
      }
    }
  }
};
checkLinks("README.md", readme);
for (const file of chapters) {
  checkLinks(file, readFileSync(join(specDir, file), "utf8"));
}

// README index covers every chapter heading at ## and ###
for (const [file, hs] of headingsByFile) {
  for (const h of hs) {
    if (h.level !== 2 && h.level !== 3) continue;
    const link = `[${h.text}](${file}#${slugOf(h.text)})`;
    if (!readme.includes(link)) fail(`README.md: no index entry for ${file} "${h.text}"`);
  }
}

// optional comparison with the original source
const srcIdx = process.argv.indexOf("--source");
if (srcIdx !== -1) {
  const source = readFileSync(process.argv[srcIdx + 1], "utf8");
  if (source !== rebuilt) {
    const a = source.split("\n");
    const b = rebuilt.split("\n");
    let k = 0;
    while (k < a.length && a[k] === b[k]) k++;
    fail(`reconstruction differs from source at line ${k + 1}`);
  } else {
    console.log(`reconstruction equals source (sha256 ${sha256(source)})`);
  }
}

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`spec ok: ${chapters.length} chapters, ${sectionNumbers.length} sections`);
