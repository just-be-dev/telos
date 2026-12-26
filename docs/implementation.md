# Telos implementation status

## Feature ledger

The ledger describes the implementation in `blood/`. Its first table has the features from the
README at `41710c4`. Look up an `id` in
[`conformance/extensions/index.json`](../conformance/extensions/index.json)
to find what it stands for and the [acceptance cases](../conformance/extensions/README.md) for that
part of the spec. `mise run conformance:extensions --list-features` counts the cases of each.

Here's how to read the results:

- **checked**: every acceptance case for the item passes, and the item has no pending
  program.
- **partial**: its cases pass or mostly pass, but some pending program or sub-feature
  is not a portable passing case yet, or some part is missing.
- **pending**: the construct is not in this implementation.

| id                               | Status      | Support and test coverage                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| -------------------------------- | ----------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `load-time-checking`             | **checked** | Loading a program runs the checker as a gate, refusing rejected and incomplete programs. What the checker cannot establish is reported `incomplete` ([checker coverage](checker-coverage.md)).                                                                                                                                                                                                                                                            |
| `coverage-ownership`             | **partial** | Coverage over `Option`, unions and impl clauses, one-shot continuations, instance lifetimes, captured local mutation and escape diagnostics. One pending program, `ownership/state-counter-aliases`: explicit state implementations, checked under forced collection and journaling (`(1, 2, 1)`). Mutable captures are checked for frame-local use; escaping mutable captures are rejected. `List.each`/`List.map` callbacks count as finishing locally. |
| `data-and-errors`                | **checked** | Records, `type` unions, `Option`, guards (P1), `!`/`?`, capturing blocks, named and grouped error sets.                                                                                                                                                                                                                                                                                                                                                   |
| `control-transfers`              | **partial** | `return`, `break`, `continue`, `loop`, `for`, `while`, `boundary`. The pending program `control/recursion-limit` needs a limit outcome that `telos-conformance/1` cannot express. It runs instead as host checks (`frame-limit` outcome, cleanup on limit).                                                                                                                                                                                               |
| `interpolation`                  | **checked** | `"{name}"` and `"{a.b}"` only (P7), of any type with a `Display` (§2.3.11).                                                                                                                                                                                                                                                                                                                                                                               |
| `generics-rows-impls`            | **checked** | Effect parameters (§5.6.7), generics, callable annotations, row spreads, canonical implementations (a generic request resolves at the call under `requires {}`), implementation expressions, forwarding, projections, interface inclusion (a cycle is reported at its first declaration). See [Generics and rows](generics-and-rows.md).                                                                                                                  |
| `contracts-descriptions`         | **checked** | The completion clause (`return(pattern) =>`) is provisional: [`docs/answer-contracts.md`](answer-contracts.md).                                                                                                                                                                                                                                                                                                                                           |
| `concurrency-cleanup-durability` | **partial** | The pending programs are all host-checked. Sub-rows below.                                                                                                                                                                                                                                                                                                                                                                                                |
| `numerics`                       | **checked** | `Float`, `/`, `%`, arbitrary-precision `Int` (P9).                                                                                                                                                                                                                                                                                                                                                                                                        |

Sub-rows of `concurrency-cleanup-durability`, which mixes three features:

| Part                                           | Status      | Detail                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| ---------------------------------------------- | ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Concurrency: `Task`, actors, selective waiting | **partial** | `Task.scope`, `Task.Fork`, `Join`, actors and `Wait.Choose` run on one deterministic scheduler ([concurrency](concurrency.md)). `concurrency/task-scope`, `concurrency/actor` and `concurrency/per-task-handlers` pass, and so do the negatives, each pinned to the diagnostic it must give: a child capturing a parent `mut`, outliving a capability or exiting through a parent `boundary`; a task handle or the scope escaping `Task.scope` (escape through a joined result is a checker test, not a case); a handler with `mut` state shared across tasks, inherited or `as c` (§9.2). The pending programs `fail-fast`, `scheduling-order` and `selective-waiting` need a multi-request host protocol that `telos-conformance/1` cannot express; they run as host checks, and the Wasm module exposes that protocol provisionally (outstanding requests with task paths, withdrawals, answers delivered together). Not modelled: the wait-cycle check, fairness for CPU-bound loops, typed sources for `Wait`. |
| Cleanup obligations and resources              | **partial** | `bracket` (provisional, P4) is implemented and `cleanup/bracket` passes; `File.open` is a provisional library over `bracket` and a granted `File` effect. The four pending cleanup programs run as host checks on the journal and pass (release after cancel, masked release, secondary cause, `File.open` open/close/fail/cancel). They are not portable `telos-conformance/1` cases.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Durability, journals, replay                   | **partial** | [`blood/journal`](../blood/journal/README.md) implements journals, operation IDs, strict replay and recovery (P5). Journal format 2 records task IDs, answers delivered together and withdrawals. The three durability pending programs run as host checks and pass (D1–D5, command in doubt, worker loss, collection independence), and `durability/deterministic-requests` passes as a case. Not in the WebAssembly module: it is native, and JavaScript hosts have [one of their own](compiled-js.md#durable-runs).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |

Features specified after `41710c4` are entries marked `added` in the index:

| id                 | Feature                                                                                                                                                                                          | Status      | Support and test coverage                                                                                                                                                                                                                                                                                                                                                                             |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ----------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `indexed-lists`    | Indexed lists (§5.3.1, decision 20): `List.filled`, `List.get`, `xs[i]` and assignment to indexed places.                                                                                        | **checked** | Construction, reads and writes in and out of range, nested and mixed `.f`/`[i]` places, value semantics, evaluation order and the late root read, a failed nested write seen by cleanup, static rejections and syntax errors. `examples/checkers` keeps its board in `List<List<Piece?>>`. Rationale: [indexed lists](indexed-lists.md).                                                              |
| `ranges`           | Integer ranges (§2.3.7, proposed): `a..b` values of type `Range`, lazy `for`, range patterns with set-based coverage, ranges at the host boundary.                                               | **checked** | Inclusive and empty ranges, equality by bounds, precedence, bounds past 64 bits, patterns with `\|`, `as`, tuples, guards and partial overlaps, bounds evaluated once in order, `break`/`continue`/`return` and suspension inside a range loop, range arguments and answers, static rejections and syntax errors. `examples/ranges.telos` runs natively and through Wasm. Guide: [ranges](ranges.md). |
| `list-spread`      | List spread and patterns (§2.3.10, decision 20): `[..xs, x]`, `[]`, `[a, b]`, `[first, ..rest]`, `[a, .., z]`.                                                                                   | **checked** | Spreads in any place and order, exact and open lengths, both ends, nested, guarded and aliased patterns, coverage by length, growth that no other holder sees, static rejections. Small matches and programs are tried exhaustively in `blood/matches` and `blood/growing`. Guide: [indexed lists](indexed-lists.md#putting-lists-together-and-taking-them-apart).                                    |
| `iteration-views`  | Traversal views (§2.3.8, proposed): `Range.by`, `reversed` of a range or a `Range.by` view, `String.scalars` by Unicode scalar value, the bare-`String` `for` rejection, `List.length` (§5.3.1). | **checked** | Partial final steps, empty and single-item views, reversed stepped views ending on the last item, bounds past 64 bits, ASCII, multi-byte and combining scalars, views as values, invalid steps as defects at the call, bounds and step evaluated once in order, suspension inside view loops, static rejections. Native and Wasm agree through the protocol transcript.                               |
| `string-functions` | Functions of `String` (§2.3.12, proposed): `String.length`, `String.find`, `String.slice`, `String.split`, `String.join`.                                                                        | **checked** | Multi-byte and combining scalars, positions outside the text and past 64 bits, separators that overlap or are empty, function values, static rejections.                                                                                                                                                                                                                                              |

Also marked `added`, and **checked**: `modules`, `iteration-evidence`, `effect-declarations`,
`trailing-closures`, `type-alternatives` and `sized-integers`.

## Provisional decisions

The implementation and extension tests make a few choices the spec
leaves open. These may change. Each case lists the decisions it depends on
in its `note`. The IDs come from `conformance/extensions/index.json`:

| Decision | What                                                                                                                                                                  |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P1       | Guards in `match` arms only; pure, infallible `Bool`                                                                                                                  |
| P2       | Hard keywords `return break continue loop while in`; a transfer's value starts on the keyword's line                                                                  |
| P3       | Type-directed completion of §8.3.2                                                                                                                                    |
| P4       | `bracket(acquire, release, use)` stands for the undecided cleanup primitive; release runs once after a successful acquire on every exit, in reverse acquisition order |
| P5       | Journal entries keyed by stable `op_id`; replay compares before dispatch                                                                                              |
| P6       | `List<T>` literals, `List.each`/`List.map` (`for` follows §2.2: any source with `Iterate` evidence)                                                                   |
| P7       | `"{name}"` or `"{a.b}"` only, `\{` escapes; any type with a `Display` (§2.3.11)                                                                                       |
| P9       | `Int` is arbitrary precision; `/` truncates toward zero, `%` takes the dividend's sign; `Float` is a finite binary64; a zero divisor or non-finite result is a defect |

The index defines no P8. Also provisional, outside that list: the spelling of the
[completion clause](answer-contracts.md), `Effect<F>` and request patterns (§5.9),
`File.open`, and the Wasm ABI (`telos_abi_version` is `5`).

## Known gaps

- **Provision composition (§3.4.4):** single-implementation `given`, direct braced lists
  with left-to-right configuration, last-wins replacement and dependency-ordered
  installation, and scoped aliases/rebinding are supported. Instances of one generic
  effect with distinct keys can share a list; entries whose keys inference cannot tell
  apart are rejected. Reusable provision values, spreads and overlapping effect
  projections are not implemented yet; use explicit parentheses for nested scopes.

- **Concurrency is provisional** (see the ledger): the multi-request host protocol is
  not part of `telos-conformance/1`, and `Wait` has no logical clock or typed sources.
- **Checker limits.** Some programs report `incomplete` and are refused (`given` over a
  generic value, errors matched where no error set is known, failures in a clause with a
  continuation); local mutation escape checking is conservative (per frame, no alias
  analysis). Full lists:
  [checker coverage](checker-coverage.md). `telos check --types` prints
  callable types without their rows, which hides inferred effects.
- **In the spec, but refused here:** an effect that includes two operations of one name
  (§5.6.5), more than one spread in an implementation (§6.1.2), an implementation
  expression with parameters that captures a local (§6.1.7), and a type parameter as the
  error set of a `Result` (§5).
- **CLI:** no flag for execution limits; `run` refuses `incomplete` programs.
- **REPL:** re-loads the whole session each input.

## Conformance

`mise run conformance` runs the portable cases on the implementation in `blood/`.
The core cases keep the expectations recorded from the snapshot at `41710c4`;
where those differ from the language specification, the runner applies a
[reviewed override](../conformance/spec/README.md).

The [conformance guide](../conformance/README.md) explains how to read the results.
