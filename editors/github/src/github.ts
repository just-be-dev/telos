// Where Telos is on a github.com page, read from GitHub's markup (checked against the
// live site; test/fixtures holds trimmed copies of each view):
//
// - a .telos file (React code view): lines are `div#LC<n>.react-file-line`, and the whole
//   file is in `textarea#read-only-cursor-text-area`, so the state at each line is exact
//   even when only some lines are rendered (long files are virtualized);
// - diffs in the classic view (pull request files, compare): `div.file` with
//   `data-tagsearch-path` / `data-file-type`, rows of `td.blob-code > .blob-code-inner`,
//   split cells marked `data-split-side`;
// - diffs in the React view (commits, the new pull request view): `table[data-diff-anchor]`
//   with `tr.diff-line-row` and `td.diff-text-cell code.diff-text > .diff-text-inner`, the
//   file name in the `h3` of the file header;
// - Markdown (READMEs, .md files, comments): ```telos fences render as `pre[lang="telos"]`
//   because GitHub has no Telos grammar.
//
// Each place becomes a Unit: one or more streams of lines tokenized in order. A diff has
// an old stream (deletions and context) and a new one (additions and context), each
// starting over at every hunk. A line has the element whose text it is, or none when it
// only feeds the state (the old side of a unified context line, a virtualized line).

export interface Line {
  readonly text: string;
  /** The element showing the line, if any. */
  readonly el: Element | undefined;
  /** Where the line starts in the element's text (a Markdown block holds many lines). */
  readonly offset: number;
}

/** Lines in order; RESET starts the grammar over (a diff hunk begins mid-file). */
export type Stream = Array<Line | typeof RESET>;

export const RESET = "reset" as const;

export interface Unit {
  /** What the unit is, for logs and tests. */
  readonly kind: "blob" | "diff" | "markdown";
  readonly root: Element;
  readonly streams: ReadonlyArray<Stream>;
}

/** The text of a line element: its text nodes in order, as a Range over it would see them. */
export const textOf = (el: Element): string => {
  // textContent is the concatenation of descendant text nodes, which is what ranges index.
  return el.textContent ?? "";
};

const isTelosPath = (path: string | null | undefined): boolean =>
  path !== null && path !== undefined && /\.telos$/i.test(path.trim().replace(/[\u200e\u200f]/g, ""));

// --- the code view of a file -------------------------------------------------------------------

const blobUnit = (doc: Document): Unit | undefined => {
  // /<owner>/<repo>/blob/<ref>/<path>.telos (refs can contain slashes; the path ends it).
  const path = decodeURIComponent(doc.location.pathname);
  if (!/^\/[^/]+\/[^/]+\/blob\/.+\.telos$/i.test(path)) return undefined;
  const lines = doc.querySelectorAll<HTMLElement>(".react-code-lines [id^='LC'].react-file-line");
  const first = lines[0];
  if (first === undefined) return undefined;
  const root = first.closest(".react-code-lines") ?? first.parentElement ?? first;
  const byNumber = new Map<number, Element>();
  for (const el of lines) {
    const n = Number(el.id.slice(2));
    if (Number.isInteger(n) && n > 0) byNumber.set(n, el);
  }
  const area = doc.querySelector<HTMLTextAreaElement>("textarea#read-only-cursor-text-area");
  const full = area?.value;
  const stream: Stream = [];
  if (full !== undefined && full !== "") {
    const texts = full.split("\n");
    if (texts.length > 1 && texts[texts.length - 1] === "") texts.pop();
    texts.forEach((raw, i) => {
      const text = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
      const el = byNumber.get(i + 1);
      // Use the element only when it shows exactly this line.
      stream.push({ text, el: el !== undefined && shows(el, text) ? el : undefined, offset: 0 });
    });
  } else {
    // No full text: the rendered lines, in order, starting over at each gap.
    let prev = 0;
    for (const [n, el] of [...byNumber].sort((a, b) => a[0] - b[0])) {
      if (n !== prev + 1) stream.push(RESET);
      stream.push({ text: textOf(el).replace(/\n$/, ""), el, offset: 0 });
      prev = n;
    }
  }
  return { kind: "blob", root, streams: [stream] };
};

/** Whether a rendered line shows `text` (an empty line renders as a newline or a space). */
const shows = (el: Element, text: string): boolean => {
  const t = textOf(el).replace(/\n$/, "");
  return t === text || (text === "" && (t === "" || t === " "));
};

// --- diffs ---------------------------------------------------------------------------------

type Side = "old" | "new" | "both";

const pushLine = (old: Stream, neu: Stream, side: Side, text: string, el: Element) => {
  if (side === "old") old.push({ text, el, offset: 0 });
  else if (side === "new") neu.push({ text, el, offset: 0 });
  else {
    old.push({ text, el: undefined, offset: 0 });
    neu.push({ text, el, offset: 0 });
  }
};

