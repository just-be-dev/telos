// Colouring without touching GitHub's DOM: each token becomes a StaticRange over the
// page's own text nodes, added to a CSS custom highlight (`telos-<class>`, styled with
// `::highlight()` in content.css). Nothing is inserted, removed or wrapped, so links,
// selection, copy, whitespace, find-in-page and GitHub's React state are untouched.

import { CLASSES, type HighlightClass } from "./scopes.ts";

/** A coloured span of an element's text: [start, end) in its text, and its class. */
export interface Span {
  readonly start: number;
  readonly end: number;
  readonly cls: HighlightClass;
}

interface Entry {
  readonly key: string;
  readonly nodes: ReadonlyArray<Text>;
  readonly ranges: ReadonlyArray<readonly [Highlight, StaticRange]>;
}

export interface Painter {
  /** Colour `el` with `spans`, replacing what it had. Returns the number of ranges made. */
  readonly paint: (el: Element, spans: ReadonlyArray<Span>) => number;
  /** Forget elements that left the page, or that are not in `keep` when it is given. */
  readonly prune: (keep?: ReadonlySet<Element>) => void;
  /** Ranges currently registered. */
  readonly size: () => number;
}

const textNodes = (el: Element): Array<Text> => {
  const out: Array<Text> = [];
  const walker = el.ownerDocument.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) out.push(n as Text);
  return out;
};

const keyOf = (el: Element, spans: ReadonlyArray<Span>): string => {
  let key = el.textContent ?? "";
  for (const s of spans) key += `\u0000${s.start},${s.end},${s.cls}`;
  return key;
};

/** The ranges still point into the element's current text nodes (StaticRange does not follow edits). */
const stillValid = (el: Element, entry: Entry): boolean => {
  const nodes = textNodes(el);
  if (nodes.length !== entry.nodes.length) return false;
  return nodes.every((n, i) => n === entry.nodes[i]);
};

/** A painter on the page's highlight registry; undefined where the API is missing. */
export const makePainter = (doc: Document): Painter | undefined => {
  const registry = doc.defaultView?.CSS?.highlights;
  const HighlightCtor = doc.defaultView?.Highlight;
  if (registry === undefined || HighlightCtor === undefined) return undefined;
  const highlights = new Map<HighlightClass, Highlight>();
  for (const cls of CLASSES) {
    const name = `telos-${cls}`;
    const existing = registry.get(name);
    const h = existing ?? new HighlightCtor();
    if (existing === undefined) registry.set(name, h);
    highlights.set(cls, h);
  }
  const entries = new Map<Element, Entry>();
  let count = 0;

  const clear = (el: Element) => {
    const entry = entries.get(el);
    if (entry === undefined) return;
    for (const [h, r] of entry.ranges) h.delete(r);
    count -= entry.ranges.length;
    entries.delete(el);
  };

  const paint = (el: Element, spans: ReadonlyArray<Span>): number => {
    const key = keyOf(el, spans);
    const old = entries.get(el);
    if (old !== undefined && old.key === key && stillValid(el, old)) return 0;
    clear(el);
    const nodes = textNodes(el);
    const ranges: Array<readonly [Highlight, StaticRange]> = [];
    // Spans are sorted and do not overlap, so one forward pass over the nodes finds them.
    const starts: Array<number> = [];
    let total = 0;
    for (const n of nodes) {
      starts.push(total);
      total += n.data.length;
    }
    let p = 0;
    const at = (offset: number, isEnd: boolean): readonly [Text, number] | undefined => {
      for (; p < nodes.length; p++) {
        const end = (starts[p] ?? 0) + (nodes[p]?.data.length ?? 0);
        if (isEnd ? offset <= end : offset < end) break;
      }
      const node = nodes[p];
      return node === undefined ? undefined : [node, offset - (starts[p] ?? 0)];
    };
    for (const span of spans) {
      if (span.end <= span.start || span.end > total) continue;
      const h = highlights.get(span.cls);
      const start = at(span.start, false);
      const end = at(span.end, true);
      if (h === undefined || start === undefined || end === undefined) continue;
      const range = new StaticRange({
        startContainer: start[0],
        startOffset: start[1],
        endContainer: end[0],
        endOffset: end[1],
      });
      h.add(range);
      ranges.push([h, range]);
    }
    entries.set(el, { key, nodes, ranges });
    count += ranges.length;
    return ranges.length;
  };

  const prune = (keep?: ReadonlySet<Element>) => {
    for (const el of [...entries.keys()]) {
      if (!el.isConnected || (keep !== undefined && !keep.has(el))) clear(el);
    }
  };

  return { paint, prune, size: () => count };
};
