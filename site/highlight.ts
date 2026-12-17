// Build-time syntax highlighting for Telos code on static pages. It runs the
// REPL editor's tokenizer (repl/Editor.ts), so the homepage colors code the way
// the REPL and the tour do, and ships no JavaScript for it.
import { StringStream } from "@codemirror/language";
import { telosTokenizer } from "../repl/Editor.ts";

export interface Token {
  readonly text: string;
  /** The tokenizer's style (keyword, string, typeName, ...), or null for plain text. */
  readonly style: string | null;
}

/** Splits Telos source into styled tokens; their texts concatenate back to the source. */
export const tokenize = (source: string): Array<Token> => {
  const out: Array<Token> = [];
  const push = (text: string, style: string | null) => {
    const last = out[out.length - 1];
    if (last !== undefined && last.style === style)
      out[out.length - 1] = { text: last.text + text, style };
    else out.push({ text, style });
  };
  const state = telosTokenizer.startState?.(4) ?? null;
  source.split("\n").forEach((line, i) => {
    if (i > 0) push("\n", null);
    const stream = new StringStream(line, 4, 4);
    while (!stream.eol()) {
      const style = telosTokenizer.token(stream, state);
      push(stream.current(), style);
      stream.start = stream.pos;
    }
  });
  return out;
};

// Tokenizer styles that get a color; the rest render as plain text.
const CLASSES: Record<string, string> = {
  keyword: "tok-keyword",
  string: "tok-string",
  number: "tok-number",
  atom: "tok-number",
  comment: "tok-comment",
  typeName: "tok-type",
  operator: "tok-operator",
};

export const classFor = (style: string | null): string | undefined =>
  style === null ? undefined : CLASSES[style];
