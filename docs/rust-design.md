# Rust implementation: crate boundaries and seams

The [Rust workspace](../crates/README.md) implements the language in
[`spec/`](../spec/README.md).

## Crate graph

```text
telos-ir       -> telos-core
telos-syntax   -> telos-ir, telos-core
telos-check    -> telos-syntax, telos-ir, telos-core
telos-runtime  -> telos-ir, telos-core
telos-embed    -> telos-runtime, telos-ir, telos-core
telos          -> telos-embed, telos-check, telos-runtime, telos-syntax, telos-ir, telos-core
telos-cli      -> telos, telos-check, telos-syntax, telos-core (native binary)
telos-journal  -> telos, telos-core
telos-wasm     -> telos, telos-check, telos-runtime, telos-syntax, telos-core
telos-conformance -> telos, telos-check, telos-syntax, telos-core, telos-journal
JS adapter     -> telos-wasm       (TypeScript and Effect, loads the module)
```

Each line lists what a crate depends on. Every crate except `telos-cli`
builds for `wasm32-unknown-unknown`.

| Crate               | Owns                                                                                                       |
| ------------------- | ---------------------------------------------------------------------------------------------------------- |
| `telos-core`        | `Source`, `Span`, `Position`, `Diagnostic`, `Code`, `Phase`, `Severity`, `TokenTable`/`Token`              |
| `telos-ir`          | The executable checked IR: the AST with a `Span` on every node, the checker's decisions, `CheckedProgram`  |
| `telos-syntax`      | Lexer, parser returning the AST (re-exported from `telos-ir`) and its `Diagnostic`s                        |
| `telos-check`       | Load-time requirement analysis, type checking and elaboration into a `CheckedProgram`                      |
| `telos-runtime`     | Values, lowering to an explicit-frame form, the stack-safe interpreter, one-shot continuations, handlers   |
| `telos-embed`       | The runtime-only host API: load an artifact or `CheckedProgram`; signatures, start, step, complete, cancel |
| `telos`             | The source host API: parse and check, then run through `telos-embed`; compile to artifacts                 |
| `telos-cli`         | `telos run` and `telos check`                                                                              |
| `telos-journal`     | Durable execution, replay and recovery                                                                     |
| `telos-conformance` | Portable cases and host checks                                                                             |
| `telos-wasm`        | A wasm32 module exporting the host API over linear memory                                                  |
| JS adapter          | TypeScript/Effect package over `telos-wasm`, same surface as `telos-js` and `telos-js/effect`              |

The compile side (`telos-syntax`, `telos-check`) and the runtime meet only in
`telos-ir`: the checker turns an admitted program into a `CheckedProgram`
(`telos_check::Loaded::into_checked`) and the runtime loads that
(`telos_runtime::Program::load_checked`). `telos-runtime` and `telos-embed`
depend on neither the parser nor the checker (`scripts/check-rust.sh` checks their
dependency closures); the `telos` crate runs both at load. A `CheckedProgram` can
also cross as bytes: `telos_ir::artifact` encodes it to a versioned, trusted
artifact that `telos-embed` loads without the compile side
([artifacts.md](artifacts.md)).

## Seams

1. **Source and diagnostics.** Every phase reports `telos_core::Diagnostic`
   values about byte `Span`s in one `Source`. Adapters convert: the CLI renders them,
   the JS adapter builds `TelosError { kind: phase, reason: message, loc: { line, col } }`
   from `Diagnostic::js_location`, so JS callers see UTF-16 columns.
   Spans identify offsets within a single source, not a file.
