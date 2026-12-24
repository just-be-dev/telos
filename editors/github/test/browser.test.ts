// The built extension (dist/) in a real Chromium, on GitHub markup captured from
// github.com (test/fixtures, served at github.com URLs through request routing, so the
// manifest's match pattern and the URL checks apply as on the site). Run with
// `npm run test:browser` after `npm run build`; TELOS_LIVE=1 adds the same checks on live
// github.com pages.
//
// The colours are read back from the page's CSS highlight registry, so what is checked is
// what the browser paints: for every line element, the [start, end) class spans in its
// text. They are compared with what the engine gives for the same lines in Node.
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { type BrowserContext, chromium, type Page } from "playwright-core";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import grammarJson from "../../../syntaxes/telos.tmLanguage.json" with { type: "json" };
import { classOf } from "../src/scopes.ts";
import { compile, type RawGrammar, tokenizeLines } from "../src/textmate.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(root, "dist");
const shots = join(root, "test-results");
const fixture = (name: string) => readFileSync(join(root, "test/fixtures", `${name}.html`), "utf8");
const grammar = compile(grammarJson as RawGrammar);
const LIVE = process.env.TELOS_LIVE === "1";

const REPO = "https://github.com/just-be-dev/telos";
const REF = "6ef18b3d376d2ece5a3e8300b792cde8e5196d69";
const URLS = {
  blob: `${REPO}/blob/${REF}/examples/atm.telos`,
  "pr-unified": `${REPO}/pull/43/files`,
  "pr-split": `${REPO}/pull/43/files?diff=split`,
  commit: `${REPO}/commit/a3e5101f6669e8f5bba060b8b4b0794da8dbc1b5`,
  markdown: `${REPO}/blob/${REF}/README.md`,
} as const;

type Spans = ReadonlyArray<string>; // "start-end class"

/** What the engine colours in a stream of lines, as the extension should paint it. */
const expected = (lines: ReadonlyArray<string>): Array<Spans> =>
  tokenizeLines(grammar, lines).lines.map((line) => {
    const out: Array<[number, number, string]> = [];
    for (const t of line.tokens) {
      const cls = classOf(t.scopes);
      if (cls === null || t.end <= t.start) continue;
      const last = out[out.length - 1];
      if (last !== undefined && last[2] === cls && last[1] === t.start) last[1] = t.end;
      else out.push([t.start, t.end, cls]);
    }
    return out.map(([s, e, c]) => `${s}-${e} ${c}`);
  });

interface LineInfo {
  readonly text: string;
  readonly spans: Spans;
  /** blob: "LC<n>"; diffs: "<file anchor> <old|new> <n>"; markdown: "md<block>". */
  readonly key: string;
  /** For split/blob/markdown streams: which stream and hunk the line is in. */
  readonly stream: string;
  /** Whether the line is Telos (a diff of another file is not). */
  readonly telos: boolean;
}

/**
 * Runs in the page (main world): every line element with its text and the spans the
 * extension's highlights cover, read from CSS.highlights.
 */
