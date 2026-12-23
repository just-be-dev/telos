# Embedding Telos

## Rust embedding API

The CLI and WebAssembly module use the same [Rust API](../crates/telos).
`load` parses and checks the source before loading it into the runtime.
Use `Program::call` if the entry has no requirements. Otherwise, use
`Program::start` to get an `Execution`. Your host can step it, answer a
request with `resume` and a one-shot token, or cancel it.

```rust
use telos::{HostValue, load};
use telos_core::Source;

let source = Source::new("example.telos", "fn add(a: Int, b: Int) -> Int { a + b }").unwrap();
let program = load(&source).unwrap();
let sum = program.call("add", &[HostValue::int(40), HostValue::int(2)]).unwrap();
assert_eq!(sum, HostValue::int(42));
```

If the checker rejects the program,
`load` returns `LoadError::Rejected`. If it can't verify the program, you get
`LoadError::Incomplete`. Neither case starts execution.

### Without the compiler: checked artifacts

`telos compile app.telos` (or `telos::compile` in Rust) writes the checked program
as a versioned artifact. A host that links only `telos-embed` loads it and runs it
with the same API, without the parser or the checker:

```rust
use telos_embed::{HostValue, Program};

let program = Program::load(&std::fs::read("app.telosc")?)?;
let sum = program.call("add", &[HostValue::int(40), HostValue::int(2)])?;
```

Artifacts are trusted input: load only artifacts you compiled or authenticated.
The format version must match the runtime's. See [artifacts.md](artifacts.md)
for the format, versioning, trust model and limits.

### Step budgets and frame limits depend on the engine

The runtime has two engines. A fast path runs the functions it could compile at
load as register bytecode. The reference tree walker runs everything else and
is the fallback. `Program::reference()` runs on the tree walker alone, and
`Program::fast_coverage()` reports how many functions compiled. Both engines
give the same results, requests, defects (code, message, span), cancellation
and task order. **Step counts and frame use differ**, so do not rely on them as
exact numbers:

- **A step is an implementation-defined unit.** On the fast path one bytecode
  instruction is one step. On the tree walker one machine transition is one
  step. The same program can take several times fewer steps on the fast path.
  The count is deterministic for a given program and runtime build, and it is
  the same natively and in Wasm, but it can change between releases. Use
  `step(budget)` to bound how long one call runs before control returns to
  you, not as a portable meter of work.
- **Pausing is invisible to the program.** Running out of budget returns
  `Paused` (Wasm: `{status: "paused"}`). Stepping again continues exactly where
  it stopped. It is not a task switch, and a budget is never overspent.
- **`Limits::max_frames` bounds the stack, not the recursion depth.** A
  non-tail call between compiled functions takes about one frame, and on the
  tree walker about two. So the same limit admits roughly twice the depth on
  the fast path. Under `max_frames: 1000`, a simple recursive function reaches
  depth 999 on the fast path and 498 on the tree walker. Exceeding the limit
  still ends the run with the same frame-limit defect. Choose the limit for
  the memory you allow, with headroom, not to cut programs off at an exact
  depth.

Whether a step should become a specified, portable unit is an open question
in the spec ([§13](../spec/13-decisions-and-references.md), open
decision 12, "logical metering").

For journals, replay and recovery, use the native `telos-journal` crate. See
[its README](../crates/telos-journal/README.md).

## JavaScript and WebAssembly

The package `telos-js` runs the Telos runtime as a WebAssembly module
(`blood/wasm`, run `mise run build:wasm` before using Node directly). The module imports
nothing: no WASI, no wasm-bindgen. Requests and responses are JSON in linear memory
(ABI in [`crates/telos-wasm/README.md`](../crates/telos-wasm/README.md)). It uses
WebAssembly SIMD, so a browser has to be Chrome 91, Firefox 89, Safari 16.4 or newer.

| Import                                | What                                                                                               |
| ------------------------------------- | -------------------------------------------------------------------------------------------------- |
| `telos-js`                            | Promise API: `load`, `Program` (`call`, `start`, `run`, `signature`), values, `initTelos`          |
| `telos-js/effect`                     | Effect API: `layerDefault` / `layer(bytes)`, scoped `load`, `call`, `run`, `runWith`               |
| `telos-js/check`                      | Checker with the Effect API: `check`, `requireVerified`, `loadChecked`; also the `telos-check` bin |
| `telos-js/remote`                     | Host of `std/remote`: `fetchWire(url)` for the caller, `wireHandler(serve)` for the server         |
| `telos-js/wasm`, `telos-js/wasm/node` | The adapter alone (`TelosWasm.instantiate(bytes)`) and Node helpers                                |

To run artifacts from `telos compile` without the compiler, use the runtime-only
module (`mise run build:wasm:runtime`, `loadTelosRuntimeWasm()`, then
`loadArtifact(bytes)`): about 280 KiB brotli against 750 KiB for the full module.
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
Effect is used only at the host boundary; Telos effects are interpreted by the Rust
runtime, not mapped onto Effect services.

**Tasks.** After a fork (§9), the host can receive several requests at once.
Each request includes its task's path (`"0"`, `"0.1"`, ...). Both versions of
`run` start handling requests as they arrive, without waiting for earlier
answers. The Effect API gives each handler its own fiber. If the runtime
withdraws a request, Effect interrupts that fiber. This can happen when a
sibling fails and cancels the task, or when another branch of a `Wait` wins.

Answers that arrive together count as one scheduler check. If two alternatives
of a `Wait` tie, the first in list order wins.

For more control, use `program.open(...)`. The execution exposes
`outstanding()`, `complete(token, answer)` (returns the requests it withdrew),
`completeTogether(answers)` and `drive(answer)`. With `start`/`resume` you can
only answer the first outstanding request, one at a time. This protocol is
provisional (see "Tasks" in `crates/telos-wasm/README.md`).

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
rejected, 2 incomplete, 64 usage). In this repository, run it as
`mise run telos-check ...`.
