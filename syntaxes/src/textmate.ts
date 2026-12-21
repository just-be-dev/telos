// The TextMate engine VS Code uses (vscode-textmate on the Oniguruma regex
// engine), loaded with telos.tmLanguage.json. Tests and the `tokens` script
// tokenize through the `TextMate` service; nothing here ships with the grammar.
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";

// Both packages are UMD/CommonJS bundles: Node's ESM loader cannot see their
// named exports, so load them through require.
const require = createRequire(import.meta.url);
const textmate: typeof import("vscode-textmate") = require("vscode-textmate");
const oniguruma: typeof import("vscode-oniguruma") = require("vscode-oniguruma");

export const SCOPE = "source.telos";
export const GRAMMAR_PATH = fileURLToPath(new URL("../telos.tmLanguage.json", import.meta.url));

/** Per-line time limit: a line that takes longer is a catastrophic regex. */
export const LINE_TIME_LIMIT_MS = 250;

/** The grammar or the regex engine could not be loaded. */
export class GrammarLoadFailed extends Schema.TaggedError<GrammarLoadFailed>()(
  "GrammarLoadFailed",
  { message: Schema.String },
) {}

/** One token: its 0-based line, its columns, its text and its scope stack. */
export interface Token {
  readonly line: number;
  readonly start: number;
  readonly end: number;
  readonly text: string;
  readonly scopes: ReadonlyArray<string>;
}

/** Engine state around one line. */
export interface LineState {
  /** Rule stack depth before the line: 1 means no region (string, head, ...) is open. */
  readonly depthBefore: number;
  /** The engine gave up on the line (time limit). */
  readonly stoppedEarly: boolean;
}

export interface Tokenized {
  readonly tokens: ReadonlyArray<Token>;
  readonly lines: ReadonlyArray<LineState>;
  /** Rule stack depth after the last line. */
  readonly finalDepth: number;
}

export interface TextMateShape {
  /** Tokenize a whole text, line by line, carrying the rule stack across lines. */
  readonly tokenize: (text: string) => Effect.Effect<Tokenized>;
}

export class TextMate extends Context.Service<TextMate, TextMateShape>()(
  "telos/syntaxes/TextMate",
) {}

const load = Effect.fn("TextMate.load")(function* () {
  const wasm = yield* Effect.tryPromise({
    try: () => readFile(require.resolve("vscode-oniguruma/release/onig.wasm")),
    catch: (error) => new GrammarLoadFailed({ message: `onig.wasm: ${String(error)}` }),
  });
  yield* Effect.tryPromise({
    try: () => oniguruma.loadWASM(wasm),
    catch: (error) => new GrammarLoadFailed({ message: `loadWASM: ${String(error)}` }),
  });
  const source = yield* Effect.tryPromise({
    try: () => readFile(GRAMMAR_PATH, "utf8"),
    catch: (error) => new GrammarLoadFailed({ message: `${GRAMMAR_PATH}: ${String(error)}` }),
  });
  const registry = new textmate.Registry({
    onigLib: Promise.resolve({
      createOnigScanner: (patterns) => oniguruma.createOnigScanner(patterns),
      createOnigString: (text) => oniguruma.createOnigString(text),
    }),
    loadGrammar: (scope) =>
      Promise.resolve(scope === SCOPE ? textmate.parseRawGrammar(source, GRAMMAR_PATH) : null),
  });
  const grammar = yield* Effect.tryPromise({
    try: () => registry.loadGrammar(SCOPE),
    catch: (error) => new GrammarLoadFailed({ message: `loadGrammar: ${String(error)}` }),
  });
  if (grammar === null) {
    return yield* new GrammarLoadFailed({ message: `no grammar for ${SCOPE}` });
  }
  return grammar;
});

const tokenizeWith = (grammar: import("vscode-textmate").IGrammar, text: string): Tokenized => {
  const tokens: Array<Token> = [];
  const lines: Array<LineState> = [];
  let stack = textmate.INITIAL;
  text.split("\n").forEach((raw, line) => {
    // The lexer treats \r as whitespace; drop it like an editor would.
    const lineText = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
    const result = grammar.tokenizeLine(lineText, stack, LINE_TIME_LIMIT_MS);
    lines.push({ depthBefore: stack.depth, stoppedEarly: result.stoppedEarly });
    for (const token of result.tokens) {
      const end = Math.min(token.endIndex, lineText.length);
      if (end <= token.startIndex) continue;
      tokens.push({
        line,
        start: token.startIndex,
        end,
        text: lineText.slice(token.startIndex, end),
        scopes: token.scopes,
      });
    }
    stack = result.ruleStack;
  });
  return { tokens, lines, finalDepth: stack.depth };
};

/** The real engine with telos.tmLanguage.json. */
export const layer: Layer.Layer<TextMate, GrammarLoadFailed> = Layer.effect(
  TextMate,
  Effect.gen(function* () {
    const grammar = yield* load();
    return TextMate.of({
      tokenize: (text) => Effect.sync(() => tokenizeWith(grammar, text)),
    });
  }),
);

/** The innermost scope that is not the root, or the root. */
export const innermost = (token: Token): string => token.scopes.at(-1) ?? SCOPE;

/** Render tokens as `line:col  text  scope scope...` rows, for debugging and snapshots. */
export const render = (tokenized: Tokenized): string =>
  tokenized.tokens
    .filter((t) => t.text.trim() !== "")
    .map(
      (t) =>
        `${t.line + 1}:${t.start + 1}\t${JSON.stringify(t.text)}\t${t.scopes
          .filter((s) => s !== SCOPE)
          .join(" ")}`,
    )
    .join("\n");
