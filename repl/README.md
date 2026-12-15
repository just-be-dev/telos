# Telos browser REPL

A local REPL for playing with Telos in the browser. It runs the real TypeScript
interpreter from `src/` in a web worker; there is no server-side execution.

```sh
mise run repl            # or: bun run repl
# Telos REPL: http://127.0.0.1:4173/        (PORT=5000 mise run repl to change)
```

`bun install` is the only setup. The command bundles `repl/main.ts` and
`repl/worker.ts` into `dist/repl/` (git-ignored) and serves that directory on
**127.0.0.1 only**. `mise run repl:build` just builds (it is part of `mise run check`).

## Using it

- Type Telos and press **Ctrl/⌘+Enter** (or Run). Pick a starter on the left;
  multi-step examples load their next step after each successful run. Everything
  in the editor can be edited before you run it.
- **Expressions** (`1 + 2`, `square(4)`, `let x = 1` then `x + 1` over several
  lines) print their value.
- **Definitions** (`fn`, `effect`, `impl`, `error`, `machine`) are kept for later
  inputs. Redefining a name replaces it. A definition that does not load is
  rejected and the session is unchanged. Click a name under *Session
  definitions* to load its source back into the editor.
- An expression that performs an **effect nobody handles** pauses and asks you
  for the answer, written like a literal: `true`, `42`, `"text"`, `()`,
  `(1, "a")`, `Ok(1)`, `Err(..)`. This is the host side of the embedding API.
- **Stop** (or Esc) kills the worker; a **timeout** (2–60 s, default 5 s) does the
  same. The session's definitions survive; the interpreter restarts.
  **Reset session** forgets the definitions too.
- Alt+↑/↓ recalls earlier inputs; Tab indents; Enter keeps the indentation.
- Errors show kind, message, line/column inside your input, and the offending
  line. Errors inside an earlier definition name it.

## How a session works (and its limits)

The interpreter takes whole programs: declarations only, no top-level
statements, no top-level state. The REPL builds a session on top of that without
changing the language:

- The session is a list of definition sources. **Every input re-loads the whole
  program** (all definitions, plus your expression wrapped as the body of a
  hidden function) and runs it from scratch. Cost grows with the session size.
- So **only definitions persist.** There is no top-level `let`: a binding lives
  inside one input. Handler and machine state (`mut`, machine states) live inside
  one evaluation too; `counting_from(10)` starts at 10 every time. There is no
  `it`/`_` for the previous result.
- An input is either all definitions or an expression, not both. The first
  token decides (`effect`, `error`, `impl`, `machine` or `fn NAME` means
  definitions).
- A definition changes the whole program, so one that breaks another (for
  example redefining an effect that an `impl` uses) is rejected as a whole.
- Everything the prototype does not implement (see the main README, "Not
  implemented") is not implemented here, and errors are the interpreter's.
- Host answers are limited to Int, String, Bool, Unit, tuples, `Ok`, `Err`.
  Answers to effects are checked against declared types only as far as the
  interpreter checks them.
- Timeouts and Stop restart the worker, so a long-running program loses its work;
  nothing is resumable. Runaway recursion ends in a "Stack overflow" error
  rather than a hang.
- Transcript and session live in the page only; reload starts fresh.

## Safety

The interpreter never uses `eval` or `new Function`. Input is passed to the
Telos lexer/parser in the worker; the server serves only fixed static files
and never receives input. Output is inserted with `textContent` (no
`innerHTML`), and the page and server send a Content-Security-Policy that
allows only same-origin scripts and workers and no network connections.
The deployed site sends the same policy (plus `frame-ancestors 'none'`,
`nosniff`, and a few isolation headers) from `repl/_headers`; see
[Deployment](#deployment).

## Deployment

The site is static: `dist/repl` served by Cloudflare Workers static assets, no
server code and no API. `alchemy.run.ts` declares one assets-only Worker whose
build command is `bun run build` (`bun repl/build.ts`) with output `dist/repl`.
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

```
mise run build                                   # dist/repl, with _headers
bunx alchemy plan --stage check --no-input       # needs a Cloudflare profile
bunx alchemy dev --stage check --no-input        # local workerd on :1337, local state
```

`repl/_headers` becomes `dist/repl/_headers`. Workers assets apply it to every
file, including `worker.js`; a dedicated worker enforces the CSP of its own
script response, so the worker gets the same lock-down as the page.

## Layout

```
engine.ts    session logic: classify input, re-load, run, answers, error positions
             (no DOM; unit-tested in test/repl-engine.test.ts)
worker.ts    web worker around the engine
protocol.ts  page <-> worker messages
main.ts      the page: editor, transcript, Stop/timeout, examples
examples.ts  starter examples (every step is run by the tests)
build.ts     Bun.build into dist/repl (also copies _headers)
_headers     security headers for the deployed site
serve.ts     loopback static server
bun.d.ts     the few Bun types used, so no @types/bun dependency
```

## Site and structure

`bun run build` (`site/build.ts`) renders the landing page (Effect UI, `site/Landing.ts`, no script) to
`dist/index.html` and bundles the REPL into `dist/repl/`, served at `/repl/`. `bun run repl` builds and
serves both on loopback. Projects deploys `dist/` (see `alchemy.run.ts`); `/repl/` and `/` are plain static paths.

The REPL page is an Effect UI component (`Page.ts`); the worker sits behind the `Interpreter` service
(`Interpreter.ts`: timeouts and crashes restart the worker, definitions kept). The editor is CodeMirror 6
(`Editor.ts`), mounted in a shadow root so its styles are adopted stylesheets and the CSP keeps
`style-src 'self'` (no `unsafe-inline`, no eval). Shortcuts: Ctrl/⌘+Enter run, Esc stop, Alt+↑/↓ history, Tab indent.
Screenshots: `docs/screenshots/`.