const collect = () => {
  const SEL = ".react-file-line, .blob-code-inner:not(.blob-code-hunk), .diff-text-inner, pre[lang] > code";
  const els = [...document.querySelectorAll(SEL)];
  const spans = new Map<Element, Array<[number, number, string]>>();
  const offset = (el: Element, node: Node, off: number) => {
    const r = document.createRange();
    r.setStart(el, 0);
    r.setEnd(node, off);
    return r.toString().length;
  };
  for (const [name, h] of CSS.highlights) {
    if (!name.startsWith("telos-")) continue;
    for (const r of h as unknown as Iterable<AbstractRange>) {
      const host = r.startContainer.parentElement?.closest(SEL);
      if (host === null || host === undefined) throw new Error(`range outside a line: ${name}`);
      const list = spans.get(host) ?? [];
      list.push([offset(host, r.startContainer, r.startOffset), offset(host, r.endContainer, r.endOffset), name.slice(6)]);
      spans.set(host, list);
    }
  }
  const lineNo = (cell: Element | null | undefined) =>
    cell?.getAttribute("data-line-number") ?? cell?.textContent?.trim() ?? "";
  // The hunk of each row: hunk header rows seen before it in its table.
  const hunkOf = new Map<Element, number>();
  for (const table of document.querySelectorAll("table")) {
    let n = 0;
    for (const row of table.querySelectorAll("tr")) {
      if (row.querySelector(".blob-code-hunk, .diff-hunk-cell") !== null) n++;
      hunkOf.set(row, n);
    }
  }
  return els.map((el, i) => {
    const text = el.textContent ?? "";
    const sorted = (spans.get(el) ?? []).sort((a, b) => a[0] - b[0]).map(([s, e, c]) => `${s}-${e} ${c}`);
    let key = `el${i}`;
    let stream = "";
    let telos = true;
    if (el.matches(".react-file-line")) {
      key = el.id;
      stream = "blob";
    } else if (el.matches("pre[lang] > code")) {
      key = `md${i}`;
      stream = `md${i}`;
    } else {
      const table = el.closest("table");
      const row = el.closest("tr");
      const hunk = row === null ? 0 : (hunkOf.get(row) ?? 0);
      const file = el.closest("div.file")?.id ?? table?.getAttribute("data-diff-anchor") ?? "?";
      const classic = el.closest("div.file");
      let path = classic?.getAttribute("data-tagsearch-path") ?? "";
      if (classic === null) {
        let block: Element | null = table;
        while (block !== null && block.querySelectorAll("h3").length !== 1) block = block.parentElement;
        path = block?.querySelector("h3")?.textContent?.replace(/[\u200e\u200f]/g, "") ?? "";
      }
      telos = path.trim().endsWith(".telos");
      const cell = el.closest("td");
      const cells = [...(row?.children ?? [])];
      const nums = cells.filter((c) => c.matches(".blob-num, .diff-line-number"));
      const split = cell?.getAttribute("data-split-side");
      const code = el.closest("code");
      let side: "old" | "new";
      let num: string;
      if (split === "left" || split === "right") {
        side = split === "left" ? "old" : "new";
        num = lineNo(cell?.previousElementSibling);
      } else {
        const deletion =
          cell?.classList.contains("blob-code-deletion") === true || code?.classList.contains("deletion") === true;
        side = deletion ? "old" : "new";
        num = lineNo(deletion ? nums[0] : nums[1]);
      }
      key = `${file} ${side} ${num}`;
      stream = `${file} ${side} ${hunk}`;
    }
    return { text: text.replace(/\n$/, ""), spans: sorted, key, stream, telos };
  });
};

const read = (page: Page): Promise<Array<LineInfo>> => page.evaluate(collect);

/** Every line of each stream equals the engine's colours for that stream. */
const expectStreamsMatch = (lines: ReadonlyArray<LineInfo>) => {
  const streams = new Map<string, Array<LineInfo>>();
  for (const l of lines) {
    if (!l.telos) {
      expect(l.spans, `not Telos: ${l.key}`).toEqual([]);
      continue;
    }
    const s = streams.get(l.stream) ?? [];
    s.push(l);
    streams.set(l.stream, s);
  }
  let checked = 0;
  for (const [name, stream] of streams) {
    const want = expected(stream.map((l) => l.text));
    stream.forEach((l, i) => {
      expect(l.spans, `${name}: ${l.key} ${JSON.stringify(l.text)}`).toEqual(want[i]);
      checked++;
    });
  }
  return checked;
};

const total = (lines: ReadonlyArray<LineInfo>) => lines.reduce((n, l) => n + l.spans.length, 0);

/** The served body, parsed as the browser parses it, to check the page was not changed. */
const bodyOf = (page: Page, html: string) =>
  page.evaluate((src) => new DOMParser().parseFromString(src, "text/html").body.innerHTML, html);

let context: BrowserContext;
let profile: string;

