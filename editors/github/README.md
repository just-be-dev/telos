# Telos for GitHub (local browser extension)

Colours Telos on github.com, with the TextMate grammar in
[`../../syntaxes/telos.tmLanguage.json`](../../syntaxes/telos.tmLanguage.json) and
GitHub's own syntax colours:

- `.telos` files in the code view;
- `.telos` files in diffs: pull request files (unified and split) and commits (GitHub's
  newer React diff view); compare views use the pull request markup but were not checked;
- ```` ```telos ```` fences in rendered Markdown: READMEs and `.md` files (issue and pull
  request comments use the same markup, but were not checked).

It is an unpacked Manifest V3 extension for Chromium browsers (Chrome, Edge, Brave,
Arc; version 105 or later). Nothing is published.

## Install

```sh
mise run editor:github        # builds editors/github/dist
```

Then open `chrome://extensions`, turn on **Developer mode**, choose **Load unpacked** and
select `editors/github/dist`. After pulling changes, rebuild and press the reload button
on the extension's card.

To hand the extension to someone else, `mise run editor:github:package` runs the checks and
zips the tested build to `editors/github/telos-for-github.zip` (`manifest.json` at the
archive root). Unzip it into a folder and load that folder the same way; Chromium does
not install a `.zip` directly.

## What it may do

The manifest asks for no permissions. It has one content script (`content.js` and
`content.css`) that runs on `https://github.com/*` and nowhere else. The script makes no
network requests, stores nothing, sends no messages and collects nothing; the grammar is
bundled into it. It does not need, and does not get, access to private repositories
beyond what the page you are already viewing shows.

## How it works

- **Engine** ([`src/textmate.ts`](src/textmate.ts)): a small TextMate tokenizer on the
  browser's `RegExp` (vscode-textmate and Oniguruma would add about 500 KB of Wasm). It
  implements what the Telos grammar uses (`match`, `begin`/`end`, captures with nested
  patterns, `include` of `$self` and repository rules, back-references in `end`) and
  refuses grammars that need more. `test/engine.test.ts` checks it against
  vscode-textmate on Oniguruma, scope for scope, on every Telos sample in the repository
  (about 19 000 lines).
- **Where the Telos is** ([`src/github.ts`](src/github.ts)): reads GitHub's markup. A file
  is tokenized from its full text (the code view keeps it in a hidden textarea), so a
  string or comment that opens above the visible lines is right even when GitHub renders
  only part of a long file. A diff is two streams, old (deletions and context) and new
  (additions and context), each starting over at every hunk, since a hunk starts
  mid-file.
- **Colour** ([`src/highlight.ts`](src/highlight.ts), [`src/content.css`](src/content.css)):
  the [CSS Custom Highlight API](https://developer.mozilla.org/en-US/docs/Web/API/CSS_Custom_Highlight_API).
  Each token is a range over GitHub's own text nodes, painted with `::highlight()` and
  GitHub's `--color-prettylights-syntax-*` variables. The page's DOM is not changed at all,
  so links, line anchors, word-level diff marks, selection, copy, find-in-page, whitespace
  and GitHub's React state behave as without the extension, and the colours follow
  GitHub's theme (light and dark checked).
- **Keeping up** ([`src/content.ts`](src/content.ts)): a `MutationObserver` (plus Turbo's
  `turbo:load` and `popstate`) feeds an Effect stream, debounced by 120 ms, that re-runs a
  pass. A pass works in 8 ms slices and gives the page back between them; tokenized streams
  are cached by text, and elements whose text and colours did not change are skipped.
  Lines over 5 000 characters, streams over 50 000 lines and lines that take more than
  5 000 match attempts are left (partly) uncoloured.

## Checks

```sh
mise run editor:github:check  # typecheck, engine tests, extension in Chromium on fixtures
mise run editor:github:live   # the browser checks on live github.com pages (network)
```

The browser checks load `dist/` into Playwright's Chromium with a throwaway profile and
serve [`test/fixtures`](test/fixtures) (GitHub markup captured from just-be-dev/telos by
`npm run fixtures`) at their github.com URLs. They read back what is painted from
`CSS.highlights` and require, per line, exactly the engine's colours for that line's stream;
that unified, split and React diffs colour the same line the same way; that the DOM and
the copied text are byte-for-byte what they are without the extension; that comments added,
edited and removed after load are followed; and that a 20 000-line file causes no task
over 50 ms. Screenshots in light and dark go to `test-results/`.

## Limits

- Built and checked for Chromium only; not tried in Firefox, and Safari would need an
  Xcode wrapper.
- `::highlight()` can only set colours: no bold or italics (GitHub uses neither for code).
- Diffs are coloured per hunk, from the hunk's first line; a hunk that starts inside a
  multi-line string is coloured from the wrong state until the string ends. Expanded context is coloured as it appears.
- A file's code view is recognised by its URL (`/blob/…/*.telos`); blame views, gists, and
  code search results are not coloured.
- If GitHub changes its markup, the selectors in `src/github.ts` need updating; refresh the
  fixtures with `npm run fixtures` and rerun the checks.
