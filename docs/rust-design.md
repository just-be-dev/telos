# Rust implementation: crate boundaries and seams

Status: design note for the Rust rewrite, written with the first crate (`telos-core`).
Only `telos-core` exists. The other crates below are the planned boundaries, created by
the work that fills them, not ahead of it. Semantics come from `spec/` and, where the
spec is open, from the TypeScript reference in `src/`.

## Crate graph

```text
telos-syntax   -> telos-core
telos-check    -> telos-syntax, telos-core
telos-runtime  -> telos-syntax, telos-core
telos          -> telos-check, telos-runtime, telos-syntax, telos-core
telos-cli      -> telos            (native binary)
telos-wasm     -> telos            (wasm32 module)
JS adapter     -> telos-wasm       (TypeScript and Effect, loads the module)
```

Each line lists what a crate depends on. Every crate except `telos-cli`
builds for `wasm32-unknown-unknown`.

| Crate           | Owns                                                                                                     | Ports                                                                      |
| --------------- | -------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| `telos-core`    | `Source`, `Span`, `Position`, `Diagnostic`, `Code`, `Phase`, `Severity`, `TokenTable`/`Token`            | `src/errors.ts`, `check/diagnostics.ts`                                    |
| `telos-syntax`  | Lexer, AST with a `Span` on every node, parser returning the AST and its `Diagnostic`s                   | `src/lexer.ts`, `ast.ts`, `parser.ts`                                      |
| `telos-check`   | Load-time requirement analysis and the opt-in static checker                                             | `src/requirements.ts`, `src/check/`                                        |
| `telos-runtime` | Values, lowering to an explicit-frame form, the stack-safe interpreter, one-shot continuations, handlers | `interpreter.ts`, `machine.ts`, `patterns.ts`, `values.ts`, `execution.ts` |
| `telos`         | The host API: load, signatures, start, step, complete, cancel                                            | `src/program.ts`                                                           |
| `telos-cli`     | `telos run` and `telos check` with exit codes matching `src/check/cli.ts`                                | `src/check/cli.ts`, `examples/run.js`                                      |
| `telos-wasm`    | A wasm32 module exporting the host API over linear memory                                                | `src/driver.ts` (host loop moves to JS)                                    |
| JS adapter      | TypeScript/Effect package over `telos-wasm`, same surface as `telos-js` and `telos-js/effect`            | `src/index.ts`, `src/effect.ts`                                            |

`telos-runtime` does not depend on `telos-check`; the `telos` crate runs the
requirement analysis at load, as `load` does in TypeScript. The checker stays opt-in.

## Seams

1. **Source and diagnostics (exists).** Every phase reports `telos_core::Diagnostic`
   values about byte `Span`s in one `Source`. Adapters convert: the CLI renders them,
   the JS adapter builds `TelosError { kind: phase, reason: message, loc: { line, col } }`
   from `Diagnostic::js_location`, so JS callers see the TypeScript reference's columns.
   A span names no file yet; multi-module programs will need a source id in `Span` or
   alongside it.
2. **AST (next).** The contract between `telos-syntax` and both `telos-check` and
   `telos-runtime`. Land it first, with spans, so that the checker and the runtime can
   be written in parallel.
3. **Run protocol (spec §10, §10.6).** A run is heap data, never a live native or Wasm
   call stack. The host drives it with `step(budget)`, which returns done, failed (a
   `Diagnostic` or a declared error), suspended on requests each carrying a
   `telos_core::Token`, or out of budget. `complete(token, answer)` and
   `cancel(token)` consume the token through `TokenTable::take`, so duplicate and stale
   completions fail with `TokenError` (reported as `Phase::Host`). Answers are checked
   against the declared answer type before resuming, as `Execution.resume` does.
4. **Host values.** The value type that crosses the host boundary (Int, Bool, String,
   Unit, tuples, variants, opaque handles) belongs to `telos`, not to the runtime's
   internal representation, so the interpreter can change its layout freely.
5. **Wasm ABI.** `telos-wasm` exports plain functions over linear memory (allocate,
   load, start, step, complete, cancel, read result) and needs no wasm-bindgen, WASI or
   JS glue, as §10.6 asks of the baseline. The JS adapter owns memory views (reacquired
   after growth), passes tokens as `bigint` (`Token::to_bits`) and turns host requests
   into Effect services the way `src/driver.ts` does today.

## Stack safety

Telos calls, handler dispatch and continuation capture run on an explicit frame
stack owned by the run. A one-shot continuation moves the frames between the handler
and its delimiter out of the stack and moves them back on resume; consuming it twice is
an error. Suspension returns from `step` with no Rust frames left to resume, which is
what lets the same interpreter run natively and inside Wasm. The parser bounds nesting
depth and reports a diagnostic past the limit. Long loops and deep recursion are
limited by the step budget and a frame limit, never by the host stack.

## Open decisions

- **Unbounded `Int`.** The TypeScript reference uses `BigInt`. Choose between a small
  in-house bignum (add, sub, mul, compare, parse, print) and a crate such as
  `num-bigint`.
- **Diagnostic and value encoding across Wasm.** A hand-written JSON writer keeps the
  dependency count at zero; `serde` is the alternative once structures grow.
- **Bytecode or tree-walking over a lowered IR.** §10.6 proposes a register bytecode;
  parity with the TypeScript reference only needs an explicit-frame evaluator. Decide
  in `telos-runtime` before the host API is fixed.

## Parallel work after this foundation

1. `telos-syntax`: lexer, then AST and parser at parity with `src/parser.ts`, checked
   against the existing test corpus. The AST blocks items 2 and 3.
2. `telos-check`: requirements analysis, then the static checker (`src/check/COVERAGE.md`).
3. `telos-runtime`: values, the explicit-frame evaluator, handlers, machines, patterns.
4. A conformance runner that feeds the same programs and host answers to the
   TypeScript reference and to the Rust crates and diffs results and rendered
   diagnostics. It can start now against the TypeScript side.
5. After 3: `telos` host API, then `telos-cli` and `telos-wasm` with the JS adapter in
   parallel. The adapter can be written against the ABI before the module exists.
6. The README's "Not implemented" list, feature by feature, once parity holds.
