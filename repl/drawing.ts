// An error of the composed program (engine.ts), drawn by the compiler the way `telos check` shows
// it on a terminal. The places move into what the reader knows: the input as it was typed, and
// each definition by its name. The Blood REPL does the same (blood/repl/relocated.blood).
import type { Diagnostic, DiagnosticPlace, TelosWasm } from "../src/wasm/index.ts";

/** One piece of the composed program source, for mapping errors back. */
export interface Segment {
  /** 1-based first line in the composed source. */
  readonly start: number;
  readonly lines: number;
  /** Definition name for older definitions; null for the submitted input. */
  readonly owner: string | null;
  /** 1-based line in the input that `start` corresponds to (input segments). */
  readonly inputLine: number;
  readonly colShift: number;
  /** For the expression wrapper: where the input ends, to place "unexpected end" errors. */
  readonly inputEnd?: { readonly line: number; readonly col: number };
}

/** A program made of the session's definitions and an input, and which part is whose. */
export interface Composed {
  readonly source: string;
  readonly input: string;
  readonly segments: ReadonlyArray<Segment>;
}

/** An error as a picture, in ANSI colors: `pieces` cuts it up for a page. */
export interface Drawing {
  /** For a page with room, and for a phone. */
  readonly wide: string;
  readonly narrow: string;
  /** What the picture says besides the message, for those who don't see it. */
  readonly notes: ReadonlyArray<string>;
}

/** The columns of `Drawing.wide` and `Drawing.narrow`. style.css gives each the room it needs. */
export const WIDE = 76;
export const NARROW = 40;
/** The name of the input in a drawing, and of the session in diagnostics. */
export const INPUT = "<input>";
/** A longer message is a wall of text, which the page shows as it is. */
const LONGEST_MESSAGE = 4_000;

/** A line and a UTF-16 column, from 1, in the input (`owner` null) or in a definition. */
export interface Position {
  readonly owner: string | null;
  readonly line: number;
  readonly col: number;
  /** It was behind the input, in what the REPL puts around it. */
  readonly beyond: boolean;
}

