# Concurrency in the implementation

How tasks, actors and `Wait` ([spec §9](../spec/09-concurrency.md)) behave today, and which parts of
that are provisional. The scheduler is `blood/runtime/scheduler.blood`; how it is built is in
[the runtime's notes](../blood/NOTES-runtime.md).

## Tasks

- **Turns.** Tasks share the heap, and one runs at a time. A step budget that runs out keeps the
  current task. Parking, yielding and ending do end its turn. The order is deterministic (§9.3).
- **Fork.** `Task.Fork` gives the child the eligible part of the parent's handler context. Handler
  lifetimes and shareability are checked before this (§9, §9.2), not by the scheduler.
- **Failure.** A child that fails cancels its siblings, and the scope gives that failure. A parent that is
  waiting for one of the cancelled siblings leaves the scope's callback at that join.
- **Host requests.** An unhandled operation parks its task, so several requests can be outstanding,
  one for each parked task. When the runtime cancels a task (a sibling failed), it reports the
  task's request as withdrawn and refuses a later answer.
- **Journals.** Tasks are named by path (`0`, `0.1`, `0.1.0`), from fork order, and operations by
  `run/<path of the parked task>/<that task's count>`. See [the journal](../blood/journal/README.md).

## Actors

`actor(implementation, f)` is provisional (§9.4). It opens a private scope, forks the owner task (path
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
cancellation) cancels the owner once the cleanup in `f` is over, and its own cleanup runs; a caller cancelled before
acceptance is withdrawn, after acceptance its reply is dropped (§9.4.2). The
checker types it like `f() given implementation` and rejects implementations with
explicit continuation clauses or completion clauses. Example:

```telos
actor(counter(0), fn {
    Task.scope(fn {
        let a = Task.Fork(fn {
            Counter.Increment
        })
        let b = Task.Fork(fn {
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

### Answering later

A clause that names its reply answers with it, now or in a later clause: `Take, reply => { waiting = [..waiting, reply] }` (§9.4.3).
[std/sync](../std/README.md#stdsync) has the common uses.

- **Reply or continuation.** An implementation that puts the name in its state means a reply. `blood/check/reply.blood` decides that
  from the syntax tree alone, before any types are known, and types the clause. `mut answers = []` can hold anything, so
  `answers = [..answers, run(k)]` counts too. Written `mut answers: List<Int> = []`, it doesn't.
- **What a reply is.** A partial application of the built-in `reply` to the caller's address, which is its task and the
  number of the decision it waits for. Task IDs aren't reused and each wait gets a new number, so a reply
  finds nobody once its caller was answered or cancelled. Calling it does what the end of a clause does for any other
  answer, and gives back whether somebody waited.
- **What the clause does.** Where a handler under `given` takes its continuation, the engine finds that an actor runs the clause. It
  takes the caller's address out of the frame that would have answered at the end, and binds the name to a reply with it.
- **Callers that never hear.** The mailbox keeps the addresses of those replies. When the actor stops, those still
  waiting are cancelled if the body failed or was left early (an `Err` as the body's value counts as a failure).
  Otherwise they end with `inactive-installation`. Only tasks forked into an outer scope can get here. When every
  task waits, the deadlock message names a call without an answer.
- **Cancellation.** The owner isn't told. It finds out when the reply answers `false`. A caller cancelled in the same
  turn as its reply drops the value, as it does with any answer. A `bracket` whose acquire is such a call then
  has nothing to release, which is what it does with any acquire that is cancelled. `std/sync`'s `within` takes a ticket
  first for that reason.
- **Where the checker stops a reply.** The capture analysis treats it like a task handle that belongs to the
  implementation. It may sit in the implementation's own `mut` state and in values it builds. Answers, other effects, outer state and
  tasks that outlive the clause are errors.

## Selective waiting

The host provider is provisional (§9.5). A prelude
effect is in scope unless the program declares its own `Wait`:

```telos
effect Wait =
    | Sleep(seconds: Int) -> Unit // seconds(n) is n, for now
    | Receive(source: String) -> String // a host-named message source
```

The built-in constructors `Effect<Wait>.Choose(list)` and
`Effect<Wait>.Map(request, f)` have the schematic signatures in §9.5.1.
`Effect.perform` of a choice flattens the tree depth-first in list order,
parks the task on one fresh decision and issues one host request per leaf, all
with the task's path. The host owns the clock and the message sources (decisions
1a and 3b): it answers a `Sleep` when the timer fires and a `Receive` with the next
message. The first answer settles the decision; its siblings are withdrawn at once
and a late answer to one is refused, so a losing `Receive`
consumes nothing. The winner's `Map` transforms then run in the task, innermost
first; losers' never run. Cancelling the task withdraws every leaf. Tie rule
(2a, §9.5.2 rule 2): `completeTogether(answers)` delivers answers in one scheduler check, for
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

## Not modelled yet

The owner-to-owner wait-cycle check (§9.4.2 liveness), fairness and preemption points for CPU-bound
loops (open in §9.3), and resource limits on queues.
