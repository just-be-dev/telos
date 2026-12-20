# telos-wasm

Use `telos-wasm` to run Telos in Node, browsers or workers. The module exposes
the Rust host API (`crates/telos`: load, check, call, start, step, complete,
cancel).

- Target `wasm32-unknown-unknown`. The module **imports nothing**: no WASI, no
  wasm-bindgen, no generated glue. It exports one linear memory and plain
  `i32 -> i32` functions.
- Requests and responses are UTF-8 JSON in linear memory, encoded and parsed by
  hand in `src/json.rs` (no serde).
- The JS adapter in `src/wasm/` exposes the embedding API. Import
  it through the default package entries (`telos-js`, `telos-js/effect`,
  `telos-js/check`) or use `telos-js/wasm` for low-level access.

## Building

```sh
mise run build:wasm
```

Writes `target/wasm/telos.wasm` and prints its size and SHA-256. It uses the pinned
toolchain with the `wasm32-unknown-unknown` target (mise installs both), `--locked`,
and the `wasm-release` profile from the workspace `Cargo.toml` (`opt-level = "s"`,
fat LTO, one codegen unit, debug info stripped;
a panic traps, as `wasm32-unknown-unknown` does not unwind). No `wasm-opt` or other
post-processing.

**Reproducible.** The script remaps the checkout, `$CARGO_HOME` and the toolchain's
standard-library sources (present when rustup's `rust-src` is installed) out of panic
messages, so the bytes do not depend on where the checkout or the toolchain lives.
With rustc 1.90.0 on macOS arm64, the developer's checkout (with `rust-src`) and a
fresh clone whose toolchain mise installed into an empty `$HOME` produced
byte-identical modules for source digest `a87d18fc97ce…` (2,261,007 bytes, SHA-256
`5fccce95f10162b81d0bd3ca2fd5d301f0481898340d5bab161a7b7c33ef4115`).

**Runtime-only build.** `mise run build:wasm:runtime` (`scripts/build-wasm.sh
runtime`) builds the crate without its default `compiler` feature as
`target/wasm/telos-runtime.wasm`. It has `load_artifact` and the runtime operations
below but no `load`, `check`, `outline`, `std`, `contract` or `graph_*` exports, and
links no parser or checker (`scripts/check-rust.sh` checks its dependency closure).
See [docs/artifacts.md](../../docs/artifacts.md) for sizes, cost and stack use.

The release manifest `telos.wasm.json` gives the size, hash and source
digest for the released module. Reproducibility across macOS and Linux hosts
has not been verified.

`vitest` builds the module before the suites run (`test/support/build-wasm.ts`; a
no-op when it is current). Set `TELOS_WASM=/path/to/telos.wasm` to test a prebuilt
module instead.

## Calling convention

| Export | Signature | Meaning |
| --- | --- | --- |
| `memory` | memory | The module's linear memory. |
| `telos_abi_version` | `() -> i32` | The protocol version, currently `5` (3 added tasks: `outstanding`, `complete_together`, `task` and `withdrawn`; 4 added module graphs: `graph_*`, `origin`; 5 added the bundled standard library: `std`, and later `contract`). The adapter refuses any other version; `telos_contract` is optional within 5, so a module built before it still loads and only `contract` fails (`TelosWasm#supports`). |
| `telos_input` | `(len) -> ptr` | Size the input buffer to `len` bytes; its address. |
| `telos_<op>` | `(len) -> out_len` | Run `<op>` on the first `len` bytes of the input buffer; the response's length. |
| `telos_output` | `() -> ptr` | The address of the last response. |

One request:

1. `ptr = telos_input(len)`; write the `len`-byte UTF-8 request at `ptr`.
2. `out_len = telos_<op>(len)`.
3. `out = telos_output()`; read `out_len` bytes at `out`.

Addresses and lengths are `usize`, which is an `i32` across the boundary: read them
unsigned (`>>> 0`). Memory may grow during any call, so take a fresh view of
`memory.buffer` after each call; the response stays valid until the next call. One
instance serves one thread: requests must not interleave.

Every response is `{"ok": ...}` or `{"error": ...}`. Malformed input (not UTF-8,
not JSON, a missing or ill-typed field, nesting past 1000 levels) is an `error`,
never a trap. A **trap** means a runtime bug or exhausted memory: the instance is
unusable afterwards, and the adapter discards it (`TelosWasmTrap`).

## Operations

Handles are positive integers, counted up per instance and never reused, so a
dropped handle stays unknown. `name` is the source's name in rendered diagnostics
(default `<input>`).

| Op | Request | `ok` |
| --- | --- | --- |
| `load_artifact` | the artifact's bytes (not JSON) | `{program, effects: [..], functions: [..], diagnostics: []}`, as `load`. A refused artifact is an error with `code: "artifact"`, `phase: "runtime"`, no span. Every build. |
| `load` | `{source, name?}` | `{program, effects: [..], functions: [..], diagnostics: [..]}`: every load gate passed (syntax, checker, build). Warnings are in `diagnostics`. |
| `check` | `{source, name?}` | `{status: "verified" \| "incomplete" \| "rejected", diagnostics, types: {name: type}}`: the checker without loading. |
| `outline` | `{source, name?}` | `{decls: [{kind, name, span, line, col, endLine, range}]}`: the declarations as written, in source order (`kind` is `effect`, `error`, `errorset`, `impl`, `fn`, `machine` or `type`), parsed but not checked or loaded. A generic declaration adds `typeParams: [name]`; an `impl` adds `form` (`named`, `canonical` or `expression`) and `effect`, and a canonical one, which has no name, is named by its effect and arguments as written (`impl Show<List<T>>`). A `type` union adds `ctors: [{name, arity}]` (its own constructors). An `errorset` (§8.5) adds `members: [{name, spread}]` (`spread` for `..Set`); the grouped form `error G { A B }` is one declaration that also lists the errors it declares as `errors: [{name, arity}]`; a syntax error is an `error` as from `load`. For hosts that split a source into definitions, such as the browser REPL. |
| `std` | `{}` | `{version, modules: [{path, origin, source}]}`: the standard library compiled into the module (`std/module` and the library in `std/`), in path order. `import std/...` loads these and never asks the host; any other `std/` path is `unresolved-module`. |
| `signature` | `{program, entry}` | `{params: [..], requirements: [..]}` |
| `contract` | `{program, entries?: [name]}` | `{contract}`: the program's host contract ([docs/host-contract.md](../../docs/host-contract.md), version 1): every function of the entry module, or those `entries` names, with their parameter and result types, required effects and generic instances, and the effects, types and errors they reach. A name that is not a function of the entry module is `host-call`. A single source is the module `main`. |
| `call` | `{program, entry, args?: [value]}` | `{value}`: an entry with no host requirements, run to completion. |
| `start` | `{program, entry, args?, capabilities?: [effect], limits?: {maxFrames?, maxScopes?, maxListItems?}}` | `{execution}`: arguments, arity and capabilities are checked; nothing has run yet. |
| `step` | `{execution, budget?}` | `{status: "done", value}`, `{status: "cancelled"}` (a cancellation's cleanup completed), `{status: "paused"}` (budget spent) or `{status: "suspended", token, task, request: {effect, op, args}}` (the first outstanding request; `task` is the requesting task's path, see below). Any of them may carry `withdrawn: [{token, task, request}]`: requests the runtime withdrew during the step. `budget` is a number or decimal string, 0 to 2^64-1; absent means unbounded. Stepping a suspended run repeats its suspension. A step is an engine-dependent unit and the frame limit bounds the stack, not the recursion depth; see [embedding.md](../../docs/embedding.md#step-budgets-and-frame-limits-depend-on-the-engine). |
| `pending` | `{execution}` | `{suspension: null \| {status: "suspended", token, task, request}}`: the first outstanding request. |
| `outstanding` | `{execution}` | `{requests: [{token, task, request}]}`: every request the run waits on, in issue order. |
| `complete` | `{execution, token, answer: value}` | `{withdrawn?}`: the answer is checked against the operation's declared answer type first; a refused answer leaves the request outstanding on the same token. Answering one alternative of a `Wait` (§9.5) withdraws the others, listed in `withdrawn`. Then `step` again. |
| `complete_together` | `{execution, answers: [{token, answer}]}` | `{delivered: [token], withdrawn?}`: several answers in one scheduler check (§9.5.2 rule 2, provisional), for alternatives that became ready at the same time. Among answers to alternatives of one `Wait`, the first in the choice's depth-first list order wins whatever the batch order, and the others are withdrawn; answers to different requests are all delivered. Every answer is checked first, so a refused batch changes nothing. |
| `cancel` | `{execution, token}` | `{cancel: "unwinding" \| "deferred"}`: cancellation starts but nothing runs yet; `step` (with a budget, if you like) until `cancelled`, answering the requests releases make (each open `bracket` scope releases once, innermost first). `deferred`: a release is running, so the same request stays pending and the run unwinds once it is answered. |
| `abandon` | `{execution}` | `{abandoned: bool}`: the run ends without cleanup, as when the worker running it is lost (§10.4); `false` if it had already ended. |
| `drop_program` | `{program}` | `{dropped: bool}`. Executions already started keep running. |
| `drop_execution` | `{execution}` | `{dropped: bool, abandoned: bool}`. Dropping an execution that has not ended abandons it (`abandoned: true`): its releases do not run. The adapter cancels and steps first, and abandons only a cleanup that waits on the host. |
| `graph_begin` | `{entry, maxModules?}` | `{graph, pending}`: begin loading the module graph of the specifier `entry` (§11.5; [docs/module-loading.md](../../docs/module-loading.md)). `pending` lists the outstanding requests, oldest first: `{ticket, kind: "resolve", importer, specifier, at?}` (`importer` is the importing module's id, `null` for the entry; `at` the import's `{start, end, line, col}` in the importer) and `{ticket, kind: "load", module}`. `maxModules` (default 4096) bounds the distinct modules. |
| `graph_answer` | `{graph, answers: [..]}` | `{pending}`: answer outstanding requests, in any order: `{ticket, module}` (a resolve), `{ticket, origin, text}` (a load), `{ticket, failed}` or `{ticket, denied}` (a refusal, either kind). All or none: each answer must name a distinct outstanding ticket and fit its kind, else `bad-module-answer` and nothing changes. |
| `graph_link` | `{graph}` | As `load`, plus `modules: [id]` (dependencies first, entry last). The graph is consumed either way. Graph errors (`unresolved-module`, `module-denied`, `module-load-failed`, `import-cycle`, `too-many-modules`, a module's syntax or name error, or requests still unanswered) are `reason: "module"`; checker errors are `rejected` as for `load`. |
| `graph_drop` | `{graph}` | `{dropped: bool}`: give up on a graph. |
| `stats` | `{}` | `{programs, executions, graphs}`: live handles, for leak checks. |

**Tokens** are strings `"<execution>:<n>"`. They are one-shot: a token that was
resumed or cancelled is refused (`This suspension token was already resumed; a token
is one-shot`), as is a token of another execution or one never issued. Treat them as
opaque. A token of a request the runtime withdrew is refused as `already withdrawn by
the runtime`. The runtime keeps the outstanding requests and the withdrawn tokens,
not every token it issued, so a run through millions of answered suspensions uses
constant memory for them.

**Tasks** (§9, provisional host protocol). Once a run forks tasks, several requests
may be outstanding, one per waiting task (and one per alternative of a `Wait`). Each
names its task by path: `"0"` is the entry's task, `"0.1"` the second child task `0`
forked, and so on; paths and issue order are deterministic (§9.3). The host may
answer outstanding requests in any order. The runtime withdraws a request when its
task is cancelled (a failing sibling, a cancelled scope, `cancel`) or when another
alternative of its `Wait` won; the step or answer that did it lists the request in
`withdrawn`, and the host should stop serving it. `cancel` takes any outstanding
token and cancels the whole run: the other tasks' requests are withdrawn and every
task's open `bracket` scopes release, their requests answered as usual.

### Values

| Telos | JSON |
| --- | --- |
| `()` | `{"t":"unit"}` |
| `Bool` | `{"t":"bool","v":true}` |
| `Int` (exact, any size) | `{"t":"int","v":"-12345678901234567890"}` |
| `Float` (finite binary64; provisional, P9) | `{"t":"float","v":"1.5"}`: shortest round-trip decimal, `-0.0` keeps its sign; going in, any JS number spelling (`1e+21`, `-0`), and `NaN`/`Infinity` are refused as not finite |
| `String` | `{"t":"string","v":"text"}` |
| `Range` (spec §2.3.7) | `{"t":"range","first":"-5","last":"3"}`: the inclusive bounds as decimal strings, like `int` (`-?[0-9]+`); a bound that is missing, not a string or not digits is refused |
| `List<T>` (provisional, P6) | `{"t":"list","items":[...]}` |
| tuple | `{"t":"tuple","items":[...]}` |
| `Ok`/`Err`, `Some`/`None`, an `error` value | `{"t":"variant","family":"Result" \| "Option" \| "error","tag":"Ok","fields":[...]}` |
| a sum type's or machine's constructor | `{"t":"variant","named":"Door","tag":"Open","fields":[...]}` |
| a function, handler or other runtime-only value | `{"t":"opaque","text":"<closure>"}`: out only, refused going in |

The JS adapter maps these to JavaScript values: `bigint`, `string`, `boolean`,
`UNIT`, `Tuple`, `Variant`, and `Opaque` for the last row.
A `Float` is a JS `number`, a `List` a (frozen) JS array and a `Range` a
`RangeValue` with `bigint` bounds `first` and `last` (`new RangeValue(-5n, 3n)`;
any other bound type throws a host `TelosError`). An
`Int` is always a `bigint` and never rounded: a JS `number` is a `Float`, so `5`
where an `Int` is declared is refused (`Expected Int ..., got 5.0`; write `5n`).
The adapter's `formatValue` writes values as the runtime does (`3.0`, `[1, 2]`, `-5..3`).

### Errors

```json
{"error": {
  "kind": "syntax" | "check" | "runtime" | "host",
  "reason": "syntax" | "rejected" | "incomplete" | "runtime" | "failed" | "unsupported" | "module" | "host",
  "limitation": false,
  "code": "type-mismatch",
  "message": "...",
  "loc": {"line": 1, "col": 5},
  "origin": "src/util/lib.telos",
  "diagnostics": [{"phase", "severity", "code", "message", "span"?, "line"?, "col"?, "range"?, "rendered"?, "origin"?}]
}}
```

- `kind` is the phase of the deciding diagnostic; `code` and `message` are its.
- `limitation: true` marks valid Telos the Rust runtime does not run yet (`reason`
  `unsupported`, or `incomplete` when the checker cannot verify it).
- `loc` and `line`/`col` are 1-based, columns in UTF-16 units as in `TelosError#loc`;
  `span` is UTF-8 byte offsets and `range` UTF-16 offsets into the source.
- In a module graph, `origin` names the module (as its loader gave it) that `loc`
  and a diagnostic's span are in; `rendered` starts with it.
- Codes of the protocol itself: `malformed-request` and `unknown-handle`. Host
  contract refusals (missing capability, wrong argument type, refused answer, spent
  token) are `host-call`.

## How it is tested

- `mise run test:rust -p telos-wasm`: the session natively (`tests/session.rs`), and the
  **protocol transcript** (`tests/protocol.rs`): 800+ requests with the native
  build's responses in `tests/fixtures/protocol.jsonl`. It covers the whole eval
  corpus (`crates/telos-runtime/tests/fixtures/eval.txt`: load, `main`, check),
  `examples/approval.telos`, `examples/atm.telos`, a checkers game driven by
  text I/O alone (`examples/checkers`), the load gates, budgets, tokens,
  cancellation, limits, exact integers, Unicode strings, malformed input, and tasks
  (several outstanding requests answered out of order, a `Wait` winner and a tie,
  withdrawals, late answers refused, cleanup across tasks). After a deliberate
  change: `mise run wasm:bless`.
  `tests/tasks.rs` drives the same task scenarios through the session directly.
- `test/wasm.test.ts` (vitest): instantiates the real module, checks it imports
  nothing, **replays the transcript and requires every response byte for byte**,
  then exercises the JS adapter and the Effect API (load, call, start, step,
  suspend, complete, cancel, dispose, handler failures, interruption) against
  fixed expected answers. `test/wasm-tasks.test.ts`
  runs tasks and selective waiting through both: concurrent handlers, a withdrawn
  alternative's handler interrupted, ties delivered together, cleanup.

## Limitations

- **Answer checks are shallow** for composite declared types: an operation declared
  `-> Result<Int, BankError>` accepts any value, an `Option` included. Primitives,
  tuple arity and opaque values are checked. This is the runtime's behaviour
  (`handlers::check_answer`). The protocol transcript covers this case.
- **Nesting**: a request nested deeper than 1000 JSON levels (about 490 nested
  Telos values) is refused as malformed. Responses are not bounded, but the JS
  adapter decodes values recursively, so an extremely deep result value can overflow
  the JS stack.
- **One thread per instance.** Instantiate one module per worker; programs and
  executions do not move between instances.
- **A trap loses the instance** with every program and execution in it.
- **Memory is freed by `dispose()`** (or `using`). The adapter also registers
  programs and executions with a `FinalizationRegistry`, which is best-effort.
- **Size**: about 1 MB uncompressed, no `wasm-opt`.
- Handles are `u32`; an instance that loads more than 2^32 programs overflows.
