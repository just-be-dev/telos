# Telos

Telos is an embeddable programming language with effects, handlers and
state machines. You call an effect operation like `Counter.Next` the way
you'd call a function. A handler in the script can answer the call, or you
can leave it to the host. For example, the CLI can pause at
`Approval.Wait("ship it")` and read your answer from standard input.

The Rust implementation includes a CLI, an embedding API and a WebAssembly
module with a TypeScript/Effect adapter. You can also try Telos in the browser
REPL. The Rust code is the only implementation: the original TypeScript
interpreter has been removed ([migration note](#the-typescript-reference-removed)).

Telos is pre-release. Build it from a checkout: there's no installer or binary
release. All packages are at `0.0.0`, the npm package is `private` and every
crate sets `publish = false`.

The [feature ledger](#feature-ledger) tracks Rust support for
working draft 0.1 in [`spec/`](spec/README.md). The [test results](#evidence-commands-and-tests)
are a snapshot. Work on other branches, including the journaled JS API, counts
as pending.

## Contents

- [Quick start](#quick-start)
- [Native CLI: `telos`](#native-cli-telos)
- [Rust embedding API](#rust-embedding-api)
- [JavaScript and WebAssembly](#javascript-and-webassembly)
- [Browser REPL](#browser-repl)
- [The language at a glance](#the-language-at-a-glance)
- [Feature ledger](#feature-ledger)
- [Provisional decisions](#provisional-decisions)
- [Known gaps](#known-gaps)
- [Spec versus prototype](#spec-versus-prototype)
- [Evidence: commands and tests](#evidence-commands-and-tests)
- [Developer guide](#developer-guide)
- [The TypeScript reference (removed)](#the-typescript-reference-removed)

## Quick start

Requirements: Rust 1.90.0 (pinned by `rust-toolchain.toml`, with the
`wasm32-unknown-unknown` target), and for the JavaScript side Node 22.18 or later
(24 is what mise pins) and Bun 1.4.3. [mise](https://mise.jdx.dev) installs the
pinned tools:

```sh
mise install                         # bun, node, then `bun install`
cargo build -p telos-cli             # target/debug/telos
cargo run -q -p telos-cli -- run examples/approval.telos
```

`examples/approval.telos` declares a `Counter` effect, an `impl` that handles it and a
`main` that uses both. The command prints:

```text
((10, 11), (12, 13))
```

Without mise, `rustup` honours `rust-toolchain.toml` and `bun install` installs the
JavaScript dependencies.

## Native CLI: `telos`

```text
telos check [--types] [--allow-incomplete] FILE...
telos run [--entry NAME] [--grant EFFECT]... FILE [ARG...]
telos help | --version
```

`FILE` is a path or `-` for standard input. Below, `telos` stands for
`target/debug/telos` or `cargo run -q -p telos-cli --`. Both `check` and `run`
use the static checker. Like every other entry point, `run` only executes
verified programs.

```sh
# check: diagnostics, then `FILE: verified | incomplete | rejected`
telos check examples/atm.telos
# examples/atm.telos: verified

# run: arguments are Telos literals, Int is unbounded
echo 'fn add(a: Int, b: Int) -> Int { a + b }' |
  telos run --entry add - 123456789012345678901234567890 -1
# 123456789012345678901234567889

# host requests: grant the effect, answer on stdin, one literal per line
echo true | telos run --entry ticket_review --grant Approval examples/approval.telos '"ship it"'
# ? Approval.Wait("ship it")
# ((100, 101), true)
```

Exit status 0 means success. A rejected program exits with 1, an incomplete
check with 2 (`run` won't execute it). An entry that returns `Err` exits with
3, a defect with 4, and EOF during a host request with 5. Other errors are
usage (64), unsupported construct (69), internal error (70) and output
failure (74). See [`crates/telos-cli/README.md`](crates/telos-cli/README.md)
for the full interface, literal grammar and status table. There's no flag
for runtime limits yet.

## Rust embedding API

The CLI and WebAssembly module use the same [Rust API](crates/telos).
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

Run this doctest with `cargo test -p telos`. If the checker rejects the program,
`load` returns `LoadError::Rejected`. If it can't verify the program, you get
`LoadError::Incomplete`. Neither case starts execution.

For journals, replay and recovery, use the native `telos-journal` crate. Try its
example: `cargo run -p telos-journal --example recover -- DIR` (see
[its README](crates/telos-journal/README.md)).

## JavaScript and WebAssembly

The package `telos-js` runs the Rust runtime as a WebAssembly module
(`crates/telos-wasm`, committed as `artifacts/telos.wasm`). The module imports
nothing: no WASI, no wasm-bindgen. Requests and responses are JSON in linear memory
(ABI in [`crates/telos-wasm/README.md`](crates/telos-wasm/README.md)).

| Import | What |
| --- | --- |
| `telos-js` | Promise API: `load`, `Program` (`call`, `start`, `run`, `signature`), values, `initTelos` |
| `telos-js/effect` | Effect API: `layerDefault` / `layer(bytes)`, scoped `load`, `call`, `run`, `runWith` |
| `telos-js/check` | Checker with the Effect API: `check`, `requireVerified`, `loadChecked`; also the `telos-check` bin |
| `telos-js/wasm`, `telos-js/wasm/node` | The adapter alone (`TelosWasm.instantiate(bytes)`) and Node helpers |

Promise API (the host answers `Approval.Wait`; `examples/run.js` is a longer version):

```js
import { readFileSync } from "node:fs";
import { load, formatValue } from "telos-js";

const program = load(readFileSync("examples/approval.telos", "utf8"));
formatValue(program.call("main"));      // "((10, 11), (12, 13))"

let s = program.start("ticket_review", ["ship it"], { capabilities: ["Approval"] });
// s.status === "suspended"; s.request is { effect: "Approval", op: "Wait", args: ["ship it"] }
s = s.resume(true);                     // one-shot: a second resume() or cancel() throws
formatValue(s.value);                   // "((100, 101), true)"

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
committed `artifacts/telos.wasm`. A browser has no default module; give it once:

```js
import { initTelos, load } from "telos-js";

await initTelos(fetch(wasmUrl));    // bytes, a WebAssembly.Module or a Response
const program = load(source);       // before initTelos: throws TelosWasmNotInitialized
```

`mise run wasm:check` verifies that `artifacts/telos.wasm` matches its manifest and
the Rust sources; after changing anything under `crates/`, run `mise run wasm:artifact`
and commit both files.

`telos-js/check` also installs a `telos-check` command: `node src/check/cli.ts
[--types] [--allow-incomplete] FILE.telos...` (exit 0 verified, 1
rejected, 2 incomplete, 64 usage).

## Browser REPL

```sh
mise run repl        # http://127.0.0.1:4173/   (PORT=5000 to change)
mise run repl:build  # bundle only, into dist/repl (part of `mise run check`)
mise run build       # the static site into dist/repl (landing page + REPL)
```

The local server listens on 127.0.0.1 only. Your code runs in a browser worker
using the Rust module. The REPL remembers definitions between inputs, but it
reloads the session and runs it from scratch each time. If no handler answers
an effect, the REPL asks you.

See [`repl/README.md`](repl/README.md) for restrictions on host answers and
top-level `let`. The landing page lives in `site/` and deployment settings in
`deploy/`.

## The language at a glance

Telos has expressions, `Int`/`Float`/`Bool`/`String`/`()`/tuples/`List`, records and
tagged unions (`type`), `Option` and `Result` with `!`, error sets, `match` with guards,
loops and control transfers, string interpolation, generics, effects with `impl` handlers,
machines, and `bracket` for cleanup. Run this with `telos run FILE`:

```telos
type Shape =
    | Circle(r: Float)
    | Square(side: Float)

fn area(s: Shape) -> Float {
    match s {
        Circle(r) => 3.0 * r * r
        Square(side) => side * side
    }
}

fn sum_to(n: Int) -> Int {
    mut total = 0
    for x in [1, 2, 3] {
        if x == 2 { continue }
        total += x
    }
    total + n
}

fn main() {
    let n = sum_to(10)
    (area(Circle(2.0)), "Rolled {n}", 7 / 2, -7 % 3)
}
```

Interpolation takes a name or field path, not an arbitrary expression (P7).
It prints `(12.0, "Rolled 14", 3, -1)`: `Int` division truncates toward zero and `%` takes
the dividend's sign (audit decision P9).

Effects and cleanup, with the host answering each `Log.Ev` (`telos run --grant Log FILE`):

```telos
effect Log =
    | Ev(label: String) -> Unit

fn main() requires Log {
    bracket(fn() { Log.Ev("open") }, fn(_) { Log.Ev("close") }, fn(_) {
        Log.Ev("use")
        1
    })
}
```

With `()` answered three times it asks `Log.Ev("open")`, `Log.Ev("use")`,
`Log.Ev("close")` in that order and returns `1`. `release` runs once on every exit.

More programs: `examples/approval.telos` (spec §1), `examples/atm.telos` (a machine),
`examples/recovery.telos` (error sets, `catch`, guards, `caused_by`; run
`node examples/run-recovery.js`) and `examples/checkers/` (a two-player game whose rules
are Telos, `mise run checkers`). The language reference is [`spec/`](spec/README.md);
Rust-specific notes are in
[`docs/answer-contracts.md`](docs/answer-contracts.md),
[`docs/generics-and-rows.md`](docs/generics-and-rows.md) and the checker's
[`COVERAGE.md`](crates/telos-check/COVERAGE.md).

## Feature ledger

Each row quotes an item from the prototype's "Not implemented" list
(`git show 41710c4:README.md`). Look up its `id` in
[`conformance/extensions/index.json`](conformance/extensions/index.json)
to find the [acceptance cases](conformance/extensions/README.md) for that
part of the spec.

Here's how to read the Rust results:

- **checked**: every acceptance case for the item passes, and the item has no pending
  program.
- **partial**: its cases pass or mostly pass, but some pending program or sub-feature
  is not a portable passing case yet, or some part is missing.
- **pending**: the construct is not in this implementation.

"Items" below counts the loads, runs and reports the runner compares, not cases.

| id | Original item (`41710c4`) | Status | Evidence on this commit |
| --- | --- | --- | --- |
| `load-time-checking` | **No type checking at load time.** The opt-in static checker (`telos-js/check`, above) is separate from `load`. The load-time requirement analysis follows nominal effects through calls, both branches, recursion, known callbacks, partial applications, and handler setup and clauses. Explicit rows are checked upper bounds and are advertised even if not fully used. This is not row polymorphism: unknown callbacks, higher-order recursion, values passed through mutable cells or operation answers may hide dependencies. Use explicit bounds for such entries. Row errors are `TelosError`s of kind `runtime` at load time. Result annotations do not check Telos bodies. | **checked** | 2 positive and 5 negative cases, 21 items pass. `telos::load` runs the checker as a gate, refusing rejected and incomplete programs. What the checker cannot establish is reported `incomplete` ([`COVERAGE.md`](crates/telos-check/COVERAGE.md)). |
| `coverage-ownership` | No exhaustiveness over types (only over the families patterns name), capture, ownership, lifetime, or affine checks; no automatic heap promotion effects. Missing `impl` clauses fail at dispatch. | **partial** | 4 positive and 6 negative cases, 21 items pass: coverage over `Option`, unions and impl clauses, one-shot continuations, instance lifetimes, `Heap` rows (a captured `mut`'s `Heap` is reported at the capture, naming the cell). One pending program, `ownership/heap-counter-aliases`: how a host grants `Heap` to an entry is unspecified in `telos-conformance/1`; it runs as host checks (the runtime discharges `Heap`, the host grants nothing, `(1, 2, 1)` also under forced collection and journaled): 2 pass. `Heap` escape is decided per frame without alias analysis; `List.each`/`List.map` callbacks count as finishing locally. |
| `data-and-errors` | Records, `type` declarations, tagged unions outside machine states, `Option`, match guards, `?` propagation, `catch`, error unions as values (`BankError \| NotAuthenticated` is accepted in signatures and ignored). | **checked** | 27 cases (9 positive, 18 negative), 89 items pass: records, `type` unions, `Option`, guards (P1), `!`/`?`, `catch`, named and grouped error sets. |
| `control-transfers` | `return`, `break`, `continue`, `loop`, `for`, `while`, `boundary`. | **partial** | 9 cases (3 positive, 6 negative), 36 items pass: `return`, `break`, `continue`, `loop`, `for`, `while`, `boundary`. The pending program `control/recursion-limit` needs a limit outcome that `telos-conformance/1` cannot express. It runs instead as host checks (`frame-limit` outcome, cleanup on limit): 2 pass. |
| `interpolation` | String interpolation (`{` in a string is a syntax error). | **checked** | 4 cases (2 positive, 2 negative), 11 items pass. `"{name}"` and `"{a.b}"` only (P7). |
| `generics-rows-impls` | Generics, row spreads, callable type annotations, forwarding, projections, interface inclusion, inline/anonymous implementations, canonical implementations, generic implementation selection (§5.6). | **checked** | 17 cases (8 positive, 9 negative), 44 items pass: generics, callable annotations, row spreads, canonical implementations (a generic request resolves at the call under `requires {}`), implementation expressions, forwarding, projections, interface inclusion (a cycle is reported at its first declaration). `docs/generics-and-rows.md` still has a "Not supported" list that predates the last three; the runner is the evidence. |
| `contracts-descriptions` | Static answer contracts for handlers and explicit request descriptions. | **checked** | 7 cases (2 positive, 5 negative), 21 items pass. The surface syntax (`return(pattern) =>`, `describe`) is provisional: [`docs/answer-contracts.md`](docs/answer-contracts.md). |
| `concurrency-cleanup-durability` | Concurrency (`Task`, actors, selective waiting), cleanup obligations and resources (`File.open`), durability, journals and replay. | **partial** | 12 cases (5 positive, 7 negative), 40 items pass; 10 pending programs, all host-checked (29 scenarios pass). Sub-rows below. |
| `numerics` | Float, `/`, `%`. Int is an unbounded BigInt in this interpreter. | **checked** | 6 cases (5 positive, 1 negative), 33 items pass: `Float`, `/`, `%`, arbitrary-precision `Int` (P9). |

Sub-rows of `concurrency-cleanup-durability`, which mixes three features:

| Part | Status | Detail |
| --- | --- | --- |
| Concurrency: `Task`, actors, selective waiting | **partial** | `Task.scope`, `Task.Fork`, `Join`, actors and `Wait.Choose` run on one deterministic scheduler (`docs/rust-design.md`). `concurrency/task-scope`, `concurrency/actor` and `concurrency/per-task-handlers` pass, and so do seven negatives, each pinned to the diagnostic it must give: a child capturing a parent `mut`, outliving a capability or exiting through a parent `boundary`; a task handle or the scope escaping `Task.scope` (escape through a joined result is a checker test, not a case); a handler with `mut` state shared across tasks, inherited or `as c` (§9.2). The pending programs `fail-fast`, `scheduling-order` and `selective-waiting` need a multi-request host protocol that `telos-conformance/1` cannot express; they run as host checks (9 scenarios, all pass), and the Wasm module exposes that protocol provisionally (outstanding requests with task paths, withdrawals, answers delivered together). Not modelled: the wait-cycle check, fairness for CPU-bound loops, typed sources for `Wait`. |
| Cleanup obligations and resources | **partial** | `bracket` (provisional, P4) is implemented and `cleanup/bracket` passes; `File.open` is a provisional library over `bracket` and a granted `File` effect. The four cleanup pending programs run as host checks on `telos-journal` and pass (9 scenarios: release after cancel, masked release, secondary cause, `File.open` open/close/fail/cancel). They are not portable `telos-conformance/1` cases. |
| Durability, journals, replay | **partial** | `telos-journal` (native only) implements journals, operation IDs, strict replay and recovery (P5). Journal format 2 records task IDs, answers delivered together and withdrawals. The three durability pending programs run as host checks and pass (11 scenarios: D1–D5, command in doubt, worker loss, collection independence), and `durability/deterministic-requests` passes as a case. Not in the WebAssembly module: `FileStore` is native only, and the JS adapter has no journal API. |

## Provisional decisions

The Rust implementation and extension tests make a few choices the spec
leaves open. These may change. Each case lists the decisions it depends on
in its `note`. The IDs come from `conformance/extensions/index.json`:

| Decision | What |
| --- | --- |
| P1 | Guards in `match` and `catch` arms only; pure, infallible `Bool` |
| P2 | Hard keywords `return break continue loop while in`; a transfer's value starts on the keyword's line |
| P3 | Type-directed completion of §8.3.2, replacing the prototype's value-based `Ok` wrapping |
| P4 | `bracket(acquire, release, use)` stands for the undecided cleanup primitive; release runs once after a successful acquire on every exit, in reverse acquisition order |
| P5 | Journal entries keyed by stable `op_id`; replay compares before dispatch |
| P6 | `List<T>` literals, `List.each`/`List.map`, `for x in` over `List` only |
| P7 | `"{name}"` or `"{a.b}"` only, `\{` escapes; `Int`, `Float`, `String`, `Bool` display |
| P9 | `Int` is arbitrary precision; `/` truncates toward zero, `%` takes the dividend's sign; `Float` is a finite binary64; a zero divisor or non-finite result is a defect |

The index defines no P8. Also provisional, outside that list: the spellings in
[`docs/answer-contracts.md`](docs/answer-contracts.md) (completion clause, `describe`,
request patterns), `File.open`, and the Wasm ABI (`telos_abi_version` is `3`).

## Known gaps

- **Concurrency is provisional** (see the ledger): the multi-request host protocol is
  not part of `telos-conformance/1`, and `Wait` has no logical clock or typed sources.
- **Pending host-protocol programs.** The portable case format
  (`telos-conformance/1`) has one outstanding request per execution and no
  exit report, so 12 extension programs are "pending" and never count as passing
  cases. Each runs as Rust host checks instead (33 scenarios); `--extensions --strict`
  passes only because every one of those scenarios passes, and the host checks are
  not portable to another implementation.
- **Heap grant** to an entry is unspecified in the case format (`ownership/heap-counter-aliases`); the Rust host checks pin the runtime-discharged reading.
- **Checker limits.** Some programs report `incomplete` and are refused (generic
  `==`, `with` over a generic value, mixed error sets in one `match`, failures in
  setup); `Heap` escape is conservative (per frame, no alias analysis). Full lists:
  [`COVERAGE.md`](crates/telos-check/COVERAGE.md). `telos check --types` prints
  callable types without their rows, which hides `Heap`.
- **Not in the JS module:** journals and recovery.
- **CLI:** no flag for execution limits; `run` refuses `incomplete` programs.
- **REPL:** re-loads the whole session each input; host answers are limited to `Int`,
  `String`, `Bool`, `Unit`, tuples, `Ok`, `Err`.
- **Documentation drift, not yet fixed:** `docs/rust-design.md` still says only
  `telos-core` exists; `crates/README.md` lists only some crates;
  `docs/generics-and-rows.md` "Not supported" is stale (above);
  `crates/telos-check/COVERAGE.md` still says most extension fixtures stop at the
  parser and that answer contracts are not ported, and claims rows are not tracked
  through records or user generics (an audit found no counterexample). Trust the
  code, the runner and `mise run wasm:check`.
- **Unverified:** a Linux host reproducing the same Wasm bytes (two macOS arm64
  checkouts at different paths do); the Tree-sitter grammar
  (`tree-sitter-telos/`) and the Zed extension (`editors/zed/`) were not exercised for
  this README.

## Spec versus prototype

The corpus in `conformance/cases` records what the TypeScript prototype does, not what
the spec requires. The Rust implementation follows the spec, so the two differ, and
the runner has two modes:

```sh
cargo run -q -p telos-conformance -- --quiet           # reference mode: exits 1, 39 cases differ
cargo run -q -p telos-conformance -- --spec --strict   # spec mode: reviewed overrides, exits 0
```

Why does the first command exit with 1? In the 83 reference cases, 34
normative runs pass and 39 fail. Of the legacy runs, 1 passes and 21 fail.
All 39 failing cases have reviewed overrides. Load-time type checking
accounts for 33. The other six cover completion, discarded results,
ambiguity, installation failure, static ownership and generic completion.
See `conformance/spec/overrides.json` and "Static rejection versus the
prototype" in `conformance/README.md` for the individual cases.

Spec mode splits mixed cases into separate fixtures, giving 98 cases.
All 69 normative runs and 262 normative items pass.

If you're moving code from the prototype, watch for these differences:

- **Programs are type-checked when they load.** The prototype's `load` did not check
  types; ill-typed functions failed only when called, and the checker was opt-in.
  Most reference-mode failures are programs now rejected at load. An `incomplete` check
  is a refusal too.
- **Completion** is type-directed (§8.3.2, P3); the prototype wrapped by looking at
  values. A discarded `Result` is an error (§8.2).
- **Language the prototype lacked** is implemented: records and unions, `Option`,
  guards, `catch`, loops and transfers, interpolation, generics, rows, implementation
  expressions, `Float`, `/`, `%`, `List`, `bracket` (see the ledger).
- **Positions** are derived from byte spans; the JS adapter reports UTF-16 columns
  as the prototype's lexer did. No corpus location has a non-ASCII character before it,
  so that conversion is covered by synthetic tests only.
- **JavaScript API changes** from the TypeScript prototype: `load` type-checks and throws `TelosWasmError` for a rejected script;
  `Signature` gains `name`, `Program` gains `effects`, `functions`, `diagnostics`,
  `open`, `dispose`; values add records, opaque handles and `Option`; the Effect `load`
  needs a `TelosWasm` service and a `Scope`; checker diagnostics have the Rust shape
  (`phase`, `severity`, `code`, `message`, `line`, `col`, `rendered`).

## Evidence: commands and tests

These results cover `cdcf9aa` (`Task`, Wasm ABI 3, journal format 2 and host
checks) plus the checker fixes from the semantic-rejection audit. The tests
ran on macOS arm64 with Rust 1.90.0, Node 24.18.1 and Bun 1.4.3:

| Command | Result |
| --- | --- |
| `scripts/check-rust.sh` (`mise run check:rust`) | exit 0: `fmt`, `clippy -D warnings`, tests (506 passed, 0 failed, 1 ignored), docs, `wasm32` build |
| `cargo run -q -p telos-conformance -- --spec --strict` | exit 0: 98 cases; runs: normative 69 pass, legacy 2 pass; items: normative 262 pass, 0 fail, 0 pending, legacy 7 pass, 3 fail (allowed divergences); 55 overrides applied |
| `cargo run -q -p telos-conformance -- --extensions --strict` | exit 0: 99 cases; runs: normative 161 pass, 0 fail; items: normative 316 pass, 0 fail, 0 pending; 12 pending programs (host-protocol), 33 host checks pass, 0 fail |
| `cargo run -q -p telos-conformance --` (reference mode) | exit 1 by design: 39 cases differ, each with a reviewed override ([above](#spec-versus-prototype)) |
| `cargo run -q -p telos-conformance -- --extensions --feature ID` | one ledger row (see `--list-features`); add `--negative` or `--positive` |
| `mise run check` | exit 0: typecheck, lint, 13 Vitest files with 157 tests, 131 `node --test` tests, format, spec check, REPL build |
| `node conformance/extensions/check.ts --readme` | 99 cases (161 runs), 12 pending, 9 bullets: ok |
| `node scripts/wasm-artifact.ts check --rebuild` | `artifacts/telos.wasm` current: 2,261,282 bytes, sha256 `5d0381f3...84b7ff`, sources digest `52ad5f73286d...` |
| `scripts/build-wasm.sh` from a `git archive` export in `/tmp` | the same sha256 |
| `bun run build` in that export, without Cargo or rustc on `PATH` | exit 0: `dist/` with `repl/telos.5d0381f300627b40.wasm` |

The CLI examples ran with `target/debug/telos` and printed the output shown
above (exit 0). `telos check` verified all four example programs. The Rust
snippet doubles as a doctest in `telos`. The example checks also covered
`telos-journal`'s `recover`, `examples/run.js`, `run-effect.ts`,
`run-recovery.js`, `run-atm.js`, a scripted checkers game ending in
resignation and `node src/check/cli.ts` on the examples.

`test/default-entry.test.ts` and `test/fixtures/browser-default.ts` exercise
the browser `initTelos` sample. A headless Chromium test (Chrome via
`playwright-core`) ran the REPL built without Rust. It tried `1 + 2`, defined
an effect, answered two forked tasks out of order and ran a `Wait.Choose`
between a receive and a sleep. The console showed no errors.

`conformance/extensions/check.ts --readme` compares the index with the
original list in `README.md` at Git revision `41710c4`. You can reword a row
or change a heading here without affecting that check. If you rename a
feature `id`, update `index.json`.

## Developer guide

```text
crates/telos-core      source text, spans, diagnostics, one-shot tokens
crates/telos-syntax    lexer, spanned AST, parser
crates/telos-check     name resolution, inference with error rows, completions, load gate
crates/telos-runtime   values, explicit-frame interpreter, handlers, machines, continuations
crates/telos           host API: load, call, start/step/resume/cancel, host values
crates/telos-cli       the `telos` binary (native only)
crates/telos-journal   durable host: journals, op IDs, replay, recovery (native, FileStore native only)
crates/telos-wasm      the wasm32 module over `telos`; ABI in its README
conformance/           telos-conformance runner, core corpus, spec overrides, extensions/
src/                   TypeScript: src/wasm/ (adapter), values and errors, src/check/cli.ts
repl/ site/ deploy/    browser REPL, landing page, deployment config
spec/                  the draft specification
docs/                  Rust design notes (see drift above)
examples/              Telos programs and their JS hosts
```

Conventions (`crates/README.md`): no `unsafe`, positions are byte spans converted at
the edge, diagnostics carry a phase, severity and stable kebab-case code, Telos
recursion never becomes Rust recursion, every crate but the CLI builds for
`wasm32-unknown-unknown`. `Cargo.lock` is checked in; commands use `--locked`.

Common tasks (`mise tasks` lists all):

```sh
mise run check:rust                 # fmt, clippy, tests, docs, wasm32 build
mise run check                      # typecheck, lint, tests, format, spec check, REPL build
mise run build:wasm                 # target/wasm/telos.wasm, prints size and SHA-256
mise run wasm:artifact              # refresh artifacts/telos.wasm + manifest (commit both)
mise run conformance:rust           # core corpus; add -- --spec for spec mode
mise run conformance:extensions     # feature acceptance cases
```

Changing the spec or a feature's behaviour: add or update the case under
`conformance/extensions/` (expectations come from the spec, never from an
implementation), run it with `--feature`, then update the ledger row here.

## The TypeScript reference (removed)

Telos started as a tree-walking interpreter in TypeScript, under `src/`. The Rust
crates were ported from it and checked against it, and it stayed in the package as
`telos-js/reference` for comparison. It is gone now: the Rust runtime (natively, or in
Wasm behind `telos-js`) is the only implementation. The last commit that has it is
`899777c`; `git show 899777c:src/interpreter.ts` shows the code, and the prototype
README is at `git show 41710c4:README.md`.

If you used it:

- `telos-js/reference`, `telos-js/reference/effect` and `telos-js/reference/check`
  no longer exist. Import `telos-js`, `telos-js/effect` and `telos-js/check`. They
  differ as listed under [Spec versus prototype](#spec-versus-prototype): most
  visibly, `load` type-checks, so a program the prototype loaded and failed at run
  time may now be rejected at load.
- `telos-check --reference` is gone; `telos-check` always runs the Rust checker.
- `node conformance/run.ts` checks the corpus's format and no longer runs cases;
  `--capture` is gone. Run the corpus with `cargo run -p telos-conformance`.
- `node conformance/extensions/check.ts --reference` is gone.

What the prototype did is still on record, frozen: the conformance corpus's
expectations, the syntax and evaluation corpora the Rust parser and runtime are
compared against, and the lexer's token positions (see
[`crates/README.md`](crates/README.md)). Nothing regenerates them, and the Rust
runtime is not an independent check on itself: a new expectation has to come from
the spec. The JavaScript test suites that used to run on the prototype now run on
the Wasm runtime.

[`LICENSE`](LICENSE): MIT.
