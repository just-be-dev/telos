# Concurrency in the implementation

How tasks, actors and `Wait` ([spec §9](../spec/09-concurrency.md)) behave today, and which parts of
that are provisional. The scheduler is `blood/runtime/scheduler.blood`; how it is built is in
[the runtime's notes](../blood/NOTES-runtime.md).

## Tasks

- **Turns.** Tasks share the heap, and one runs at a time. A step budget that runs out keeps the
  current task. Parking, yielding and ending do end its turn. The order is deterministic (§9.3).
- **Fork.** `Task.Fork` gives the child the eligible part of the parent's handler context. Handler
  lifetimes and shareability are checked before this (§9, §9.2), not by the scheduler. A task forks only
  into a scope that it opened itself, so the checker refuses one that captures its parent's scope, also by
  a closure that calls `Task.Fork`. It also refuses a child that asks an implementation of its parent whose clauses all
  take their continuation (`Op, k => ...`), since that is the parent's. Install it inside the child.
- **Continuations.** A clause can have a child task resume its continuation. The scopes, actors and resources that were
  open at the request are the child's from then on (§6.4.2, §7): it closes them, and a cancellation of it gets to
  them. Before that they belong to the task that runs the clause. The child can't leave what only its parent has open, so
  the checker refuses an `exit`, a `return`, a `?`, a `break` or a fork into a scope that goes out of a `given` whose
  implementation can do this (§7.1). Put the `boundary` inside the `given`, or give the value back and leave outside it.
  A child can also finish a release that a cancel, a failed sibling
  or a dropped continuation began. The child ends then, and its parent goes on from there.
- **Failure.** A child that fails cancels its siblings, and the scope gives that failure. A parent that is
  waiting for one of the cancelled siblings leaves the scope's callback at that join.
- **Host requests.** An unhandled operation parks its task, so several requests can be outstanding,
  one for each parked task. When the runtime cancels a task (a sibling failed), it reports the
  task's request as withdrawn and refuses a later answer.
- **Journals.** Tasks are named by path (`0`, `0.1`, `0.1.0`), from fork order, and operations by
  `run/<path of the parked task>/<that task's count>`. See [the journal](../blood/journal/README.md).

- **Resources.** `bracket(acquire, release, use)` finishes an acquire that began, whatever cancels its task, and then
  releases (§9.7). So a cancelled run, `timeout` in `std/schedule` and a scope whose child failed can still wait for the
  host to answer an acquire. That request isn't withdrawn. A host that can't answer it gives it up: `failed` in
  [`cancel`](wasm-protocol.md#operations), or `Execution.give_up` in Blood.

## Actors

`actor(implementation, f)` is provisional (§9.4). It opens a private scope, forks the owner task (path
`<installer>.0`), runs the implementation's setup there, then installs a
forwarding capability (innermost) and runs `f` on the installing task. A
forwarded operation is submitted to the owner's mailbox and the caller parks; the
owner's service loop runs one clause at a time, in arrival order, to completion,
and replies. Provisional result shape (the spec leaves it open): the wrapper
returns `f`'s value once the owner has finished queued calls, run its cleanup and
settled, as `f() given implementation` would (conformance case
[`concurrency/actor`](../conformance/extensions/cases/concurrency/actor.telos)). Rules: a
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
it and may outlive the wrapper, so the checker refuses such a task when it uses
the actor's effect, also when it's joined inside `f`. Open a scope inside `f` for
it. The runtime has a check of its own: a use of a stopped actor is a defect
(`inactive-installation`, "The actor serving E has stopped ...") raised at the
call, before any request reaches the host. A closure or `Effect<F>` returned from
`f` is not an escape: a nested function resolves its requirements where it is
invoked (§5.6.1), so it uses the caller's installation (or the host, if the
caller's checked row says so), never the stopped actor. `actor` is a reserved
prelude name, not a value.

## Selective waiting

The host provider is provisional (§9.5). A prelude
effect is in scope unless the program declares its own `Wait`:

```telos
effect Wait =
    | Sleep(seconds: Int) -> Unit // seconds(n) is n, for now
    | Receive(source: String) -> String // a host-named message source
```

The built-in constructors `Effect<Wait>.Choose(list)` and
`Effect<Wait>.Map(request, f)` have the schematic signatures in §9.5.1. No pattern names
them, so a `match` that looks into an `Effect<Wait>` request needs a catch-all arm.
`Effect.perform` of a choice flattens the tree depth-first in list order,
parks the task on one fresh decision and issues one host request per leaf, all
with the task's path. The host owns the clock and the message sources: it
answers a `Sleep` when the timer fires and a `Receive` with the next
message. The first answer settles the decision; its siblings are withdrawn at once
and a late answer to one is refused, so a losing `Receive`
consumes nothing. The winner's `Map` transforms then run in the task, innermost
first; losers' never run. Cancelling the task withdraws every leaf. Tie rule
(§9.5.2 rule 2): `completeTogether(answers)` delivers answers in one scheduler check, for
alternatives the host saw become ready at once; per decision, the delivered leaf
first in depth-first list order wins whatever order the batch lists them, the
rest are withdrawn; the batch is checked as a whole first. Answers delivered by
separate `complete` calls are separate checks: the first delivered wins, which is
the host's order, not list order. [`selective-waiting.telos`](../conformance/extensions/pending/concurrency/selective-waiting.telos)
is an example (host checks `receive-wins`, `timer-wins`).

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