/** Where a line and column of the composed source are for the reader. */
export function positionOf(
  segments: ReadonlyArray<Segment>,
  at: { readonly line: number; readonly col: number },
): Position | undefined {
  const seg = segments.find((s) => at.line >= s.start && at.line < s.start + s.lines);
  if (seg === undefined) return undefined;
  const { owner } = seg;
  if (owner !== null) return { owner, line: at.line - seg.start + 1, col: at.col, beyond: false };
  const line = seg.inputLine + (at.line - seg.start);
  if (seg.inputEnd && line > seg.inputEnd.line) return { owner, ...seg.inputEnd, beyond: true };
  const col = at.line === seg.start ? Math.max(1, at.col - seg.colShift) : at.col;
  return { owner, line, col, beyond: false };
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** `line 2, column 5`, with the definition or the module it is in. */
export const spoken = (at: Position | { readonly line: number; readonly col: number }): string =>
  `${"owner" in at && at.owner !== null ? `in the definition of ${at.owner}, ` : ""}line ${at.line}, column ${at.col}`;

export function drawing(
  telos: TelosWasm,
  diagnostic: Diagnostic,
  message: string,
  composed: Composed,
): Drawing | undefined {
  if (!telos.supports("draw") || message.length > LONGEST_MESSAGE) return undefined;
  const bytes = encoder.encode(composed.source);
  const sources = [{ name: INPUT, text: composed.input }];

  /** The text of a definition; the input is there already. */
  const textOf = (owner: string | null): { readonly name: string; readonly text: string } => {
    const name = owner ?? INPUT;
    const known = sources.find((s) => s.name === name);
    if (known !== undefined) return known;
    const seg = composed.segments.find((s) => s.owner === owner);
    const lines = composed.source.split("\n");
    const text = seg === undefined ? "" : lines.slice(seg.start - 1, seg.start - 1 + seg.lines);
    const added = { name, text: typeof text === "string" ? text : text.join("\n") };
    sources.push(added);
    return added;
  };
  const positionAt = (offset: number): Position | undefined => {
    const before = decoder.decode(bytes.subarray(0, offset)).split("\n");
    const col = (before.at(-1)?.length ?? 0) + 1;
    return positionOf(composed.segments, { line: before.length, col });
  };
  /** The bytes of the text before `at`. */
  const offsetOf = (text: string, at: Position): number => {
    const lines = text.split("\n");
    const before = [
      ...lines.slice(0, at.line - 1),
      (lines[at.line - 1] ?? "").slice(0, at.col - 1),
    ];
    return encoder.encode(before.join("\n")).length;
  };
  const inModule = (place: DiagnosticPlace): boolean =>
    place.origin !== undefined && place.origin !== INPUT;
  const moved = (place: DiagnosticPlace) => {
    if (place.span === undefined) return {};
    if (inModule(place)) return { span: place.span, origin: place.origin ?? INPUT };
    const start = positionAt(place.span.start);
    const end = positionAt(place.span.end);
    if (start === undefined || end === undefined) return {};
    const { name, text } = textOf(start.owner);
    const from = offsetOf(text, start);
    const to = end.owner === start.owner ? offsetOf(text, end) : from;
    return { span: { start: from, end: Math.max(from, to) }, origin: name };
  };
  const where = (place: DiagnosticPlace): string => {
    if (inModule(place)) return `in ${place.origin}, line ${place.line}, column ${place.col}`;
    const at = place.span && positionAt(place.span.start);
    return at === undefined ? "" : spoken(at);
  };

  const { severity, code, help } = diagnostic;
  const related = diagnostic.related ?? [];
  const relocated = {
    severity,
    code,
    // The page's message names the module that the place is in; the drawing shows it.
    message: inModule(diagnostic) ? diagnostic.message : message,
    ...moved(diagnostic),
    related: related.map((r) => ({ ...moved(r), message: r.message })),
    ...(help === undefined ? {} : { help: { message: help.message } }),
  };
  // Without a place there is nothing to show but the message.
  if (relocated.span === undefined) return undefined;
  const at = (width: number) => telos.draw(relocated, sources, { width, color: true }).trimEnd();
  return {
    wide: at(WIDE),
    narrow: at(NARROW),
    notes: [
      ...related.map((r) => `${where(r)}: ${r.text === undefined ? "" : `${r.text} `}${r.message}`),
      ...(help === undefined ? [] : [`help: ${help.message}`]),
    ],
  };
}

export interface Piece {
  readonly text: string;
  /** What its color means; `undefined` for plain text. */
  readonly ink?: string;
  /** The columns of a character that the page's font may not have, or not as wide. */
  readonly columns?: number;
}

/** The colors of blood/draw/look.blood. */
const INKS: Record<string, string> = {
  "31": "error",
  "33": "warning",
  "35": "first",
  "34": "second",
  "32": "third",
  "2": "dim",
  "36;1;4": "place",
  "36": "help",
};

/** What Plex Mono has, in the two files that the site loads, one column wide. */
const OWN = /^[\u0020-\u00ff\u2018-\u201d\u2026\u2500-\u259f]$/u;
const TWO_COLUMNS =
  /[\p{Extended_Pictographic}\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60\uffe0-\uffe6]/u;
/** The signs of a drawing that Plex Mono doesn't have. */
const SIGNS = new Set(["⋮", "▶", "⚠"]);

const segmenter =
  typeof Intl !== "undefined" && "Segmenter" in Intl ? new Intl.Segmenter() : undefined;
const graphemes = (text: string): ReadonlyArray<string> =>
  segmenter === undefined ? [...text] : Array.from(segmenter.segment(text), (s) => s.segment);

/** A drawing cut up by color, for a page. The texts are the drawing's own characters. */
export function pieces(drawn: string): ReadonlyArray<Piece> {
  const out: Array<Piece> = [];
  const push = (text: string, ink: string | undefined): void => {
    let plain = "";
    const flush = (): void => {
      if (plain !== "") out.push({ text: plain, ...(ink === undefined ? {} : { ink }) });
      plain = "";
    };
    for (const g of graphemes(text)) {
      if (g === "\n" || OWN.test(g)) {
        plain += g;
        continue;
      }
      flush();
      const columns = !SIGNS.has(g) && TWO_COLUMNS.test(g) ? 2 : 1;
      out.push({ text: g, columns, ...(ink === undefined ? {} : { ink }) });
    }
    flush();
  };
  // An escape in the source is another character in the drawing, so these are all colors.
  // oxlint-disable-next-line no-control-regex
  const colored = /\u001b\[([0-9;]*)m([^\u001b]*)/g;
  const first = drawn.indexOf("\u001b");
  push(first < 0 ? drawn : drawn.slice(0, first), undefined);
  for (const [, codes = "", text = ""] of drawn.matchAll(colored)) push(text, INKS[codes]);
  return out;
}
