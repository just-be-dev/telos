# Islands

A small site whose pages are HTML. Five parts of it can be used, and only those bring code to the browser.

```sh
bun install && bun scripts/ensure-wasm.ts            # once
bunx alchemy dev examples/islands/alchemy.run.ts     # on this machine, no account needed
open http://localhost:1337
```

Save a file, and the site changes with it.

| Page | Islands | Code, gzipped |
| --- | --- | --- |
| `/about` | none | none |
| `/` | the list of posts, with a box that filters it | 44 KB |
| `/search` | a box that finds posts by what's in them, which only the server knows | 58 KB |
| `/posts/rye` | a button that counts, a dialog, and the comments with their form | 56 KB |

| File | What |
| --- | --- |
| [app.telos](app.telos) | The pages |
| [islands/likes.telos](islands/likes.telos), [islands/choose.telos](islands/choose.telos) | State that is one value: `ui.local` |
| [islands/comments.telos](islands/comments.telos) | A form with rules: messages and an `update` |
| [islands/attempt.telos](islands/attempt.telos) | A dialog with a form in it: a select, radio buttons and a text area |
| [islands/search.telos](islands/search.telos) | A component that asks the server while somebody types, and stops asking for what they typed before: `ui.mount_with` |
| [finding.telos](finding.telos) | What it asks, as an effect that both sides import |
| [search_test.telos](search_test.telos) | Tries everything that a visitor and the server can do to the search |
| [worker.ts](worker.ts) | The Worker that answers with the pages, and what the islands ask |
| [build.ts](build.ts), [alchemy.run.ts](alchemy.run.ts) | Compile it all, and say what to deploy |

A click or a comment stays in the browser and is gone after a reload, since nothing is saved here.

[lib/ui](../../lib/ui/README.md#islands) has the guide.
