import { syntaxError, type Loc } from "./errors.ts";

const KEYWORDS: ReadonlySet<string> = new Set([
  "effect",
  "impl",
  "for",
  "fn",
  "let",
  "mut",
  "requires",
  "as",
  "if",
  "else",
  "match",
  "with",
  "true",
  "false",
]);

// Longest symbols first so that "->" wins over "-".
const SYMBOLS: ReadonlyArray<string> = [
  "|>",
  "<|",
  "<-",
  "->",
  "=>",
  "==",
  "!=",
  "<=",
  ">=",
  "&&",
  "||",
  "..",
  "(",
  ")",
  "{",
  "}",
  "<",
  ">",
  ",",
  ".",
  ":",
  "=",
  "|",
  "+",
  "-",
  "*",
  "/",
  "%",
  "!",
  "?",
  "_",
];

const ESCAPES: Readonly<Record<string, string>> = { n: "\n", t: "\t", '"': '"', "\\": "\\" };

export type WordType = "ident" | "upper" | "keyword" | "symbol" | "string";

interface TokenBase extends Loc {
  /** True when at least one newline separates the token from the previous one. */
  readonly nl: boolean;
}

export type Token =
  | (TokenBase & { readonly type: WordType; readonly value: string })
  | (TokenBase & { readonly type: "int"; readonly value: bigint })
  | (TokenBase & { readonly type: "eof"; readonly value: null });

const isDigit = (c: string | undefined): boolean => c !== undefined && c >= "0" && c <= "9";
const isWordChar = (c: string | undefined): boolean => c !== undefined && /[A-Za-z0-9_]/.test(c);

// The parser uses `nl` to end expressions at line breaks.
export function tokenize(source: string): Array<Token> {
  const tokens: Array<Token> = [];
  let i = 0;
  let line = 1;
  let col = 1;
  let nl = true;

  const advance = (n = 1): void => {
    for (let k = 0; k < n; k++) {
      if (source[i] === "\n") {
        line++;
        col = 1;
      } else {
        col++;
      }
      i++;
    }
  };

  while (i < source.length) {
    const ch = source.charAt(i);
    if (ch === "\n") {
      nl = true;
      advance();
      continue;
    }
    if (ch === " " || ch === "\t" || ch === "\r") {
      advance();
      continue;
    }
    if (ch === "/" && source[i + 1] === "/") {
      while (i < source.length && source[i] !== "\n") advance();
      continue;
    }
    const loc: Loc = { line, col };
    const base = (): TokenBase => {
      const b = { line: loc.line, col: loc.col, nl };
      nl = false;
      return b;
    };

    if (isDigit(ch)) {
      let j = i;
      while (j < source.length && isDigit(source[j])) j++;
      if (source[j] === "." && isDigit(source[j + 1])) {
        throw syntaxError("Float literals are not supported by this prototype", loc);
      }
      tokens.push({ ...base(), type: "int", value: BigInt(source.slice(i, j)) });
      advance(j - i);
      continue;
    }

    if (/[A-Za-z]/.test(ch) || (ch === "_" && isWordChar(source[i + 1]))) {
      let j = i;
      while (j < source.length && isWordChar(source[j])) j++;
      const word = source.slice(i, j);
      const type = KEYWORDS.has(word)
        ? "keyword"
        : /[A-Z]/.test(word.charAt(0))
          ? "upper"
          : "ident";
      tokens.push({ ...base(), type, value: word });
      advance(j - i);
      continue;
    }

    if (ch === '"') {
      let j = i + 1;
      let text = "";
      while (j < source.length && source[j] !== '"') {
        const c = source.charAt(j);
        if (c === "\n") throw syntaxError("Unterminated string literal", loc);
        if (c === "{") {
          // The spec's examples use "{name}" inside strings, but the draft does not
          // define interpolation. Reject instead of guessing.
          throw syntaxError("String interpolation is not supported by this prototype", loc);
        }
        if (c === "\\") {
          const e = source[j + 1];
          const mapped = e === undefined ? undefined : ESCAPES[e];
          if (mapped === undefined) throw syntaxError(`Unknown escape \\${e ?? ""}`, loc);
          text += mapped;
          j += 2;
          continue;
        }
        text += c;
        j++;
      }
      if (j >= source.length) throw syntaxError("Unterminated string literal", loc);
      tokens.push({ ...base(), type: "string", value: text });
      advance(j + 1 - i);
      continue;
    }

    const sym = SYMBOLS.find((s) => source.startsWith(s, i));
    if (sym !== undefined) {
      tokens.push({ ...base(), type: "symbol", value: sym });
      advance(sym.length);
      continue;
    }
    throw syntaxError(`Unexpected character '${ch}'`, loc);
  }
  tokens.push({ type: "eof", value: null, line, col, nl: true });
  return tokens;
}
