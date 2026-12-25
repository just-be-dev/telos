// The CodeMirror 6 editor, mounted on an Effect UI element.
//
// CSP: CodeMirror injects its styles with style-mod. On a document that means
// <style> tags, which `style-src 'self'` blocks. On a shadow root style-mod
// adopts constructable stylesheets instead, which the policy allows, so the
// editor lives in a shadow root and the policy stays as strict as it was.
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import {
  HighlightStyle,
  StreamLanguage,
  type StreamParser,
  type StringStream,
  indentService,
  indentUnit,
  syntaxHighlighting,
} from "@codemirror/language";
import { EditorState, Prec, Transaction } from "@codemirror/state";
import { EditorView, drawSelection, keymap, lineNumbers } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { Component, Mount } from "@effect/ui";
import { Effect, Queue, Schema, Stream } from "effect";

/** What the editor tells the page. Plain data, mapped to messages by the page. */
export type EditorEvent =
  | { readonly _tag: "Changed"; readonly text: string }
  | { readonly _tag: "Run" }
  | { readonly _tag: "Stop" }
  | { readonly _tag: "History"; readonly delta: -1 | 1 };

const KEYWORDS = new Set([
  "import",
  "effect",
  "machine",
  "actor",
  "initial",
  "state",
  "error",
  "type",
  "impl",
  "for",
  "in",
  "while",
  "loop",
  "return",
  "break",
  "continue",
  "fn",
  "let",
  "mut",
  "requires",
  "as",
  "match",
  "given",
]);
const ATOMS = new Set(["true", "false"]);

