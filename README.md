# Telos

A prototype tree-walking interpreter for a small slice of the Telos draft
specification (working draft 0.1, direct effects and scoped implementations). Strict TypeScript, run
directly by Node's type stripping (no build step), no `eval`, no code
generation. The interpreter core has no dependencies; the host boundary also
offers an [Effect](https://effect.website) v4 API.

It exists to make one vertical slice runnable: declaring effects and handlers,
calling functions directly, installing implementations, letting the host answer
one operation, and enforcing one-shot resumption. It is not a reference
implementation, and choices that are not in the spec are prototype choices,
not proposals.

The draft specification itself lives in [`spec/`](spec/README.md), split into chapter
files with an index.

```sh
mise install                  # bun 1.4.3 + node 24.18.1, then bun install
mise run check                # typecheck (tsrs + Effect diagnostics), lint, tests, format check
mise run example              # examples/run.js, plain JS API
mise run example:effect       # examples/run-effect.ts, Effect API
mise run build                # dist/repl, the static site Projects deploys
mise run repl                 # browser REPL at http://127.0.0.1:4173/ (see repl/README.md)
```

Without mise: `bun install`, then `bun run typecheck`, `bun run lint`,
`bun run test`, `bun run format:check`. `bun run test` runs the Vitest
suites (`test/**/*.test.ts`, Effect API) and then the original `node --test`
suites (`test/**/*.test.js`), which import the package as plain JavaScript.

Requires Node 22.18 or later, which loads `.ts` files without flags (tested
on Node 24). JavaScript code imports the package name `telos-js` (or
`src/index.js`, a one-line re-export kept for code that imports it by path).

The package's default entries run the **Rust runtime compiled to Wasm**
(`crates/`, the module `artifacts/telos.wasm`): `telos-js` (Promise API),
`telos-js/effect` (Effect API) and `telos-js/check` (checker). The TypeScript
interpreter described in the rest of this README is the reference the
conformance corpus and differential tests compare against; it is imported
explicitly from `telos-js/reference`, `telos-js/reference/effect` and
`telos-js/reference/check`. See [JavaScript entries](#javascript-entries).

## Example

`examples/approval.telos` is the complete script from spec §1 plus the
`Approval` effect, left for the host to implement. The example hosts
(`examples/*.js`, `examples/run-effect.ts`, `examples/checkers/checkers.js`)
run on the Rust runtime compiled to Wasm through the default entries
(`telos-js`, `telos-js/effect`; on Node the module is `target/wasm/telos.wasm`
from `mise run build:wasm`, else the committed `artifacts/telos.wasm`), with the
same API shape as the TypeScript reference below. `examples/run.js` prints:

```
main() = ((10, 11), (12, 13))
suspended on Approval.Wait("ship it")
ticket_review("ship it") = ((100, 101), true)
second resume rejected: This suspension token was already resumed; a token is one-shot
```

A larger example, a playable two-player checkers game whose rules and turn
flow are written in Telos, is in `examples/checkers/` (see its README):

```sh
node examples/checkers/checkers.js   # or: mise run checkers
```

## JavaScript entries

| Import | Engine | What |
|---|---|---|
| `telos-js` | Rust (Wasm) | `load`, `Program` (call, start, run, signature), values, `initTelos` |
| `telos-js/effect` | Rust (Wasm) | Effect API: `layerDefault` / `layer(bytes)`, scoped `load`, `run`, `runWith` |
| `telos-js/check` | Rust (Wasm) | Effect checker API: `check`, `requireVerified`, `loadChecked`; `telos-check` CLI |
| `telos-js/wasm` | Rust (Wasm) | the adapter alone (`TelosWasm.instantiate(bytes)`), no default module |
| `telos-js/wasm/node` | Rust (Wasm) | Node helpers: `readWasm`, `loadTelosWasm`, module paths |
| `telos-js/reference` | TypeScript | the reference interpreter (oracle), API below |
| `telos-js/reference/effect` | TypeScript | its Effect API |
| `telos-js/reference/check` | TypeScript | its checker; `telos-check --reference` |

**Loading the module.** On Node and Bun, `load` from `telos-js` and
`layerDefault` from `telos-js/effect` read the module on first use
(`$TELOS_WASM`, else `target/wasm/telos.wasm`, else `artifacts/telos.wasm`).
Browsers have no default module and no file system access: the package's
`#telos-wasm/default-module` import resolves to a stub under the `browser`
condition, so a bundle never includes `node:fs`. Give the module once:

```js
import { initTelos, load } from "telos-js";

await initTelos(fetch(wasmUrl));   // bytes, a WebAssembly.Module or a Response
const program = load(source);      // before initTelos: throws TelosWasmNotInitialized
```

With Effect, `layer(bytes)` works everywhere; `layerDefault` fails with
`TelosWasmUnavailable` in a browser before `initTelos`.

**Migrating from the TypeScript default.** Until now `telos-js`,
`telos-js/effect` and `telos-js/check` were the TypeScript interpreter. To
keep it, import the `telos-js/reference*` subpath instead. Moving to the
Rust default changes:

- `load` type-checks: a script the checker rejects (or cannot verify) throws
  `TelosWasmError` (a `TelosError` of kind `syntax`, `phase: "check"`), where
  the reference loaded it and failed at run time, if at all.
- `Signature` gains `name`; `Program` gains `effects`, `functions`,
  `diagnostics`, `open` and `dispose`; values add `RecordValue`, `Opaque` and
  `Option` variants (`some`, `none`). Runtime error messages come from the
  Rust runtime.
- Effect: `load` needs a `TelosWasm` service and a `Scope` (the program is
  freed when the scope closes), so existing code fails to type-check until
  it adds `Effect.scoped` and `Effect.provide(layerDefault)`. `runWith`
  takes `StartOptions` (`{ capabilities, limits }`) or, as before, a list of
  capabilities.
- Checker: diagnostics have the Rust shape (`phase`, `severity`
  `error`/`warning`/`note`, `code`, `message`, `line`, `col`, `rendered`)
  instead of `{ code, severity, loc }`; `check`/`loadChecked` need the
  `TelosWasm` service; `loadChecked` has no `allowIncomplete` (the Rust
  runtime never runs an incomplete program); `checkProgram`, `statusOf` and
  the diagnostic schemas are reference-only.

## Embedding API

The spec leaves the host API open (§13, "Embedding"). This API is only what
the prototype needed. `telos-js` (Rust) and `telos-js/reference` (TypeScript)
both have it; the examples below hold for both, except where noted:

```js
import { load, formatValue, UNIT } from "telos-js";

const program = load(source);          // parse, resolve declarations and infer requirements

program.call("main");                  // closed entry; returns the answer

let s = program.start("ticket_review", ["ship it"], { capabilities: ["Approval"] });
// s = { status: "suspended", request: { effect, op, args }, resume(answer), cancel() }
s = s.resume(true);                    // one-shot: a second resume() or cancel() throws
s.value;                               // when s.status === "done"

await program.run("ticket_review", ["ship it"], {
  Approval: { Wait: async (text) => true },
});

program.signature("ticket_review");    // { params, workflow, requirements: ["Approval"] }
```

Values crossing the boundary: `Int` is a JS `BigInt` (`10n`), `Bool` a
boolean, `String` a string, `Unit` the exported `UNIT`, tuples the exported
`Tuple`. `formatValue` prints a value in Telos syntax.

The signature keeps the JS field `workflow` for compatibility. It means
the requirement list is nonempty, not that a Telos call builds delayed work.
`call` requires a closed entry. `start` and `run` also accept closed entries.

Host checks implemented:

- `start()` compares the entry's declared or inferred requirements
  with the capabilities the host provides and rejects missing ones before
  any script code runs (§10, "Start").
- Each suspension is a one-shot token. Resuming or cancelling it a second
  time throws; so does completing it after cancellation (§10, "Complete").
- Host arguments and answers are checked against declared types when the
  type is `Int`, `Bool`, `String`, `Unit` or a tuple of those. Other types
  pass unchecked.

## Effect API

`telos-js/effect` exposes the same engine with typed failures. It is for
hosts written with Effect; the Promise API above does not require knowing
Effect. The Rust default needs a module (see [JavaScript entries](#javascript-entries));
the reference (`telos-js/reference/effect`) needs neither layer nor scope.

```ts
import * as Effect from "effect/Effect";
import * as Telos from "telos-js/effect";

const program = Effect.gen(function* () {
  const p = yield* Telos.load(source); // TelosSyntaxError | TelosRuntimeError
  yield* Telos.call(p, "main"); // TelosRuntimeError | TelosHostError
  return yield* Telos.run(p, "ticket_review", ["ship it"], {
    Approval: { Wait: (text) => Effect.succeed(true) }, // any Effect<unknown, E, R>
  }); // Effect<Value, TelosRuntimeError | TelosHostError | E, R>
}).pipe(Effect.scoped, Effect.provide(Telos.layerDefault));
```

- Failures are `Schema.TaggedError` classes (`TelosSyntaxError`,
  `TelosRuntimeError`, `TelosHostError`) with `message` (as `TelosError`),
  `reason` (without location) and optional `loc`; recover with
  `Effect.catchTag`. A handler's own failure `E` passes through unchanged.
- `Telos.run` treats the handler table's effects as the granted
  capabilities. `Telos.runWith(p, name, args, capabilities, answer)` answers
  every request with one function, for hosts that dispatch themselves.
- The execution is a scoped resource: on failure, defect or interruption a
  suspended execution is unwound.
- `Program#run` (Promise API) uses the same driver and keeps its old
  results: it rejects with a `TelosError`, or with the exact value a host
  function threw.

Telos effects and handlers are not mapped onto Effect services: the Telos
runtime interprets them with generators, so `call()` and `start()` stay
synchronous. Effect is used only at the host boundary. `oxlint.config.ts`
forbids `effect` imports in the core modules.

## Static checker

`telos-js/check` type-checks a script without running it, with the Rust
checker (`crates/telos-check`, the same one `load` runs):

```ts
import * as Check from "telos-js/check";

const report = yield* Check.check(source); // TelosSyntaxError only
// report.status: "verified" | "incomplete" | "rejected"
// report.diagnostics: { phase, severity, code, message, line, col, rendered }[]
const program = yield* Check.loadChecked(source); // + TelosTypeError
// provide Check.layerDefault (or Check.layer(bytes)); loadChecked also needs a Scope
```

`loadChecked` fails with `TelosTypeError` unless the report is `verified`.
The reference checker, `telos-js/reference/check`, has the same functions
over the TypeScript AST (diagnostics `{ code, severity, message, loc }`,
`loadChecked(source, { allowIncomplete: true })`); for it the checker is
opt-in and the reference `load` is unchanged. From the shell:

```sh
node src/check/cli.ts [--types] [--allow-incomplete] [--reference] FILE.telos...
# exit 0 verified, 1 rejected or syntax error, 2 incomplete, 64 usage
```

`incomplete` means some part could not be established statically; the
checker never counts it as verified. What the reference checker checks:
[src/check/COVERAGE.md](src/check/COVERAGE.md).

## Supported subset

| Area | Supported |
|---|---|
| Declarations | `effect E = \| Op(params) -> T`, `impl name(params) for E { ... }`, `machine name(params) for E { ... }`, `error Name` / `error Name(fields)`, `fn name(params) -> T { ... }` |
| Values | `Int` literals, strings without interpolation, `true`/`false`, `()`, tuples |
| Bindings | `let`, `mut`, assignment, `let _ = e`, shadowing; closures share `mut` locations |
| Expressions | blocks, `if`/`else if`/`else`, `match`, `+ - *`, comparisons, `==`/`!=`, `&&`/`\|\|`, unary `-`, direct calls, `fn(params) { ... }` closures, partial application with `_` |
| Effects | `E.Next` dispatches on selection. `E.Put` takes arguments; `E.Put(x)` dispatches now. An explicit receiver such as `store.Put` retains its identity. |
| Requirements | Optional result and independent `requires A \| B`, `requires {}` (closed) or omitted/`requires _` (infer) |
| Handlers | `expr with h(args) as name`; reusable configurations, fresh setup per install, live reference rebinding, nested defaults; literal, wildcard and binder clauses run outside the installation |
| Continuations | `Op with resume => ...`; resume once or discard the rest of the body |
| Failures | `NotFound(id)` raises a declared error; a bound error raises it again. `Err(e)` captures it without raising. Postfix `!` unwraps `Ok(v)` or propagates `Err(e)` (§8.2); clause patterns may match `Ok(p)`, `Err(p)`, error constructors and tuples |
| Patterns | `_`, binders, `Int`/`String`/`Bool` literals, `()`, tuples, constructors (`Ok`, `Err`, errors, machine states), alternatives `A \| B`, aliases `p as name` (§2.3.6); see [Patterns and match](#patterns-and-match) |
| Machines | §6.5 subset, see [Machines](#machines) |
| Host | Requirements not handled locally must be provided by the host |

### Direct calls and pipes

```telos
fn twice(body) { (body(), body()) }
fn double(n) { n * 2 }
fn draw() -> Int requires Counter { Counter.Next }
fn main() {
    draw() |> double <- twice() with counting_from(10)
}
```

With the counter from `examples/approval.telos`, this returns `(20, 22)`.
`|>` passes a value first; `<|` passes it last. Both evaluate the input before
the stage and allow one immediate `_` to choose a different slot. `->` and
`<-` pass a zero-argument closure first or last, delaying the entire chain
so far. These stages cannot have immediate holes. Parenthesize a factory
to pipe into its result: `x |> (make_stage())`.

The four pipes associate left below binary operators and above `with`.
Leading pipes and `with` continue the preceding line. Chained installations
group left: `body with a with b` installs `b` first. Use `with a as x`
to name an instance inside the body; `helper() with x` reuses it. A closure
captures explicit names but resolves defaults when called. Expired instances
fail on use. Use `fn() { ... }` to delay work, not a trailing block.

## Patterns and match

```telos
fn label(id) {
    match lookup(id) {
        Ok(name) => name
        Err(NotFound(_) as e) => describe(e)
        Err(_) => "Offline"
    }
}
```

- `match e { pattern => body ... }` evaluates `e` once and runs the first
  arm whose pattern matches, one arm per line. Arm bodies run in the
  enclosing body, so effects, host suspension, bare errors and `!` behave as
  anywhere else there. Guards (`if`) are not supported.
- `pattern as name` binds the whole matched value as well as the pattern's
  own binders. `as` binds tighter than `|`: `A | B as e` is `A | (B as e)`;
  write `(A | B) as e` to alias the whole alternative. Every alternative
  binds the same names, and a name bound twice in one pattern (including
  `Ok(x) as x`) is rejected. Aliases are allowed in `match` arms, machine
  state patterns and the argument components of impl and machine clauses;
  an operation pattern as a whole (`Withdraw(_) as op`) is rejected.
- Load-time checks for `match`: constructors exist with the right arity,
  no arm is unreachable, and the arms cover the families they name (`Bool`,
  `()`, tuples, `Ok`/`Err`, a machine's states). Without types, `Int` and
  `String` literals need a catch-all, and error sets are open: an error no
  arm names is a defect at runtime. Adding an alias never changes coverage.

## Machines

```telos
machine atm() for ATM {
    state =
        | Locked
        | Authenticated(account: Int)

    initial Locked

    Locked {
        Authenticate(pin) => {
            let account = Bank.Authenticate(pin)!
            Authenticated(account)
        }
        Withdraw(_) => NotAuthenticated
    }
    Authenticated(account) as s {
        Withdraw(amount) => {
            let receipt = Bank.Withdraw(account, amount)!
            (s, receipt)
        }
        Authenticate(_) => s
    }
    _, Logout => Locked
}
```

The whole example is `examples/atm.telos` (`node examples/run-atm.js`), which
writes the same clauses in paired form;
`examples/checkers/checkers.telos` keeps the playable checkers game's turn
flow (§6.5.1) in a machine, installed once for the whole game.

- **Forms.** External (`machine m(params) for E`) or inline
  (`effect = | Op ...`, which declares the effect `M` named after `m`).
  `state = | A | B(x: T)` declares private cases, visible only in the
  machine; `state = T` keeps an existing type (`Int`, `Bool`, tuples...).
  Setup lines (`let`, `mut`) and `initial` run once per installation,
  outside it.
- **Clauses** are `StatePattern, Op(patterns) => body`, or a group
  `StatePattern { Op(patterns) => body ... }` with one clause per line.
  A group expands in place to one paired clause per member, so dispatch,
  coverage and shadowing see exactly the paired form; groups and paired
  clauses mix freely, in source order. The group head's binders and alias
  are in scope in every member; a member may not rebind them. Groups do
  not nest and members take no state pattern. Alternatives
  (`A(p) | B(p, _)`) must bind the same names. The body's value is the next
  state, or `(next, reply)` when the operation answers something other than
  `Unit`. For a `Result` operation the reply is written plain and `Ok` is
  added; a bare error or `!` gives the caller `Err(e)` and keeps the old state.
- **Dispatch.** The first clause whose state and argument patterns match
  runs. The next state is committed only when the clause completes. A failure,
  defect, cancellation or abandoned continuation leaves the state unchanged;
  effects the clause already performed (host calls, writes to other
  handlers) are not undone. A clause may perform any effect, including host
  effects, and so may suspend.
- **Load-time checks.** Clauses name real operations, states and
  constructors with the right arity. Every operation has a clause, and with
  declared cases every `(state, operation)` pair has a clause that names the
  state or uses `_`. A clause that earlier catch-all clauses (irrefutable
  arguments and fields) already cover is unreachable and rejected. Clauses
  that refine arguments or fields with literals are not proven exhaustive: a
  request no clause matches is an invalid transition, reported at dispatch.
  With `state = T` only the dispatch check applies. `requires` bounds the
  clauses' requirements.
- **Instances.** Each installation is a fresh instance starting at `initial`.
  `with m() as a` names it; `body with a` shares it and its state.
- **Not supported:** `become`, `with resume` in clauses, generic machines,
  a request to the machine from inside its own running clause (a defect),
  typed checks of state payloads or replies, events and message protocols.

## Not implemented

In the TypeScript reference (`telos-js/reference`):

- **No type checking at load time.** The opt-in static checker
  (`telos-js/reference/check`, above) is separate from `load`. The load-time requirement analysis follows
  nominal effects through calls, both branches, recursion, known callbacks,
  partial applications, and handler setup and clauses. Explicit rows are
  checked upper bounds and are advertised even if not fully used. This is
  not row polymorphism: unknown callbacks, higher-order recursion, values
  passed through mutable cells or operation answers may hide dependencies.
  Use explicit bounds for such entries. Row errors are `TelosError`s of
  kind `runtime` at load time. Result annotations do not check Telos bodies.
- No exhaustiveness over types (only over the families patterns name), capture, ownership, lifetime,
  or affine checks; no automatic heap promotion effects. Missing `impl`
  clauses fail at dispatch.
- Records, `type` declarations, tagged unions outside machine states,
  `Option`, match guards, `?` propagation, `catch`, error unions as values
  (`BankError | NotAuthenticated` is accepted in signatures and ignored).
- `return`, `break`, `continue`, `loop`, `for`, `while`, `boundary`.
- String interpolation (`{` in a string is a syntax error).
- Generics, row spreads, callable type annotations, forwarding, projections,
  interface inclusion, inline/anonymous implementations, canonical implementations,
  generic implementation selection (§5.6).
- Static answer contracts for handlers and explicit request descriptions.
- Concurrency (`Task`, actors, selective waiting), cleanup obligations and
  resources (`File.open`), durability, journals and replay.
- Float, `/`, `%`. Int is an unbounded BigInt in this interpreter.

## Layout

```
src/errors.ts       TelosError and its kinds (syntax, runtime, host)
src/ast.ts          AST types
src/lexer.ts        tokens, with a newline flag used to end expressions
src/parser.ts       recursive descent parser to a plain-object AST
src/requirements.ts nominal requirement inference and explicit bounds
src/patterns.ts     pattern matching, binder checks, coverage (usefulness), match checks
src/machine.ts      machine checks (coverage, shadowing), transitions
src/interpreter.ts  generator-based evaluator, handler installation, resume
src/values.ts       runtime value classes and formatValue
src/execution.ts    one stepped workflow execution; host value checks
src/program.ts      Program: load, call, start, run, signature
src/reference.ts    reference JS entry ("telos-js/reference")
src/failures.ts     Effect tagged errors and TelosError -> failure mapping
src/driver.ts       Effect driver behind Telos.run and Program#run
src/effect.ts       reference Effect API ("telos-js/reference/effect")
src/check/          reference checker ("telos-js/reference/check"), the CLI, COVERAGE.md
src/index.ts        default JS entry ("telos-js", Rust in Wasm); src/index.js re-exports it
src/wasm/           the Wasm adapter: runtime.ts, effect.ts ("telos-js/effect"),
                    check.ts ("telos-js/check"), shared.ts (default instance),
                    module.node.ts / module.browser.ts (default module per platform)
examples/           approval.telos, run.js, run-effect.ts; atm.telos, run-atm.js;
                    checkers/ (game with its turn machine + host)
test/               node --test suites (*.test.js) and Vitest suites (*.test.ts)
repl/               browser REPL: engine, worker, page, build and loopback server
tree-sitter-telos/  Tree-sitter grammar (editor support; own package.json)
editors/zed/        Zed dev extension using that grammar; see editors/zed/README.md
```

### How suspension works

Every evaluation function is a JS generator. Dispatching an operation yields it up
the generator stack. A handler installation steps its body's generator by
hand: it answers requests addressed to it and yields the rest outward. A
request that leaves the outermost generator stops execution and goes to the
host as a suspension token. A suspended generator can be resumed only once,
which is what the spec's affine continuations need (§7). An explicit
`resume` continues stepping the same body generator from inside the clause.