const open = async (name: keyof typeof URLS, scheme: "light" | "dark" = "light"): Promise<Page> => {
  const page = await context.newPage();
  await page.emulateMedia({ colorScheme: scheme });
  await page.goto(URLS[name]);
  return page;
};

/** Wait until the extension has painted and two reads agree (a pass is finished). */
const settled = async (page: Page, atLeast = 1): Promise<Array<LineInfo>> => {
  let last = "";
  for (let i = 0; i < 100; i++) {
    const lines = await read(page);
    const now = JSON.stringify(lines);
    if (total(lines) >= atLeast && now === last) return lines;
    last = now;
    await page.waitForTimeout(150);
  }
  throw new Error("the extension did not settle");
};

beforeAll(async () => {
  mkdirSync(shots, { recursive: true });
  profile = mkdtempSync(join(tmpdir(), "telos-github-"));
  context = await chromium.launchPersistentContext(profile, {
    channel: "chromium",
    headless: true,
    viewport: { width: 1280, height: 900 },
    args: [`--disable-extensions-except=${dist}`, `--load-extension=${dist}`],
  });
  if (!LIVE) {
    // Offline: github.com answers with the fixtures; anything else is refused.
    await context.route("**/*", (route) => {
      const url = route.request().url();
      const name = (Object.keys(URLS) as Array<keyof typeof URLS>).find((k) => URLS[k] === url);
      if (name !== undefined) return route.fulfill({ contentType: "text/html", body: fixture(name) });
      if (url.startsWith("https://github.com/synthetic/"))
        return route.fulfill({ contentType: "text/html", body: synthetic });
      return route.abort();
    });
  }
}, 60_000);

afterAll(async () => {
  await context?.close();
  if (profile !== undefined) rmSync(profile, { recursive: true, force: true });
});

// A long file the way GitHub's code view serves it: the whole text in the hidden textarea,
// only the first lines rendered.
const corpus = readFileSync(join(root, "../../examples/atm.telos"), "utf8").replace(/\n$/, "").split("\n");
const bigLines = Array.from({ length: 20_000 }, (_, i) => corpus[i % corpus.length] ?? "");
const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const synthetic = `<!doctype html><html><head><meta charset="utf-8"></head><body>
<textarea id="read-only-cursor-text-area">${escape(bigLines.join("\n"))}</textarea>
<div class="react-code-lines">${bigLines
  .slice(0, 300)
  .map((l, i) => `<div id="LC${i + 1}" class="react-file-line" style="white-space:pre">${escape(l)}</div>`)
  .join("")}</div></body></html>`;

