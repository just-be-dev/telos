# telos-js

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
`Approval` effect, left for the host to implement.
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
| Expressions | blocks, `if`/`else if`/`else`, `+ - *`, comparisons, `==`/`!=`, `&&`/`\|\|`, unary `-`, direct calls, `fn(params) { ... }` closures, partial application with `_` |
| Effects | `E.Next` dispatches on selection. `E.Put` takes arguments; `E.Put(x)` dispatches now. An explicit receiver such as `store.Put` retains its identity. |
| Requirements | Optional result and independent `requires A \| B`, `requires {}` (closed) or omitted/`requires _` (infer) |
| Handlers | `expr with h(args) as name`; reusable configurations, fresh setup per install, live reference rebinding, nested defaults; literal, wildcard and binder clauses run outside the installation |
| Continuations | `Op with resume => ...`; resume once or discard the rest of the body |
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

## Not implemented

- **No general type checker.** The load-time requirement analysis follows
  nominal effects through calls, both branches, recursion, known callbacks,
  partial applications, and handler setup and clauses. Explicit rows are
  checked upper bounds and are advertised even if not fully used. This is
  not row polymorphism: unknown callbacks, higher-order recursion, values
  passed through mutable cells or operation answers may hide dependencies.
  Use explicit bounds for such entries. Row errors are `TelosError`s of
  kind `runtime` at load time. Result annotations do not check Telos bodies.
- No static exhaustiveness, capture, ownership, lifetime, or affine checks;
  no automatic heap promotion effects. Missing clauses fail at dispatch.
- Records, `type` declarations, tagged unions, `Option`/`Result`, `match`,
  `!`/`?` propagation, `error` declarations, `catch`.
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
