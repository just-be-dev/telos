import { syntaxError } from "./errors.js";

const KEYWORDS = new Set([
  "effect", "impl", "for", "fn", "let", "mut", "run", "if", "else", "with", "true", "false",
]);

// Longest symbols first so that "->" wins over "-".
const SYMBOLS = [
  "|>", "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "..",
  "(", ")", "{", "}", "<", ">", ",", ".", ":", "=", "|", "+", "-", "*", "/", "%", "!", "?", "_",
];

// Token: { type: "ident" | "upper" | "int" | "string" | "keyword" | "symbol" | "eof",
//          value, line, col, nl }
// `nl` is true when at least one newline separates the token from the previous one.
// The parser uses it to end expressions at line breaks.
export function tokenize(source) {
  const tokens = [];
  let i = 0;
  let line = 1;
  let col = 1;
  let nl = true;

  const advance = (n = 1) => {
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
    const ch = source[i];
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
    const loc = { line, col };
    const push = (type, value) => {
      tokens.push({ type, value, ...loc, nl });
      nl = false;
    };

    if (/[0-9]/.test(ch)) {
      let j = i;
      while (j < source.length && /[0-9]/.test(source[j])) j++;
      if (source[j] === "." && /[0-9]/.test(source[j + 1] ?? "")) {
        throw syntaxError("Float literals are not supported by this prototype", loc);
      }
      push("int", BigInt(source.slice(i, j)));
      advance(j - i);
      continue;
    }

    if (/[A-Za-z]/.test(ch) || (ch === "_" && /[A-Za-z0-9_]/.test(source[i + 1] ?? ""))) {
      let j = i;
      while (j < source.length && /[A-Za-z0-9_]/.test(source[j])) j++;
      const word = source.slice(i, j);
      if (KEYWORDS.has(word)) push("keyword", word);
      else push(/[A-Z]/.test(word[0]) ? "upper" : "ident", word);
      advance(j - i);
      continue;
    }

    if (ch === '"') {
      let j = i + 1;
      let text = "";
      while (j < source.length && source[j] !== '"') {
        const c = source[j];
        if (c === "\n") throw syntaxError("Unterminated string literal", loc);
        if (c === "{") {
          // The spec's examples use "{name}" inside strings, but the draft does not
          // define interpolation. Reject instead of guessing.
          throw syntaxError("String interpolation is not supported by this prototype", loc);
        }
        if (c === "\\") {
          const e = source[j + 1];
          const map = { n: "\n", t: "\t", '"': '"', "\\": "\\" };
          if (!(e in map)) throw syntaxError(`Unknown escape \\${e ?? ""}`, loc);
          text += map[e];
          j += 2;
          continue;
        }
        text += c;
        j++;
      }
      if (j >= source.length) throw syntaxError("Unterminated string literal", loc);
      push("string", text);
      advance(j + 1 - i);
      continue;
    }

    const sym = SYMBOLS.find((s) => source.startsWith(s, i));
    if (sym) {
      push("symbol", sym);
      advance(sym.length);
      continue;
    }
    throw syntaxError(`Unexpected character '${ch}'`, loc);
  }
  tokens.push({ type: "eof", value: null, line, col, nl: true });
  return tokens;
}
