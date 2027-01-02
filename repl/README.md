# Telos browser REPL

Run Telos in your browser. A web worker checks your code and
[compiles it to JavaScript](../docs/compiled-js.md#in-a-browser) with the compiler from
`blood/`, which is WebAssembly (`artifacts/telos-compiler.wasm`), and runs that. Your code
stays on your machine.

```sh
mise run repl            # also: mise run dev
# Telos: http://127.0.0.1:4173/  (REPL at /repl/; PORT=5000 mise run repl to change)
```

`mise run repl` installs the dependencies, builds the whole site (landing page, tour
and REPL) into `dist/` (git-ignored) and serves it on **127.0.0.1 only**. To bundle the
REPL alone, use `mise run repl:build` (also part of `mise run check`).

## Using it

- Type Telos or pick a starter on the left. Edit it as you like, then press
  **Ctrl/⌘+Enter** or click Run. In a multi-step example, the next step
  loads automatically after a successful run.
- **Expressions** (`1 + 2`, `square(4)`, `let x = 1` then `x + 1` over several
  lines) print their value.
- **Definitions** (`fn`, `effect`, `impl`, `error`, `type`, `import`, and `let` with a
  constant, such as `let limit = 5`) are kept for later inputs. Redefining a name replaces it. A definition that does not load is
  rejected and the session is unchanged. Click a name under *Session
  definitions* to load its source back into the editor.
- An expression that performs an **effect nobody handles** pauses and asks you
  for the answer, written like a literal: `true`, `42`, `"text"`, `()`,
  `(1, "a")`, `Ok(1)`, `Err(..)`. This is the host side of the embedding API.
- **Stop** (or Esc) kills the worker; a **timeout** (2–60 s, default 5 s) does the
  same. The session's definitions survive; the interpreter restarts.
  **Reset session** forgets the definitions too.
- Alt+↑/↓ recalls earlier inputs; Tab indents; Enter keeps the indentation.
- Errors look as they do [on a terminal](../docs/cli.md#errors): the source, with every
  place that has to do with it, by its line and column inside your input. A place inside an
  earlier definition has that definition's name.

## How a session works (and its limits)

The compiler takes whole programs: declarations only, no top-level
statements, no top-level state. The REPL builds a session on top of that without
changing the language:

- The session is a list of definition sources. **Every input re-loads the whole
  program** (all definitions, plus your expression wrapped as the body of a
  hidden function), compiles what the expression uses and runs it from scratch. Cost
  grows with the session size. Only a plain call, such as `main()`, runs the program that the
  last definition loaded.
- So **only definitions persist.** A `let` persists when its value is what a
  [top-level `let`](../spec/11b-modules.md) can hold. One with something to work out,
  such as `let x = f()`, lives inside its input. Handler state (`mut`) lives inside one evaluation too;
  `CountingFrom(10)` starts at 10 every time. There is no `it`/`_` for the previous result.
- `import` takes the standard library, and `import actor` takes [lib/actor](../lib/actor/README.md), whose source the
  build puts in the worker (`libraries.ts`). There are no other files to import.
- An input is either all definitions or an expression, not both. The first
  token decides (`effect`, `error`, `impl`, `type`, `import`, `pub` or `fn NAME`
  means definitions). An input of nothing but `let`s means definitions too. The runtime's `outline` splits a definitions input into its
  declarations, so redefining one name keeps the others.
- Every program is checked before it runs (the Telos checker): an unknown name or
  a type error is a `check error` with its position, and nothing runs.
- A definition changes the whole program, so one that breaks another (for
  example redefining an effect that an `impl` uses) is rejected as a whole.
- Errors are the runtime's and checker's. The compiler draws them twice, 76 and 40 columns
  wide, and the page shows the one that fits (`drawing.ts`, `DrawingOut.ts`). Screen readers get
  the message, the places and the help in words instead.
- Host answers are literals: numbers, text (quoted, or plain for a String), `true`, `()`,
  ranges, lists, records, tuples, constructors and errors. The runtime checks an answer
  against the operation's declared answer type; a refused answer leaves the same request open.
- Timeouts and Stop restart the worker, so a long-running program loses its work;
  nothing is resumable. Runaway recursion ends in a "Recursion too deep" error
  (100 000 frames per input) rather than a hang.
- Transcript and session live in the page only; reload starts fresh.

## Safety

Nothing uses `eval` or `new Function`. Input is passed to the Telos compiler in
the worker, and the JavaScript that it writes is imported there from a blob; the server serves only fixed static files and never receives input.
Output is inserted with `textContent` (no `innerHTML`), and the page and server
send a Content-Security-Policy that allows only same-origin scripts and workers
and no network connections. Only `worker.js` gets more: `connect-src 'self'` to
fetch `telos-compiler.<sha>.wasm` beside it, `'wasm-unsafe-eval'` to compile it, and `blob:`
scripts for what it writes (never `'unsafe-eval'`). The worker checks the module's SHA-256 against the one it was
built with before compiling it.

A UI lesson of the tour shows what its program draws in a frame, `/tour/live/`, which only pages of the
site may frame. The program runs in a worker of its own, `/tour/live/worker.js`, with the same policy as the
REPL's. The frame draws only the tags and attributes that [lib/ui](../lib/ui/README.md#the-host-boundary)
allows. It ends a worker that hasn't paused for 5 seconds.
The deployed site sends the same policy (plus `frame-ancestors 'none'`,
`nosniff`, and a few isolation headers) from `repl/_headers`; see
[Deployment](#deployment).

## Deployment

The site is static: `dist/` served by Cloudflare Workers static assets, no
server code and no API. `alchemy.run.ts` declares one assets-only Worker whose
build command is `bun run build` (`site/build.ts`, the same build as `mise run build:site`)
with output `dist/`. The runner has Bun but no Blood.
`deploy/config.ts` reads the variables the [projects.just-be.dev](https://projects.just-be.dev)
runner sets:

| Variable       | Use                                                         |
| -------------- | ----------------------------------------------------------- |
| `PROJECT_NAME` | Stack and prod Worker name (default `telos`)                |
| `STAGE`        | `prod` for `main`; anything else is a branch preview        |
| `PROJECT_HOST` | Hostname prod claims (default `<project>.<zone>`)           |
| `PROJECT_ZONE` | Zone of that host (default `just-be.dev`)                   |
| `BASE_PATH`    | Set by the runner, ignored: asset URLs in the page are relative |

`prod` claims `PROJECT_HOST` as a custom domain plus a `<host>/*` route (the
route wins over a zone-wide wildcard route). Other stages deploy a Worker named
`<project>-<stage>` on workers.dev. The stack returns `{ url }`, which is how
the platform learns where each stage serves.

The runner does `bun install --frozen-lockfile` then
`bunx alchemy deploy --stage <STAGE>`. Check the config without deploying:

```sh
mise run build:site      # dist/, with _headers
mise run site:plan       # alchemy plan; needs a Cloudflare profile
mise run site:preview    # alchemy dev: local workerd on :1337, local state
```

`repl/_headers` becomes `dist/_headers`. Workers assets apply every matching
rule to a file; a dedicated worker enforces the CSP of its own script response,
so the `/repl/worker.js` rule detaches the page policy (`! Content-Security-Policy`)
and sets the worker's. `repl/headers.ts` applies the file the same way for
`serve.ts` and `test/headers.test.ts`.

### The Wasm module

GitHub Actions attaches `telos.wasm` and `telos-compiler.wasm`, each with a `.json`, to published
releases and refreshes the [wasm-main prerelease](https://github.com/just-be-dev/telos/releases/tag/wasm-main)
on pushes to main. There each build also keeps names of its own, `telos.<digest>.wasm`,
`telos-compiler.<digest>.wasm` and `.json`, after the digest of the sources it was built from. Pull requests build and
verify the files, and build the site with them the way a deploy does.

Projects has Bun but no Blood. `bun run build` reuses a verified local pair
or downloads the pair with this checkout's digest from wasm-main, so a commit that main
has moved past can still be deployed. It waits up to ten minutes for CI, which
publishes the pair once the JavaScript suites pass on it. If the source
digest, size or SHA-256 doesn't match, the build fails.
The site uses the compiler's, and ships it as `dist/repl/telos-compiler.<sha16>.wasm`.

For local edits use `mise run build:site` or `mise run repl`. Both build
from source. `mise run wasm:artifact` generates the ignored files separately
and `mise run wasm:check --rebuild` compares them with a fresh build.

## Layout

```
engine.ts    session logic over the compiler: classify input, re-load, compile, run,
             answers, error positions (no DOM; test/repl-engine.test.ts)
worker.ts    web worker: runs the engine, one step at a time
load.ts      what its start takes: fetches, verifies and compiles the module (the tour's live view too)
libraries.ts the libraries besides std/ that a session can import
headers.ts   _headers as Cloudflare applies it (for serve.ts and the tests)
protocol.ts  page <-> worker messages
model.ts     what the page holds, and what a step's outcome makes of it (test/repl-model.test.ts)
main.ts      mounts the page (Page.ts)
examples.ts  starter examples (every step is run by the tests)
build.ts     Bun.build into dist/repl, plus the checked Wasm module
_headers     security headers for the deployed site
serve.ts     loopback static server
bun.d.ts     the few Bun types used, so no @types/bun dependency
```

## Site and structure

`mise run build:site` (`site/build.ts`) renders the landing page (Effect UI, `site/Landing.ts`) to
`dist/index.html` and bundles the tour and the REPL, served at `/tour/` and `/repl/`. Projects deploys
`dist/` (see `alchemy.run.ts`); all three are plain static paths. `site/tour/ui.ts` has the UI lessons, and
`site/tour/live/` their live view, which the other lessons don't load.

The REPL page is an Effect UI component (`Page.ts`); the worker sits behind the `Interpreter` service
(`Interpreter.ts`: timeouts and crashes restart the worker, definitions kept). The editor is CodeMirror 6
(`Editor.ts`), mounted in a shadow root so its styles are adopted stylesheets and the CSP keeps
`style-src 'self'` (no `unsafe-inline`, no eval). Shortcuts: Ctrl/⌘+Enter run, Esc stop, Alt+↑/↓ history, Tab indent.
