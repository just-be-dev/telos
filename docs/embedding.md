# Embedding Telos

Telos runs in JavaScript, in Node, Bun, a browser or a worker, as a WebAssembly module.
The `telos` command runs programs natively ([its guide](cli.md)). Runs that outlast a process
keep a journal, in JavaScript ([durable runs](compiled-js.md#durable-runs)) or natively
([its README](../blood/journal/README.md)).

A host written in Blood runs programs through the package in `blood/`, with bindings from
[`telos bind --target blood`](telos-bind.md#blood). One that keeps many things in columns, like a game's engine, can run a function on all of
them [at once](columns.md).

## JavaScript and WebAssembly

The package `telos-js` runs the Telos runtime as a WebAssembly module
(`blood/wasm`, run `mise run build:wasm` before using Node directly). The module imports
nothing: no WASI, no wasm-bindgen. Requests and responses are JSON in linear memory
(see the [Wasm protocol](wasm-protocol.md)). It uses
WebAssembly SIMD, so a browser has to be Chrome 91, Firefox 89, Safari 16.4 or newer.

| Import                                | What                                                                                                                                                 |
| ------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `telos-js`                            | Promise API: `load`, `Program` (`call`, `start`, `run`, `signature`), values, `initTelos`                                                            |
| `telos-js/effect`                     | Effect API: `layerDefault` / `layer(bytes)`, scoped `load`, `call`, `run`, `runWith`                                                                 |
| `telos-js/agent`                      | Host of [`lib/agent`](../lib/agent/README.md): `agentModules` for a loader, `modelHost(generate)`                                                    |
| `telos-js/check`                      | Checker with the Effect API: `check`, `requireVerified`, `loadChecked`; also the `telos-check` bin                                                   |
| `telos-js/remote`                     | Host of `std/remote`: `fetchWire(url)` for the caller, `wireHandler(serve)` for the server                                                           |
| `telos-js/compiled`                   | `compiled(module)`: what `telos compile --js` wrote, as the same `Program`                                                                           |
| `telos-js/ui`, `telos-js/ui/build`    | Host of [`lib/ui`](../lib/ui/README.md) on a server: `pages(manifest)` draws a page as HTML, `buildIslands(folder, options)` compiles its islands    |
| `telos-js/journal`                    | Durable runs: `durable(module)`, `DurableRun`, stores; `telos-js/journal/node` has `FolderStore`                                                     |
| `telos-js/worker`                     | Host of [`lib/worker`](../lib/worker/README.md), a Cloudflare Worker: `worker(module, effects)`; `telos-js/worker/build` compiles the program for it |
| `telos-js/wasm`, `telos-js/wasm/node` | The adapter alone (`TelosWasm.instantiate(bytes)`) and Node helpers                                                                                  |

`telos compile --js` writes a program as plain JavaScript instead, with no WebAssembly. See
[Compiling to JavaScript](compiled-js.md), which also has how to do that in a browser.

To run artifacts from `telos compile` without the compiler, use the runtime-only
module, which is less than half the size (`mise run build:wasm:runtime`,
`loadTelosRuntimeWasm()`, then `loadArtifact(bytes)`).
See [Checked artifacts](artifacts.md#running-in-javascript-the-runtime-only-wasm-module).

Promise API (the host answers `Approval.Wait`; `examples/run.js` is a longer version):

```js
import { readFileSync } from "node:fs";
import { load, formatValue } from "telos-js";

const program = load(readFileSync("examples/approval.telos", "utf8"));
formatValue(program.call("main")); // "((10, 11), (12, 13))"

let s = program.start("ticket_review", ["ship it"], { capabilities: ["Approval"] });
// s.status === "suspended"; s.request is { effect: "Approval", op: "Wait", args: ["ship it"] }
s = s.resume(true); // one-shot: a second resume() or cancel() throws
formatValue(s.value); // "((100, 101), true)"

await program.run("ticket_review", ["ship it"], {
  Approval: { Wait: async (text) => true },
});
```

Effect API, with the checker (`examples/run-effect.ts` is the longer one):

```ts
import * as Effect from "effect/Effect";
import * as Telos from "telos-js/effect";
import * as Check from "telos-js/check";

const program = Effect.gen(function* () {
  const p = yield* Telos.load(source); // scoped: the program is freed when the Scope closes
  const main = yield* Telos.call(p, "main");
  const answer = yield* Telos.run(p, "ticket_review", ["ship it"], {
    Approval: { Wait: (text) => Effect.succeed(true) }, // any Effect<unknown, E, R>
  });
  const report = yield* Check.check(source); // status: "verified" | "incomplete" | "rejected"
  return { main, answer, status: report.status };
}).pipe(Effect.scoped, Effect.provide(Telos.layerDefault), Effect.provide(Check.layerDefault));
```

Failures are `Schema.TaggedError`s (`TelosSyntaxError`, `TelosRuntimeError`,
`TelosHostError`; the checker adds `TelosTypeError`): recover with `Effect.catchTag`.
Effect is used only at the host boundary; Telos effects are interpreted by the Telos
runtime, not mapped onto Effect services.

**Generic effects.** A request of `Store<Int>` has `types: ["Int"]` beside its `effect`, `op` and
`args`, and its answer has to be an `Int`. So a host that drives a run itself can tell `Store<Int>`
from `Store<String>` when an entry needs both. The table of functions that `run` takes has one
function for the two, which isn't told: use `start`, `open`, `runWith` or the
[TypeScript bindings](telos-bind.md) there. Effects without type parameters have no `types`.

**Tasks.** After a fork (§9), the host can receive several requests at once.
Each request includes its task's path (`"0"`, `"0.1"`, ...). Both versions of
`run` start handling requests as they arrive, without waiting for earlier
answers. The Effect API gives each handler its own fiber. If the runtime
withdraws a request, Effect interrupts that fiber. This can happen when a
sibling fails and cancels the task, or when another branch of a `Wait` wins.
A handler that a `bracket` acquires with is left to finish, whatever cancels the run,
and its answer is released
([§9.7](../spec/09-concurrency.md#97-acquiring-and-releasing)).

Answers that arrive together count as one scheduler check. If two alternatives
of a `Wait` tie, the first in list order wins.

For more control, use `program.open(...)`. The execution exposes
`outstanding()`, `complete(token, answer)` (returns the requests it withdrew),
`completeTogether(answers)` and `drive(answer)`. With `start`/`resume` you can
only answer the first outstanding request, one at a time. This protocol is
provisional (see "Tasks" in the [Wasm protocol](wasm-protocol.md)).

**Tracing.** A host can trace every operation and forked task of a run, those the program
handles itself included, with nothing added to the program: `program.traceWith(tracer)`, or
in Effect whatever tracer the app has. See [Tracing a run](tracing.md).

**Loading the module.** On Node and Bun the default entries read
`$TELOS_WASM`, else `target/wasm/telos.wasm` (from `mise run build:wasm`), else the
release asset `artifacts/telos.wasm`. A browser has no default module; give it once:

```js
import { initTelos, load } from "telos-js";

await initTelos(fetch(wasmUrl)); // bytes, a WebAssembly.Module or a Response
const program = load(source); // before initTelos: throws TelosWasmNotInitialized
```

`mise run wasm:check` verifies that `artifacts/telos.wasm` matches its manifest and
the Blood sources; after changing any of them, run `mise run wasm:artifact` to
refresh the ignored local files.

`telos-js/check` also installs a `telos-check` command: `telos-check
[--types] [--allow-incomplete] FILE.telos...` (exit 0 verified, 1
rejected, 2 incomplete, 64 usage). It finds the imports of a file as
[`telos check` does](module-loading.md#the-cli-host). In this repository, run it as
`mise run telos-check ...`.

## Step budgets and frame limits

A program gives the same results whatever its budget is. Don't rely on step counts as exact
numbers:

- **A step is an implementation-defined unit.** The runtime counts calls and backward
  jumps. The count is deterministic for a given program and runtime build, and it is the same
  natively and in Wasm, but it can change between releases. Use `step(budget)` to bound how
  long one call runs before control returns to you, not as a portable meter of work.
- **Pausing is invisible to the program.** Running out of budget returns
  `{status: "paused"}`. Stepping again continues exactly where it stopped. It is not a task
  switch, and a budget is never overspent.
- **`limits.maxFrames` bounds the stack, not the recursion depth.** A non-tail call takes one
  frame, and a tail call none. Exceeding the limit ends the run with a frame-limit defect.
  To bound memory, set `limits.maxBytes` ([below](#a-memory-limit)).

Whether a step should become a specified, portable unit is an open question
in the spec ([§13](../spec/13-decisions-and-references.md), open
decision 12, "logical metering").

## A memory limit

`limits.maxBytes` says how much memory a run may use, for programs you didn't write. There is no limit
unless you set one.

```js
const execution = program.open("main", [question], {
  capabilities: ["Tools"],
  limits: { maxBytes: 64 * 1024 * 1024 },
});
try {
  const end = await execution.drive(({ op, args }) => callTool(op, args));
  // end.status === "done"; end.value
} catch (error) {
  if (error instanceof TelosWasmError && error.failure === "limit") {
    // It needed more than 64 MiB. The program and the module are as good as before.
  }
}
```

**A run that needs more just ends.** Nothing in the program can catch it, and nothing of the program runs
after it, no cleanup either: a release that ran would need memory too, and a program could use one to go on.
So what a `bracket` had open is yours to close, and requests you haven't answered are gone, as with a run you
`abandon`. Other runs of the module aren't touched, and each run has its own limit.

**It's not an error of the program.** The outcome says so: `failure` is `"limit"` and `code` is
`memory-limit`, where a defect has `"failed"`. In Blood it's `embed.CallError.Limit`, from
`embed.Limits { max_bytes: .. }`, and for a script with bindings `Program.limit_memory`. A
[durable run](compiled-js.md#durable-runs) that reaches the limit keeps its journal as it was, and goes on
when you recover it with a higher limit.

**What counts** is what the run has in use: its lists, records, closures, texts and big integers, its stack, its
tasks and what they wait for. So do the arguments and answers you give it, before they're taken in, and what
you get from it, as large as it is in your hands: a value that holds another one twice comes out with two of
it. The program itself doesn't count. Garbage never ends a run, since a collection always comes first, and
room is asked for before anything large is made. In a run with a limit, an error message shows at most 4,096
bytes of a value.

**The process takes more than that.** The collector copies what's in use, so for a moment there are two of
it, and garbage may add an eighth of the limit, or 64 KiB if that's more. Plan for up to three times the
limit, plus what the module and the program need. The memory of a WebAssembly module never shrinks, but the
next run uses it again.

**Where exactly it ends can vary**, as with steps. The interpreter ends a run at the same place natively and in
WebAssembly, but machine code, which only the native runtime makes, can hold on to a little more or less. Another
release can count differently, too. Don't make it part of what a program means.

**It's no limit on time.** A run can stay small and never end, and one multiplication of two huge integers takes long.
Step with a budget, and stop when you've waited long enough.

A program [compiled to JavaScript](compiled-js.md) has no such limit, since its values are JavaScript's own. It
refuses `maxBytes` rather than run without it.