/** The start of an import, up to the text that names the module (spec §11.5). */
const IMPORT = /^\s*(?:pub\s+)?import[ \t]+$/;
/** That text: up to white space or a brace, without the dot that older programs have before the brace. */
const MODULE = /^(?!\/\/)[^\s{"](?:[^\s{]*?(?=\.\{)|[^\s{]*)/;

/** A small tokenizer for Telos: comments, strings, numbers, keywords, names. */
export const telosTokenizer: StreamParser<null> = {
  name: "telos",
  startState: () => null,
  token(stream: StringStream): string | null {
    if (stream.eatSpace()) return null;
    if (IMPORT.test(stream.string.slice(0, stream.pos)) && stream.match(MODULE)) {
      return "variableName";
    }
    if (stream.match("//")) {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match('"')) {
      while (!stream.eol()) {
        const ch = stream.next();
        if (ch === "\\") stream.next();
        else if (ch === '"') break;
      }
      return "string";
    }
    if (stream.match(/^\d+/)) return "number";
    if (stream.match(/^[A-Za-z_][A-Za-z0-9_]*/)) {
      const word = stream.current();
      if (KEYWORDS.has(word)) return "keyword";
      if (ATOMS.has(word)) return "atom";
      return /^[A-Z]/.test(word) ? "typeName" : "variableName";
    }
    if (stream.match(/^(\|>|<\||<-|->|=>|==|!=|<=|>=|&&|\|\||\.\.)/)) return "operator";
    stream.next();
    return null;
  },
  languageData: { commentTokens: { line: "//" } },
};

export const telos = StreamLanguage.define(telosTokenizer);

const highlight = HighlightStyle.define([
  { tag: tags.keyword, color: "var(--cm-keyword)", fontWeight: "700" },
  { tag: tags.string, color: "var(--cm-string)" },
  { tag: tags.number, color: "var(--cm-number)" },
  { tag: tags.atom, color: "var(--cm-number)" },
  { tag: tags.comment, color: "var(--cm-comment)", fontStyle: "italic" },
  { tag: tags.typeName, color: "var(--cm-type)" },
  { tag: tags.operator, color: "var(--cm-operator)" },
]);

const theme = EditorView.theme({
  "&": { color: "var(--fg)", backgroundColor: "transparent", fontSize: "var(--editor-size, 1rem)" },
  ".cm-scroller": {
    fontFamily: "var(--mono)",
    lineHeight: "1.5",
    maxHeight: "var(--editor-height, 22rem)",
  },
  ".cm-content": { caretColor: "var(--fg)", padding: "0.5rem 0" },
  ".cm-line": { padding: "0 0.5ch" },
  "&.cm-focused": { outline: "2px solid var(--accent)", outlineOffset: "2px" },
  ".cm-cursor": { borderLeftColor: "var(--fg)", borderLeftWidth: "2px" },
  ".cm-selectionBackground": { backgroundColor: "var(--selection) !important" },
});

/** Keep the previous line's indent, and add one level after an opening `{`, `(` or `[`. */
const indentFromPrevious = indentService.of((context, pos) => {
  const line = context.state.doc.lineAt(pos);
  if (line.number === 1) return null;
  const previous = context.state.doc.line(line.number - 1).text;
  const lead = /^ */.exec(previous)?.[0].length ?? 0;
  return /[{([]\s*$/.test(previous) ? lead + 4 : lead;
});

const create = (
  host: HTMLElement,
  initial: string,
  emit: (event: EditorEvent) => void,
): EditorView => {
  const tour = host.hasAttribute("data-tour");
  const shadow = host.shadowRoot ?? host.attachShadow({ mode: "open" });
  const send = (event: EditorEvent) => () => {
    emit(event);
    return true;
  };
  return new EditorView({
    root: shadow,
    parent: shadow,
    state: EditorState.create({
      doc: initial,
      extensions: [
        Prec.highest(
          keymap.of([
            { key: "Ctrl-Enter", run: send({ _tag: "Run" }) },
            { key: "Meta-Enter", run: send({ _tag: "Run" }) },
            { key: "Escape", run: send({ _tag: "Stop" }) },
            { key: "Alt-ArrowUp", run: send({ _tag: "History", delta: -1 }) },
            { key: "Alt-ArrowDown", run: send({ _tag: "History", delta: 1 }) },
          ]),
        ),
        // Keep Tab available for moving between the tour's editor and answer controls.
        tour
          ? [
              lineNumbers(),
              history(),
              keymap.of(historyKeymap),
              EditorView.theme({
                ".cm-gutters": { background: "transparent", color: "var(--dim)", border: "none" },
                ".cm-lineNumbers .cm-gutterElement": { padding: "0 1ch 0 0" },
              }),
            ]
          : keymap.of([indentWithTab]),
        keymap.of(defaultKeymap),
        indentUnit.of("    "),
        indentFromPrevious,
        drawSelection(),
        EditorView.lineWrapping,
        telos,
        syntaxHighlighting(highlight),
        theme,
        EditorView.contentAttributes.of({
          "aria-label": "Telos input",
          "aria-multiline": "true",
          spellcheck: "false",
          autocapitalize: "off",
          autocorrect: "off",
        }),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) emit({ _tag: "Changed", text: update.state.doc.toString() });
        }),
      ],
    }),
  });
};

/**
 * Attaches the editor to the element. `rev` changes when the page sets the
 * text (an example, history, a reloaded definition); typing never touches it.
 * `focus` changes when the page wants the caret back.
 */
export const AttachEditor = Mount.makeStream(
  "AttachEditor",
  { args: { text: Schema.String, rev: Schema.Finite, focus: Schema.Finite } },
  (node: HTMLElement, _args, changes) =>
    Stream.callback<EditorEvent>(
      Effect.fnUntraced(function* (queue) {
        let rev = -1;
        let focus = node.hasAttribute("data-tour") ? 0 : -1;
        const view = yield* Effect.acquireRelease(
          Effect.sync(() =>
            create(node, "", (event) => {
              Queue.offerUnsafe(queue, event);
            }),
          ),
          (view) => Effect.sync(() => view.destroy()),
        );
        yield* Stream.runForEach(changes, (args) =>
          Effect.sync(() => {
            if (args.rev !== rev) {
              rev = args.rev;
              view.dispatch({
                changes: { from: 0, to: view.state.doc.length, insert: args.text },
                selection: { anchor: args.text.length },
                annotations: Transaction.addToHistory.of(false),
              });
            }
            if (args.focus !== focus) {
              focus = args.focus;
              view.focus();
            }
          }),
        ).pipe(Effect.forkScoped);
      }),
    ),
);

/** Keeps the transcript scrolled to its end whenever `tick` changes. */
export const FollowEnd = Mount.make(
  "FollowEnd",
  { args: { tick: Schema.Finite } },
  (node: HTMLElement, _args, changes) =>
    Stream.runForEach(changes, () =>
      Effect.sync(() => {
        node.scrollTop = node.scrollHeight;
      }),
    ).pipe(Effect.as(Component.noop)),
);
