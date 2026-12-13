# telos-js

A prototype tree-walking interpreter for a small slice of the Telos draft
specification (working draft 0.1, 13 December 2026). Strict TypeScript, run
directly by Node's type stripping (no build step), no `eval`, no code
generation. The interpreter core has no dependencies; the host boundary also
offers an [Effect](https://effect.website) v4 API.

It exists to make one vertical slice runnable: declaring effects and handlers,
building a workflow as a value, running it explicitly, letting the host answer
one operation, and enforcing one-shot resumption. It is not a reference
implementation, and choices that are not in the spec are prototype choices,
not proposals.

```sh
mise install                  # bun 1.4.3 + node 24.18.1, then bun install
mise run check                # typecheck (tsrs + Effect diagnostics), lint, tests, format check
mise run example              # examples/run.js, plain JS API
mise run example:effect       # examples/run-effect.ts, Effect API
```

Without mise: `bun install`, then `bun run typecheck`, `bun run lint`,
`bun run test`, `bun run format:check`. `bun run test` runs the Vitest
suites (`test/**/*.test.ts`, Effect API) and then the original `node --test`
suites (`test/**/*.test.js`), which import the package as plain JavaScript.

Requires Node 22.18 or later, which loads `.ts` files without flags (tested
on Node 24). JavaScript code imports the package name `telos-js` (or
`src/index.js`, a one-line re-export kept for code that imports it by path).

## Example

`examples/approval.telos` is the complete script from spec §1 plus the
`Approval` effect declared in §10.1, left for the host to implement.
`examples/run.js` prints:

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

## Embedding API

The spec leaves the host API open (§13, "Embedding"). This API is only what
the prototype needed:

```js
import { load, formatValue, UNIT } from "telos-js";

const program = load(source);          // parse + declarations; throws TelosError (kind "syntax")

program.call("main");                  // eager entry; returns the answer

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

Host checks implemented:

- `start()` compares the entry's declared requirement row (`Effect<A, R>`)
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
Effect.

```ts
import * as Effect from "effect/Effect";
import * as Telos from "telos-js/effect";

const program = Effect.gen(function* () {
  const p = yield* Telos.load(source); // TelosSyntaxError | TelosRuntimeError
  yield* Telos.call(p, "main"); // TelosRuntimeError | TelosHostError
  return yield* Telos.run(p, "ticket_review", ["ship it"], {
    Approval: { Wait: (text) => Effect.succeed(true) }, // any Effect<unknown, E, R>
  }); // Effect<Value, TelosRuntimeError | TelosHostError | E, R>
});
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

## Supported subset

| Area | Supported |
|---|---|
| Declarations | `effect E = \| Op(params) -> T`, `impl name(params) for E { ... }`, `fn name(params) -> T { ... }` |
| Values | `Int` literals, strings without interpolation, `true`/`false`, `()`, tuples |
| Bindings | `let`, `mut`, assignment, `let _ = e`, shadowing; closures share `mut` locations |
| Expressions | blocks, `if`/`else if`/`else`, `+ - *`, comparisons, `==`/`!=`, `&&`/`\|\|`, unary `-`, calls, `fn(params) { ... }` closures, trailing blocks `f(x) { ... }` and `f(x) { a => ... }` |
| Effects | `E.Op` / `E.Op(args)` build requests; `run` executes an effect value, a request or a nullary closure, one layer at a time |
| Workflows | A `fn` declared `-> Effect<...>` is a workflow constructor: arguments are evaluated at the call, the body at each `run` |
| Handlers | Installation via `run h(args) { body }` or `run h(args, work)`; state initialized once per installation; clauses with literal, `_` and binder patterns matched in source order; zero- or one-parameter bodies (installation references such as `first.Next`); clauses run outside their installation; nested installations shadow |
| Continuations | `Op with resume => ...`; `resume` may be called at most once; not calling it discards the rest of the body and its answer becomes the installation's answer |
| Host | operations with no installation in scope are sent to the host if the entry is a workflow |

Runtime checks that stand in for static rules (each is a compile-time
rejection in the spec, here a runtime error when reached):

- An eager function (any named `fn` not declared `-> Effect<...>`) runs with
  a closed requirement row, so performing an operation it does not handle
  itself fails, even when the caller has an installation.
- An intermediate statement whose value is an effect value or request is an
  implicit discard and fails (§3.3).
- Calling an effect value like a function fails with "use run" (§3.3).
- An installation reference used after its scope ends fails.

## Not implemented

- **No type checking or inference.** Type annotations are parsed and kept
  only to classify functions (eager versus `Effect`) and to check host
  values. Ill-typed programs run until a primitive operation fails. There is
  no exhaustiveness, usefulness, capture, lifetime or affine checking.
- **No requirement inference.** An unannotated named `fn` is treated as
  eager with a closed row. The spec infers this; here a function needing
  outer handlers must declare `-> Effect<...>`.
- Records, `type` declarations, tagged unions, `Option`/`Result`, `match`,
  `!`/`?` propagation, `error` declarations, `catch`.
- `return`, `break`, `continue`, `loop`, `for`, `while`, `boundary`.
- Partial application with `_`, pipelines `|>`.
- String interpolation. The spec's examples write `"Rolled {n}"`, but the
  draft does not define it, so `{` inside a string is a syntax error.
- Generics, row spreads, `requires`, forwarding, projections, interface
  inclusion, implementation expressions, named/canonical implementations,
  generic implementation selection (§5.6).
- Answer-changing handlers (the spec leaves their syntax open).
- Concurrency (`Task`, actors, selective waiting), cleanup obligations and
  resources (`File.open`), durability, journals and replay.
- Float, `/`, `%`. Int is an unbounded BigInt; the spec leaves numeric
  widths and overflow open.
- Unparenthesized `run a + 1` is rejected; the spec asks for parentheses
  but does not say what the unparenthesized form means.

## Layout

```
src/errors.ts       TelosError and its kinds (syntax, runtime, host)
src/ast.ts          AST types
src/lexer.ts        tokens, with a newline flag used to end expressions
src/parser.ts       recursive descent parser to a plain-object AST
src/interpreter.ts  generator-based evaluator, handler installation, resume
src/values.ts       runtime value classes and formatValue
src/execution.ts    one stepped workflow execution; host value checks
src/program.ts      Program: load, call, start, run, signature
src/index.ts        public JS entry ("telos-js"); src/index.js re-exports it
src/failures.ts     Effect tagged errors and TelosError -> failure mapping
src/driver.ts       Effect driver behind Telos.run and Program#run
src/effect.ts       Effect API ("telos-js/effect")
examples/           approval.telos, run.js, run-effect.ts; checkers/ (game + host)
test/               node --test suites (*.test.js) and Vitest suites (*.test.ts)
tree-sitter-telos/  Tree-sitter grammar for this subset (editor support; own package.json)
editors/zed/        Zed dev extension using that grammar; see editors/zed/README.md
```

### How suspension works

Every evaluation function is a JS generator. `run` on a request yields it up
the generator stack. A handler installation steps its body's generator by
hand: it answers requests addressed to it and yields the rest outward. A
request that leaves the outermost generator stops execution and goes to the
host as a suspension token. A suspended generator can be resumed only once,
which is what the spec's affine continuations need (§7). An explicit
`resume` continues stepping the same body generator from inside the clause.