2. **Checked IR.** The parser produces the tree of `telos-ir`; the checker
   (`telos-check`) elaborates it (library linking, lifting, provision lists,
   members, canonical evidence, labels) and records its decisions (§8.3.2
   completions, §5.8.1 rows, each function's requirement row) in a
   `CheckedProgram`; the evaluator (`telos-runtime`) lowers that tree, spans
   included, to its node table. Agreeing on that program lets the two sides
   evolve independently. `telos_check::prepare` builds one without the gate,
   with the runtime's own completion rule, for runtime tests and the corpus.
3. **Run protocol (spec §10, §10.6).** A run is heap data, never a live native or Wasm
   call stack. The host drives it with `step(budget)`, which returns done, failed (a
   `Diagnostic` or a declared error), suspended on requests each carrying a
   `telos_core::Token`, or out of budget. `complete(token, answer)` and
   `cancel(token)` consume the token through `TokenTable::take`, so duplicate and stale
   completions fail with `TokenError` (reported as `Phase::Host`). Answers are checked
   against the declared answer type before resuming, as `Execution.resume` does.
4. **Host values.** The value type that crosses the host boundary (Int, Bool, String,
   Unit, tuples, variants, opaque handles) belongs to `telos-embed` (re-exported by
   `telos`), not to the runtime's
   internal representation, so the interpreter can change its layout freely.
5. **Wasm ABI.** `telos-wasm` exports plain functions over linear memory (allocate,
   load, start, step, complete, cancel, read result) and needs no wasm-bindgen, WASI or
   JS glue, as §10.6 asks of the baseline. The JS adapter owns memory views (reacquired
   after growth) and exposes the [Wasm protocol](../crates/telos-wasm/README.md)
   through TypeScript and Effect. Telos runs its own effect handlers in Rust.

## Stack safety

Telos calls, handler dispatch and continuation capture run on an explicit frame
stack owned by the run. A one-shot continuation moves the frames between the handler
and its delimiter out of the stack and moves them back on resume; consuming it twice is
an error. Suspension returns from `step` with no Rust frames left to resume, which is
what lets the same interpreter run natively and inside Wasm. The parser bounds nesting
depth and reports a diagnostic past the limit. Long loops and deep recursion are
limited by the step budget and a frame limit, never by the host stack.

## Concurrency (spec §9)

`telos_runtime::scheduler` holds the deterministic scheduling primitives, generic over
a per-task fiber `F` and a value type `R`; it does not evaluate anything. The first
`Task.scope` starts the scheduler with the running code as its root task.

- **Fibers.** Tasks share the heap. The running task keeps its stack, control
  register and handler state in `Machine`. The scheduler stores the other
  tasks' registers in parked fibers and swaps them at turn boundaries.
  A step budget running out
  keeps the current task (it is not a turn boundary); park, yield and exit end the turn
  and `next_turn` picks the next one.
- **Fork.** `Task.Fork` copies the eligible part of the parent's handler context into
  a fresh fiber whose stack starts with the child's callback frame; handler lifetimes
  and shareability are checked before this (§9, §9.2), not by the scheduler.
- **GC.** `Machine::collect` adds `Scheduler::for_each_root` to its roots: every live
  fiber (parked ones too) and every retained value (resumptions, unobserved exits,
  scope failures, mailbox submissions, posted answers).
- **Host requests.** An unhandled operation calls `park_current`; the `WaitKey` goes in
  the request next to its token, so several requests can be outstanding, one per
  parked task. `complete` posts `HostEvent::Complete`; `cancel(token)` posts
  `HostEvent::Cancel` for that task. A runtime-initiated cancellation (fail-fast)
  makes the key stale; the façade reports such requests as withdrawn and a later
  answer is refused (`take_refused`).
- **Journal.** `scheduler::TaskPath` renders and parses exactly like
  `telos_journal::TaskPath` (`0`, `0.1`, `0.1.0`), from fork order. Operation IDs
  are `run/<path of the parked task>/<that task's seq>`. `Run::take_issued` (and
  `Execution::take_issued`) list every request in issue order, withdrawn ones
  included, so `DurableRun` journals after each call into the execution (run,
  answer, batch, cancel) its new requests, then its withdrawals; replay makes the
  same calls at the same recorded points and so reproduces the same records, or
  stops with a divergence. A batch (`complete_together`) is one record with its
  delivered operations, checked on replay. Journal format `telos-journal/2`.
- **Actors and `Wait`.** An actor is a forked owner reading a mailbox
  (`Transition::receive` / `submit(.., reply = true)` / `Scheduler::reply`); `Wait`
  providers interpret request trees into one `coordinate()` transition, offering
  leaves depth-first. Timers are host events carrying the branch index.
- **`actor(implementation, f)` (implemented, provisional, §9.4).** A library
  wrapper (`actors.rs`): it opens a private scope, forks the owner task (path
  `<installer>.0`), runs the implementation's setup there, then installs a
  forwarding capability (innermost) and runs `f` on the installing task. A
  forwarded operation is submitted to the owner's mailbox and the caller parks; the
  owner's service loop runs one clause at a time, in arrival order, to completion,
  and replies. Provisional result shape (the spec leaves it open): the wrapper
  returns `f`'s value once the owner has finished queued calls, run its cleanup and
  settled, as `f() given implementation` would (conformance case
  `cases/concurrency/actor`). Rules: a
  setup failure is the wrapper's failure and `f` never runs; `f` returning makes the
  owner finish queued calls, then stop; leaving `f` early (failure, `out(...)`,
  cancellation) cancels the owner and its cleanup runs; a caller cancelled before
  acceptance is withdrawn, after acceptance its reply is dropped (§9.4.2). The
  checker types it like `f() given implementation` and rejects implementations with
  explicit continuation clauses or completion clauses. Example:

  ```telos
  actor(counter(0), fn() {
      Task.scope(fn() {
          let a = Task.Fork(fn() {
              Counter.Increment
          })
          let b = Task.Fork(fn() {
              Counter.Increment
          })
          a.Join
          b.Join
          Counter.Get
      })!
  })
  ```

  Capability scope (§9.4.2 "The forwarding capability remains scoped"): the
  forwarding capability has no name, so it can only escape by inheritance. A task
  forked from `f` into an outer scope (`tasks.Fork` on an enclosing scope) inherits
  it and may outlive the wrapper; once the actor stopped, its first use is a defect
  (`inactive-installation`, "The actor serving E has stopped ...") raised at the
  call, before any request reaches the host. A closure or `Effect<F>` returned from
  `f` is not an escape: a nested function resolves its requirements where it is
  invoked (§5.6.1), so it uses the caller's installation (or the host, if the
  caller's checked row says so), never the stopped actor. Not checked statically
  yet: rejecting the outer-scope fork at load time needs the child's requirement
  row in the capture analysis. `actor` is a reserved prelude name, not a value.

- **Selective waiting (implemented, provisional host provider, §9.5).** A prelude
  effect is in scope unless the program declares its own `Wait`
  (`telos_ir::prelude`, re-exported as `telos_syntax::prelude`):

  ```telos
  effect Wait =
      | Sleep(seconds: Int) -> Unit // seconds(n) is n, for now
      | Receive(source: String) -> String // a host-named message source
  ```

  The built-in constructors `Effect<Wait>.Choose(list)` and
  `Effect<Wait>.Map(request, f)` have the schematic signatures in §9.5.1.
  `Effect.perform` of a choice (`wait.rs`) flattens the tree depth-first in list order,
  parks the task on one fresh decision and issues one host request per leaf, all
  with the task's path. The host owns the clock and the message sources (decisions
  1a and 3b): it answers a `Sleep` when the timer fires and a `Receive` with the next
  message. The first answer settles the decision; its siblings are withdrawn at once
  (`take_withdrawn`) and a late answer to one is refused, so a losing `Receive`
  consumes nothing. The winner's `Map` transforms then run in the task, innermost
  first; losers' never run. Cancelling the task withdraws every leaf. Tie rule
  (2a, §9.5.2 rule 2): `Execution::complete_together(&[(token, answer)])` (and
  `Run::complete_together`) delivers answers in one scheduler check, for
  alternatives the host saw become ready at once; per decision, the delivered leaf
  first in depth-first list order wins whatever order the batch lists them, the
  rest are withdrawn; the batch is checked as a whole first. Answers delivered by
  separate `complete` calls are separate checks: the first delivered wins, which is
  the host's order, not list order. Example
  (`pending/concurrency/selective-waiting`, host checks `receive-wins`,
  `timer-wins`):

  ```telos
  fn next(incoming: Effect<Wait, String>) -> Effect<Wait, Next> {
      let message = Effect<Wait>.Map(incoming, Received)
      let timeout = Effect<Wait>.Map(Effect<Wait>.Sleep(seconds(5)), fn(unit) {
          TimedOut
      })
      Effect<Wait>.Choose([message, timeout])
  }
  ```

  Provisional, open: `Receive(String)` stands in for §9.5.1's `Offer<A>(Source<A>)`
  (no typed sources, channels or task-completion offers yet); `Duration` is an `Int`
  of seconds and there is no logical clock, so "all alternatives share a start time"
  is the host's business; the CLI answers only the first outstanding leaf; an
  installed `Wait` implementation cannot serve a choice (a runtime defect, not yet a
  checker error, §9.5.2); journaled runs record leaves like other requests, a lost
  leaf as a withdrawal, and answers delivered together as one batch naming the
  winners, which replay recomputes and checks.

Not modelled yet: the owner-to-owner wait-cycle check (§9.4.2 liveness), fairness and
preemption points for CPU-bound loops (open in §9.3), and resource limits on queues.