const diffText = (inner: Element): string => textOf(inner).replace(/\n$/, "");

/** The classic diff table of one file (pull request files, compare). */
const classicDiff = (file: Element): Unit | undefined => {
  const table = file.querySelector("table.diff-table");
  if (table === null) return undefined;
  const old: Stream = [];
  const neu: Stream = [];
  for (const row of table.querySelectorAll("tr")) {
    if (row.classList.contains("js-expandable-line") || row.querySelector(".blob-code-hunk") !== null) {
      old.push(RESET);
      neu.push(RESET);
      continue;
    }
    const cells = [...row.querySelectorAll("td.blob-code")].filter(
      (td) => td.querySelector(".blob-code-inner") !== null,
    );
    for (const cell of cells) {
      const inner = cell.querySelector(".blob-code-inner");
      if (inner === null) continue;
      const split = cell.getAttribute("data-split-side");
      const side: Side =
        split === "left"
          ? "old"
          : split === "right"
            ? "new"
            : cell.classList.contains("blob-code-deletion")
              ? "old"
              : cell.classList.contains("blob-code-addition")
                ? "new"
                : "both";
      pushLine(old, neu, side, diffText(inner), inner);
    }
  }
  return { kind: "diff", root: table, streams: [old, neu] };
};

/** The file name above a React diff table: the nearest ancestor with one `h3` header. */
const reactDiffPath = (table: Element): string | undefined => {
  let el: Element | null = table.parentElement;
  for (let hops = 0; el !== null && hops < 6; hops++, el = el.parentElement) {
    const named = el.querySelector("[data-file-path], [data-tagsearch-path]");
    if (named !== null) return named.getAttribute("data-file-path") ?? named.getAttribute("data-tagsearch-path") ?? undefined;
    const headers = el.querySelectorAll("h3");
    if (headers.length === 1) return headers[0]?.textContent ?? undefined;
    if (headers.length > 1) return undefined;
  }
  return undefined;
};

/** A React diff table (commits, the new pull request view). */
const reactDiff = (table: Element): Unit => {
  const old: Stream = [];
  const neu: Stream = [];
  for (const row of table.querySelectorAll("tr.diff-line-row")) {
    if (row.querySelector(".diff-hunk-cell") !== null) {
      old.push(RESET);
      neu.push(RESET);
      continue;
    }
    const cells = [...row.querySelectorAll("td.diff-text-cell")].filter(
      (td) => td.querySelector(".diff-text-inner") !== null,
    );
    cells.forEach((cell, i) => {
      const inner = cell.querySelector(".diff-text-inner");
      if (inner === null) return;
      const code = cell.querySelector("code.diff-text");
      const side: Side =
        cells.length === 2
          ? i === 0
            ? "old"
            : "new"
          : code?.classList.contains("deletion")
            ? "old"
            : code?.classList.contains("addition")
              ? "new"
              : "both";
      pushLine(old, neu, side, diffText(inner), inner);
    });
  }
  return { kind: "diff", root: table, streams: [old, neu] };
};

// --- Markdown ------------------------------------------------------------------------------

const markdownUnit = (pre: Element): Unit | undefined => {
  // Already highlighted by GitHub (a future Linguist grammar): leave it alone.
  if (pre.querySelector("span[class^='pl-']") !== null) return undefined;
  const code = pre.querySelector(":scope > code") ?? pre;
  const stream: Stream = [];
  let offset = 0;
  for (const text of textOf(code).split("\n")) {
    stream.push({ text, el: code, offset });
    offset += text.length + 1;
  }
  return { kind: "markdown", root: code, streams: [stream] };
};

/** Every place on the page with Telos in it. */
export const findUnits = (doc: Document): Array<Unit> => {
  const units: Array<Unit> = [];
  const blob = blobUnit(doc);
  if (blob !== undefined) units.push(blob);
  for (const file of doc.querySelectorAll("div.file")) {
    const path =
      file.getAttribute("data-tagsearch-path") ??
      file.querySelector("[data-path]")?.getAttribute("data-path") ??
      file.getAttribute("data-file-type");
    if (!isTelosPath(path)) continue;
    const unit = classicDiff(file);
    if (unit !== undefined) units.push(unit);
  }
  for (const table of doc.querySelectorAll("table[data-diff-anchor]")) {
    if (table.querySelector("tr.diff-line-row") === null) continue;
    if (!isTelosPath(reactDiffPath(table))) continue;
    units.push(reactDiff(table));
  }
  for (const pre of doc.querySelectorAll("pre[lang]")) {
    if (pre.getAttribute("lang")?.toLowerCase() !== "telos") continue;
    const unit = markdownUnit(pre);
    if (unit !== undefined) units.push(unit);
  }
  return units;
};
