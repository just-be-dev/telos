# Telos implementation status

## Feature ledger

Each row quotes an item from the prototype's "Not implemented" list
(`git show 41710c4:README.md`). The second column describes that prototype,
not the Rust implementation. Look up its `id` in
[`conformance/extensions/index.json`](../conformance/extensions/index.json)
to find the [acceptance cases](../conformance/extensions/README.md) for that
part of the spec.

Here's how to read the Rust results:

- **checked**: every acceptance case for the item passes, and the item has no pending
  program.
- **partial**: its cases pass or mostly pass, but some pending program or sub-feature
  is not a portable passing case yet, or some part is missing.
- **pending**: the construct is not in this implementation.

"Items" below counts the loads, runs and reports the runner compares, not cases.

| id                               | Original item (`41710c4`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Status      | Rust support and test coverage                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `load-time-checking`             | **No type checking at load time.** The opt-in static checker (`telos-js/check`, above) is separate from `load`. The load-time requirement analysis follows nominal effects through calls, both branches, recursion, known callbacks, partial applications, and handler setup and clauses. Explicit rows are checked upper bounds and are advertised even if not fully used. This is not row polymorphism: unknown callbacks, higher-order recursion, values passed through mutable cells or operation answers may hide dependencies. Use explicit bounds for such entries. Row errors are `TelosError`s of kind `runtime` at load time. Result annotations do not check Telos bodies. | **checked** | 2 positive and 5 negative cases, 21 items pass. `telos::load` runs the checker as a gate, refusing rejected and incomplete programs. What the checker cannot establish is reported `incomplete` ([`COVERAGE.md`](../crates/telos-check/COVERAGE.md)).                                                                                                                                                                                                                                                                                                                                                                                           |
| `coverage-ownership`             | No exhaustiveness over types (only over the families patterns name), capture, ownership, lifetime, or affine checks; no automatic heap promotion effects. Missing `impl` clauses fail at dispatch.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | **partial** | 4 positive and 6 negative cases, 21 items pass: coverage over `Option`, unions and impl clauses, one-shot continuations, instance lifetimes, `Heap` rows (a captured `mut`'s `Heap` is reported at the capture, naming the cell). One pending program, `ownership/heap-counter-aliases`: how a host grants `Heap` to an entry is unspecified in `telos-conformance/1`; it runs as host checks (the runtime discharges `Heap`, the host grants nothing, `(1, 2, 1)` also under forced collection and journaled): 2 pass. `Heap` escape is decided per frame without alias analysis; `List.each`/`List.map` callbacks count as finishing locally. |
| `data-and-errors`                | Records, `type` declarations, tagged unions outside machine states, `Option`, match guards, `?` propagation, `catch`, error unions as values (`BankError \| NotAuthenticated` is accepted in signatures and ignored).                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | **checked** | 27 cases (9 positive, 18 negative), 89 items pass: records, `type` unions, `Option`, guards (P1), `!`/`?`, `catch`, named and grouped error sets.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `control-transfers`              | `return`, `break`, `continue`, `loop`, `for`, `while`, `boundary`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | **partial** | 9 cases (3 positive, 6 negative), 36 items pass: `return`, `break`, `continue`, `loop`, `for`, `while`, `boundary`. The pending program `control/recursion-limit` needs a limit outcome that `telos-conformance/1` cannot express. It runs instead as host checks (`frame-limit` outcome, cleanup on limit): 2 pass.                                                                                                                                                                                                                                                                                                                            |
| `interpolation`                  | String interpolation (`{` in a string is a syntax error).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | **checked** | 4 cases (2 positive, 2 negative), 11 items pass. `"{name}"` and `"{a.b}"` only (P7).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `generics-rows-impls`            | Generics, row spreads, callable type annotations, forwarding, projections, interface inclusion, inline/anonymous implementations, canonical implementations, generic implementation selection (§5.6).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | **checked** | 17 cases (8 positive, 9 negative), 44 items pass: generics, callable annotations, row spreads, canonical implementations (a generic request resolves at the call under `requires {}`), implementation expressions, forwarding, projections, interface inclusion (a cycle is reported at its first declaration). See [Generics and rows](generics-and-rows.md).                                                                                                                                                                                                                                                                                  |
| `contracts-descriptions`         | Static answer contracts for handlers and explicit request descriptions.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | **checked** | 7 cases (2 positive, 5 negative), 21 items pass. The surface syntax (`return(pattern) =>`, `describe`) is provisional: [`docs/answer-contracts.md`](answer-contracts.md).                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `concurrency-cleanup-durability` | Concurrency (`Task`, actors, selective waiting), cleanup obligations and resources (`File.open`), durability, journals and replay.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | **partial** | 12 cases (5 positive, 7 negative), 40 items pass; 10 pending programs, all host-checked (29 scenarios pass). Sub-rows below.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `numerics`                       | Float, `/`, `%`. Int is an unbounded BigInt in this interpreter.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | **checked** | 6 cases (5 positive, 1 negative), 33 items pass: `Float`, `/`, `%`, arbitrary-precision `Int` (P9).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |

Sub-rows of `concurrency-cleanup-durability`, which mixes three features:

| Part                                           | Status      | Detail                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| ---------------------------------------------- | ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Concurrency: `Task`, actors, selective waiting | **partial** | `Task.scope`, `Task.Fork`, `Join`, actors and `Wait.Choose` run on one deterministic scheduler (`docs/rust-design.md`). `concurrency/task-scope`, `concurrency/actor` and `concurrency/per-task-handlers` pass, and so do seven negatives, each pinned to the diagnostic it must give: a child capturing a parent `mut`, outliving a capability or exiting through a parent `boundary`; a task handle or the scope escaping `Task.scope` (escape through a joined result is a checker test, not a case); a handler with `mut` state shared across tasks, inherited or `as c` (§9.2). The pending programs `fail-fast`, `scheduling-order` and `selective-waiting` need a multi-request host protocol that `telos-conformance/1` cannot express; they run as host checks (9 scenarios, all pass), and the Wasm module exposes that protocol provisionally (outstanding requests with task paths, withdrawals, answers delivered together). Not modelled: the wait-cycle check, fairness for CPU-bound loops, typed sources for `Wait`. |
| Cleanup obligations and resources              | **partial** | `bracket` (provisional, P4) is implemented and `cleanup/bracket` passes; `File.open` is a provisional library over `bracket` and a granted `File` effect. The four pending cleanup programs run as host checks on `telos-journal` and pass (9 scenarios: release after cancel, masked release, secondary cause, `File.open` open/close/fail/cancel). They are not portable `telos-conformance/1` cases.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Durability, journals, replay                   | **partial** | `telos-journal` implements journals, operation IDs, strict replay and recovery (P5). Journal format 2 records task IDs, answers delivered together and withdrawals. The three durability pending programs run as host checks and pass (11 scenarios: D1–D5, command in doubt, worker loss, collection independence), and `durability/deterministic-requests` passes as a case. Not in the WebAssembly module: `FileStore` is native only, and the JS adapter has no journal API.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |

## Provisional decisions

The Rust implementation and extension tests make a few choices the spec
leaves open. These may change. Each case lists the decisions it depends on
in its `note`. The IDs come from `conformance/extensions/index.json`:

| Decision | What                                                                                                                                                                  |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P1       | Guards in `match` and `catch` arms only; pure, infallible `Bool`                                                                                                      |
| P2       | Hard keywords `return break continue loop while in`; a transfer's value starts on the keyword's line                                                                  |
| P3       | Type-directed completion of §8.3.2, replacing the prototype's value-based `Ok` wrapping                                                                               |
| P4       | `bracket(acquire, release, use)` stands for the undecided cleanup primitive; release runs once after a successful acquire on every exit, in reverse acquisition order |
| P5       | Journal entries keyed by stable `op_id`; replay compares before dispatch                                                                                              |
| P6       | `List<T>` literals, `List.each`/`List.map`, `for x in` over `List` only                                                                                               |
| P7       | `"{name}"` or `"{a.b}"` only, `\{` escapes; `Int`, `Float`, `String`, `Bool` display                                                                                  |
| P9       | `Int` is arbitrary precision; `/` truncates toward zero, `%` takes the dividend's sign; `Float` is a finite binary64; a zero divisor or non-finite result is a defect |

The index defines no P8. Also provisional, outside that list: the spellings in
[`docs/answer-contracts.md`](answer-contracts.md) (completion clause, `describe`,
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
  [`COVERAGE.md`](../crates/telos-check/COVERAGE.md). `telos check --types` prints
  callable types without their rows, which hides `Heap`.
- **Not in the JS module:** journals and recovery.
- **CLI:** no flag for execution limits; `run` refuses `incomplete` programs.
- **REPL:** re-loads the whole session each input; host answers are limited to `Int`,
  `String`, `Bool`, `Unit`, tuples, `Ok`, `Err`.

## Spec versus prototype

The corpus in `conformance/cases` records what the TypeScript prototype does, not what
the spec requires. The Rust implementation follows the spec, so the two differ, and
the runner has two modes:

```sh
mise run conformance:rust -- --quiet           # reference mode: exits 1, 39 cases differ
mise run conformance:rust -- --spec --strict   # spec mode: reviewed overrides, exits 0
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

Use these checks to compare the Rust implementation with [working draft 0.1](../spec/README.md) and the prototype:

| Command                                           | What it checks                                                                       |
| ------------------------------------------------- | ------------------------------------------------------------------------------------ |
| `mise run check:rust`                             | Rust formatting, lint, tests, docs and the Wasm build                                |
| `mise run check`                                  | TypeScript, lint, JS tests, formatting, spec and REPL build                          |
| `mise run wasm:check -- --rebuild`                | Whether a fresh build matches the [committed module](../crates/telos-wasm/README.md) |
| `mise run conformance:rust -- --spec --strict`    | Spec cases with reviewed overrides                                                   |
| `mise run conformance:extensions -- --strict`     | Extension cases and host checks                                                      |
| `mise run conformance:extensions -- --feature ID` | One ledger row (see `--list-features`); add `--negative` or `--positive`             |
| `node conformance/extensions/check.ts --readme`   | Whether the index quotes the original feature list at `41710c4`                      |

Without `--spec`, the core runner compares against the prototype and
[exits 1 by design](#spec-versus-prototype). The [conformance guide](../conformance/README.md)
explains how to read the results.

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
[`crates/README.md`](../crates/README.md)). Nothing regenerates them, and the Rust
runtime is not an independent check on itself: a new expectation has to come from
the spec. The JavaScript test suites that used to run on the prototype now run on
the Wasm runtime.
