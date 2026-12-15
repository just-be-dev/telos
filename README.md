# Telos

Telos is a programming language with effects, handlers and machines as its core
and a host that answers whatever the program cannot. This repository holds the
draft specification, a Rust implementation (a native CLI, a Rust embedding API and
a WebAssembly module with a TypeScript/Effect adapter), a browser REPL, and the
original TypeScript prototype that now serves as a reference.

**Status: pre-release.** Everything is version `0.0.0`. Nothing is published:
the npm package is `private`, every crate sets `publish = false`, and there is no
installer or binary release. You build from a checkout. The specification is a
working draft (0.1) in [`spec/`](spec/README.md); the Rust code implements a large
part of it, and the feature ledger below says exactly which part, measured on this
commit.

> **What this README describes.** It was written on `f51e945` and updated when
> `Task`, actors, selective waiting, journal format 2 and the checker fixes of the
> semantic-rejection audit were merged in (the measurements below are from that
> integration, see [Evidence](#evidence-commands-and-tests)). Features on other
> branches (notably a journaled JS API) are listed as pending here, not as done.
> Update the [ledger](#feature-ledger) when they land.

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
- [The TypeScript reference](#the-typescript-reference)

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
`target/debug/telos` or `cargo run -q -p telos-cli --`. Both commands go through the static
checker: `run` loads through the same gate as every other entry point, so only a
verified program runs.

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

Exit statuses: 0 success, 1 rejected, 2 incomplete (or a `run` that cannot run guesses),
3 the entry returned `Err`, 4 a defect, 5 standard input ended during a host request, 64
usage, 69 unsupported construct, 70 internal, 74 output. The full interface, the
literal grammar and the status table are in
[`crates/telos-cli/README.md`](crates/telos-cli/README.md). There is no flag for
runtime limits yet.

## Rust embedding API

The `telos` crate ([`crates/telos`](crates/telos)) is the host API the CLI and the
WebAssembly module are built on: `load` (syntax, then checker, then runtime load),
`Program::call` for entries with no requirements, and `Program::start` for an
`Execution` that the host steps, answers (`resume`, one-shot token) or cancels.

```rust
use telos::{HostValue, load};
use telos_core::Source;

let source = Source::new("example.telos", "fn add(a: Int, b: Int) -> Int { a + b }").unwrap();
let program = load(&source).unwrap();
let sum = program.call("add", &[HostValue::int(40), HostValue::int(2)]).unwrap();
assert_eq!(sum, HostValue::int(42));
```

This is the crate's own doctest (`cargo test -p telos` runs it). A program the checker
rejects or cannot establish is refused with `LoadError::Rejected` or
`LoadError::Incomplete`; it never runs on a guess. Durable execution (journals,
replay, recovery) is a separate native crate, `telos-journal`, with a runnable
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
| `telos-js/reference`, `/reference/effect`, `/reference/check` | The TypeScript reference interpreter, [below](#the-typescript-reference) |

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

**Tasks.** Once a run forks tasks (§9), several host requests can be outstanding at
once, each with the path of the task that made it (`"0"`, `"0.1"`, ...). Both `run`s
answer every request as soon as it is issued, concurrently; the Effect API runs each
handler in its own fiber and interrupts the handler of a request the runtime
withdraws (a failing sibling cancelled its task, or another alternative of its
`Wait` won). Answers that arrive together are delivered in one scheduler check, so a
tie between a `Wait`'s alternatives goes to the first in list order. The lower-level
`program.open(...)` execution has `outstanding()`, `complete(token, answer)` (which
returns the requests it withdrew), `completeTogether(answers)` and `drive(answer)`;
`start`/`resume` answers one request at a time, the first outstanding. The protocol
is provisional (`crates/telos-wasm/README.md`, "Tasks").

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
[--types] [--allow-incomplete] [--reference] FILE.telos...` (exit 0 verified, 1
rejected, 2 incomplete, 64 usage).

## Browser REPL

```sh
mise run repl        # http://127.0.0.1:4173/   (PORT=5000 to change)
mise run repl:build  # bundle only, into dist/repl (part of `mise run check`)
mise run build       # the static site into dist/repl (landing page + REPL)
```

The REPL runs the Rust module in a web worker on 127.0.0.1 only; nothing runs on a
server. Definitions persist across inputs, each input re-loads the whole session and
runs from scratch, and an unhandled effect pauses to ask you for the answer. Its
limits (no top-level `let`, host answers limited to simple values) are in
[`repl/README.md`](repl/README.md). `site/` builds the landing page and `deploy/` holds
the deployment configuration; deployment is not part of this README.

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

The first prototype README ended with a "Not implemented" list. This is that list,
item by item, with where each stands on this commit. The items are reproduced
word for word from `git show 41710c4:README.md`, and the `id` of each is its key in
[`conformance/extensions/index.json`](conformance/extensions/index.json), which maps the
item to acceptance cases derived from the spec (see
[`conformance/extensions/README.md`](conformance/extensions/README.md)).

Status words, applied to the Rust implementation:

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

The extension acceptance cases and the Rust implementation rest on audit decisions
that the spec has not adopted. They can change; cases that depend on one say so in
their `note`. From `conformance/extensions/index.json`:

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

The differences are deliberate and listed per case in
`conformance/spec/overrides.json` and `conformance/README.md` ("Static rejection
versus the prototype"). In reference mode 83 cases run: normative runs 34 pass and
39 fail, legacy runs 1 pass and 21 fail. Every one of the 39 failing cases has a
reviewed override (load-time typing 33; completion, discarded result, ambiguity,
installation failure, static ownership and generic completion 1 each), so none is
an unexplained regression. Spec mode runs 98 cases (the mixed ones split into
fixtures) with 69 normative runs and 262 normative items passing, 0 failing.
In short:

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
- **JavaScript API changes** from the TypeScript default (use `telos-js/reference*` to
  keep that): `load` type-checks and throws `TelosWasmError` for a rejected script;
  `Signature` gains `name`, `Program` gains `effects`, `functions`, `diagnostics`,
  `open`, `dispose`; values add records, opaque handles and `Option`; the Effect `load`
  needs a `TelosWasm` service and a `Scope`; checker diagnostics have the Rust shape
  (`phase`, `severity`, `code`, `message`, `line`, `col`, `rendered`).

## Evidence: commands and tests

Run on the final integration of the Rust rewrite (the `Task`, Wasm ABI 3, journal
format 2 and host-check work of `cdcf9aa`, plus the semantic-rejection audit's checker
fixes), Rust 1.90.0, Node 24.18.1, Bun 1.4.3, macOS arm64:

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

The code samples above were run: the CLI examples with `target/debug/telos` (output as
shown, exit 0; `telos check` verifies all four example programs), the Rust snippet is
the `telos` crate's doctest, `telos-journal`'s `recover` example, and
`examples/run.js`, `run-effect.ts`, `run-recovery.js`, `run-atm.js`, the checkers game
(a scripted game ending in a resignation) and `node src/check/cli.ts` on the
examples. The browser `initTelos` sample is exercised by
`test/default-entry.test.ts` and `test/fixtures/browser-default.ts`. The REPL built
in the Rust-free export was driven in headless Chromium (Chrome via
`playwright-core`): `1 + 2`, an effect definition, two forked tasks answered out of
order, and a `Wait.Choose` between a receive and a sleep, with no console errors.

The ledger table's ids and the original items are checked by `conformance/extensions/check.ts
--readme`, which reads `README.md` **at revision `41710c4`** from git, so this
file's headings can change without affecting the index. If you reword a ledger row, the
index is unaffected; if you rename a feature `id`, update `index.json`.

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
src/                   TypeScript: src/wasm/ (adapter), src/*.ts (reference), src/check/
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

## The TypeScript reference

`src/` holds the original tree-walking prototype (strict TypeScript, run by Node's type
stripping, no `eval`). It is the behavioural baseline the first conformance corpus was
recorded from and is exported as `telos-js/reference`, `telos-js/reference/effect` and
`telos-js/reference/check`. It has no `Float`, records, unions, `catch`, loops,
interpolation or generics; it checks types only through its opt-in checker. It is
kept for differential tests; new work targets the Rust implementation. Its checker
coverage is in [`src/check/COVERAGE.md`](src/check/COVERAGE.md). The prototype
README, with its full embedding and language notes, is at
`git show 41710c4:README.md`.

[`LICENSE`](LICENSE): MIT.