describe.skipIf(LIVE)("fixtures from github.com", () => {
  it("colours a .telos file exactly as the engine does, from the full file text", async () => {
    const page = await open("blob");
    const lines = await settled(page);
    const blob = lines.filter((l) => l.stream === "blob");
    expect(blob.length).toBeGreaterThan(50);
    // The page is of an older commit than this one, so the text is the page's own.
    const text = await page.evaluate(
      () => document.querySelector<HTMLTextAreaElement>("#read-only-cursor-text-area")?.value ?? "",
    );
    const want = expected(text.replace(/\n$/, "").split("\n"));
    for (const l of blob) expect(l.spans, l.key).toEqual(want[Number(l.key.slice(2)) - 1]);
    expect(await page.evaluate(() => document.body.innerHTML)).toBe(await bodyOf(page, fixture("blob")));
    await page.close();
  });

  it("colours split diffs per side, starting over at each hunk", async () => {
    const page = await open("pr-split");
    const lines = await settled(page);
    const checked = expectStreamsMatch(lines);
    expect(checked).toBeGreaterThan(20);
    expect(total(lines)).toBeGreaterThan(50);
    expect(await page.evaluate(() => document.body.innerHTML)).toBe(await bodyOf(page, fixture("pr-split")));
    await page.close();
  });

  it("colours unified and React diffs the same as the split view, line for line", async () => {
    const split = await open("pr-split");
    const bySide = new Map((await settled(split)).map((l) => [l.key, l]));
    await split.close();
    for (const name of ["pr-unified", "commit"] as const) {
      const page = await open(name);
      const lines = await settled(page);
      let same = 0;
      for (const l of lines) {
        const other = bySide.get(l.key);
        if (other === undefined || other.text !== l.text) continue;
        expect(l.spans, `${name} ${l.key}`).toEqual(other.spans);
        same++;
      }
      expect(same, name).toBeGreaterThan(20);
      expect(await page.evaluate(() => document.body.innerHTML)).toBe(await bodyOf(page, fixture(name)));
      await page.close();
    }
  });

  it("leaves files that are not Telos alone", async () => {
    const page = await open("pr-unified");
    await settled(page);
    const json = await page.evaluate(() => {
      const file = [...document.querySelectorAll("div.file")].find(
        (f) => !f.getAttribute("data-tagsearch-path")?.endsWith(".telos"),
      );
      if (file === undefined) return -1;
      let n = 0;
      for (const [, h] of CSS.highlights)
        for (const r of h as unknown as Iterable<AbstractRange>) if (file.contains(r.startContainer)) n++;
      return n;
    });
    expect(json).toBe(0);
    await page.close();
  });

  it("colours ```telos fences in Markdown, and only those", async () => {
    const page = await open("markdown");
    const lines = await settled(page);
    const blocks = lines.filter((l) => l.stream.startsWith("md"));
    expect(blocks.length).toBeGreaterThan(1);
    for (const block of blocks) {
      const want = expected(block.text.split("\n"));
      let offset = 0;
      const flat: Array<string> = [];
      block.text.split("\n").forEach((line, i) => {
        for (const s of want[i] ?? []) {
          const [range, cls] = s.split(" ");
          const [a, b] = (range ?? "").split("-").map(Number);
          flat.push(`${(a ?? 0) + offset}-${(b ?? 0) + offset} ${cls}`);
        }
        offset += line.length + 1;
      });
      expect(block.spans, block.text.slice(0, 40)).toEqual(flat);
    }
    const others = await page.evaluate(() => {
      let n = 0;
      for (const [, h] of CSS.highlights)
        for (const r of h as unknown as Iterable<AbstractRange>)
          if (r.startContainer.parentElement?.closest("pre")?.getAttribute("lang") !== "telos") n++;
      return n;
    });
    expect(others).toBe(0);
    await page.close();
  });

  it("keeps selection and copy as GitHub has them", async () => {
    // The text a selection of the whole file copies, with and without the extension.
    const selectAll = () => {
      const lines = document.querySelector(".react-code-lines");
      const sel = getSelection();
      if (lines === null || sel === null) return null;
      sel.selectAllChildren(lines);
      return sel.toString();
    };
    const page = await open("blob");
    await settled(page);
    const withExtension = await page.evaluate(selectAll);
    await page.close();
    const plain = await chromium.launch({ headless: true });
    const bare = await plain.newPage();
    await bare.setContent(fixture("blob"));
    const without = await bare.evaluate(selectAll);
    await plain.close();
    expect(withExtension).not.toBeNull();
    expect(withExtension).toBe(without);
  });

  it("follows the page as GitHub changes it", async () => {
    const page = await open("markdown");
    const before = total(await settled(page));
    // A comment with a fence appears (as after posting or loading more of a thread).
    await page.evaluate(() => {
      const pre = document.createElement("pre");
      pre.setAttribute("lang", "telos");
      pre.id = "added";
      pre.innerHTML = "<code>fn added() -&gt; Int { 1 } // later</code>";
      document.body.append(pre);
    });
    const grown = await settled(page, before + 1);
    const added = grown.find((l) => l.text.startsWith("fn added"));
    expect(added?.spans).toEqual(expected([added?.text ?? ""])[0]);
    // It is edited in place (a React re-render with new text).
    await page.evaluate(() => {
      const code = document.querySelector("#added > code");
      if (code !== null) code.textContent = '"text" // and a comment';
    });
    let edited: LineInfo | undefined;
    for (let i = 0; i < 40 && edited === undefined; i++) {
      await page.waitForTimeout(150);
      edited = (await read(page)).find((l) => l.text.startsWith('"text"') && l.spans.length === 2);
    }
    expect(edited?.spans).toEqual(expected([edited?.text ?? ""])[0]);
    // It goes away (navigation): its ranges go with it.
    await page.evaluate(() => document.querySelector("#added")?.remove());
    let after = -1;
    for (let i = 0; i < 40 && after !== before; i++) {
      await page.waitForTimeout(150);
      after = await page.evaluate(() => {
        let n = 0;
        for (const [name, h] of CSS.highlights) if (name.startsWith("telos-")) n += h.size;
        return n;
      });
    }
    expect(after).toBe(before);
    await page.close();
  });

  it("keeps the page responsive on a 20 000-line file", async () => {
    const page = await context.newPage();
    await page.addInitScript(() => {
      const w = window as unknown as { tasks: Array<[number, number]> };
      w.tasks = [];
      new PerformanceObserver((list) => {
        for (const e of list.getEntries()) w.tasks.push([e.startTime, e.duration]);
      }).observe({ type: "longtask", buffered: true });
    });
    const start = Date.now();
    await page.goto("https://github.com/synthetic/big/blob/main/big.telos");
    const lines = await settled(page, 100);
    const elapsed = Date.now() - start;
    // Long tasks (over 50 ms) after the document is parsed, when the content script runs;
    // parsing a 20 000-line page is itself one.
    const longest = await page.evaluate(() => {
      const nav = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined;
      const parsed = nav?.domInteractive ?? 0;
      const tasks = (window as unknown as { tasks: Array<[number, number]> }).tasks;
      return Math.max(0, ...tasks.filter(([start]) => start >= parsed).map(([, d]) => d));
    });
    console.log(`20 000 lines: coloured in ${elapsed} ms (including load), longest task after parsing ${longest.toFixed(0)} ms`);
    const want = expected(bigLines);
    for (const l of lines) expect(l.spans, l.key).toEqual(want[Number(l.key.slice(2)) - 1]);
    expect(longest).toBeLessThan(50);
    await page.close();
  });

  it("uses GitHub's colours in light and dark", async () => {
    for (const name of Object.keys(URLS) as Array<keyof typeof URLS>) {
      for (const scheme of ["light", "dark"] as const) {
        const page = await open(name, scheme);
        await settled(page);
        await page.screenshot({ path: join(shots, `${name}-${scheme}.png`) });
        await page.close();
      }
    }
  });
});

describe.runIf(LIVE)("live github.com", () => {
  for (const name of Object.keys(URLS) as Array<keyof typeof URLS>) {
    it(`colours ${name}`, async () => {
      for (const scheme of ["light", "dark"] as const) {
        const page = await open(name, scheme);
        const lines = await settled(page, 10);
        if (name === "pr-split") expectStreamsMatch(lines);
        await page.screenshot({ path: join(shots, `live-${name}-${scheme}.png`) });
        await page.close();
      }
    });
  }

  it("colours after GitHub's in-page navigation", async () => {
    const page = await context.newPage();
    await page.goto(`${REPO}/tree/${REF}/examples`);
    await page.evaluate(() => ((window as unknown as { marker: boolean }).marker = true));
    await page.locator('a[href$="/examples/atm.telos"]:visible').first().click();
    await page.waitForURL(/atm\.telos$/);
    // Still the same document: GitHub navigated in place, without a load.
    expect(await page.evaluate(() => (window as unknown as { marker?: boolean }).marker)).toBe(true);
    const lines = await settled(page, 10);
    expect(lines.some((l) => l.stream === "blob" && l.spans.length > 0)).toBe(true);
    await page.screenshot({ path: join(shots, "live-navigation.png") });
    await page.close();
  });
});
