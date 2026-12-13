# telos-js

A prototype tree-walking interpreter for a small slice of the Telos draft
specification (working draft 0.1, 13 December 2026). Plain JavaScript ES
modules, no dependencies, no `eval`, no code generation.

It exists to make one vertical slice runnable: declaring effects and handlers,
building a workflow as a value, running it explicitly, letting the host answer
one operation, and enforcing one-shot resumption. It is not a reference
implementation, and choices that are not in the spec are prototype choices,
not proposals.

```sh
node examples/run.js   # or: npm run example
node --test            # or: npm test
```

Requires Node 20 or later (tested on Node 24).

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
node examples/checkers/checkers.js   # or: npm run checkers
```

## Embedding API

The spec leaves the host API open (§13, "Embedding"). This API is only what
the prototype needed:

```js
import { load, formatValue, UNIT } from "./src/index.js";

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
src/lexer.js        tokens, with a newline flag used to end expressions
src/parser.js       recursive descent parser to a plain-object AST
src/interpreter.js  generator-based evaluator, handler installation, resume
src/values.js       runtime value classes and formatValue
src/index.js        embedding API: load, call, start, run, signature
examples/           approval.telos and run.js; checkers/ (game + host)
test/               node --test suite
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
