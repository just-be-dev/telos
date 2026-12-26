// From units (github.ts) to coloured spans per element (highlight.ts): tokenize each stream
// with the grammar, carrying the state from line to line and starting over at RESET, then
// map scopes to classes. Bounded: long lines and long streams are left uncoloured, and the
// work is a generator so the caller can spread it over several tasks.

import { RESET, type Stream, type Unit } from "./github.ts";
import { classOf } from "./scopes.ts";
import type { Span } from "./highlight.ts";
import { type Grammar, initialStack, tokenizeLine } from "./textmate.ts";

/** Longer lines get no colour and do not change the state (GitHub minified-like text). */
const MAX_LINE_LENGTH = 5000;
/** Lines of one stream past this are left uncoloured. */
const MAX_STREAM_LINES = 50_000;
/** Yield to the caller after this many lines. */
const LINES_PER_SLICE = 400;
/** Streams that a StreamCache keeps. */
const CACHED_STREAMS = 64;

type LineSpans = ReadonlyArray<Span>;

/** Spans of each line of a stream (one entry per Line, RESET entries skipped). */
const tokenizeStream = function* (grammar: Grammar, stream: Stream): Generator<void, Array<LineSpans>> {
  const out: Array<LineSpans> = [];
  let stack = initialStack(grammar);
  let n = 0;
  for (const line of stream) {
    if (line === RESET) {
      stack = initialStack(grammar);
      continue;
    }
    if (n >= MAX_STREAM_LINES || line.text.length > MAX_LINE_LENGTH) {
      out.push([]);
      n++;
      continue;
    }
    const result = tokenizeLine(line.text, stack);
    stack = result.stack;
    const spans: Array<Span> = [];
    for (const t of result.tokens) {
      const cls = classOf(t.scopes);
      if (cls === null) continue;
      const prev = spans[spans.length - 1];
      if (prev !== undefined && prev.cls === cls && prev.end === t.start) {
        spans[spans.length - 1] = { start: prev.start, end: t.end, cls };
      } else {
        spans.push({ start: t.start, end: t.end, cls });
      }
    }
    out.push(spans);
    if (++n % LINES_PER_SLICE === 0) yield;
  }
  return out;
};

/** A small cache of tokenized streams by text, so unchanged code is not tokenized again. */
export class StreamCache {
  private readonly map = new Map<string, Array<LineSpans>>();
  get(key: string): Array<LineSpans> | undefined {
    const hit = this.map.get(key);
    if (hit !== undefined) {
      this.map.delete(key);
      this.map.set(key, hit);
    }
    return hit;
  }
  set(key: string, value: Array<LineSpans>): void {
    this.map.set(key, value);
    while (this.map.size > CACHED_STREAMS) {
      const oldest = this.map.keys().next();
      if (oldest.done === true) break;
      this.map.delete(oldest.value);
    }
  }
}

const streamKey = (stream: Stream): string => {
  let key = "";
  for (const line of stream) key += line === RESET ? "\u0001" : `${line.text}\n`;
  return key;
};

/** The spans for every element of a unit, each element's spans sorted. */
export const planUnit = function* (
  grammar: Grammar,
  unit: Unit,
  cache: StreamCache,
): Generator<void, Map<Element, Array<Span>>> {
  const byElement = new Map<Element, Array<Span>>();
  for (const stream of unit.streams) {
    const key = streamKey(stream);
    let spans = cache.get(key);
    if (spans === undefined) {
      spans = yield* tokenizeStream(grammar, stream);
      cache.set(key, spans);
    }
    let i = 0;
    for (const line of stream) {
      if (line === RESET) continue;
      const lineSpans = spans[i++] ?? [];
      if (line.el === undefined) continue;
      let list = byElement.get(line.el);
      if (list === undefined) {
        list = [];
        byElement.set(line.el, list);
      }
      for (const s of lineSpans) {
        list.push(line.offset === 0 ? s : { start: s.start + line.offset, end: s.end + line.offset, cls: s.cls });
      }
    }
  }
  return byElement;
};
