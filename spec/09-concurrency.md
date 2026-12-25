<!-- spec-nav:start -->
[Index](README.md) · Previous: [8. Expected errors and failure](08-errors.md) · Next: [10. Embedding contract (10–10.6)](10a-embedding-contract.md)
<!-- spec-nav:end -->

## 9. Structured concurrency and cleanup

**Core.** Each child task belongs to a scope. A scope cannot finish while its children are still running. Cancellation propagates to descendants. Task handles and borrowed resources must stay within their owning lifetimes.

```telos
fn dashboard(id) {
    file_logger("dashboard.log", fn {
        Task.scope(fn {
            let user = Task.Fork(fn {
                fetch_user(id)
            })
            let posts = Task.Fork(fn {
                fetch_posts(id)
            })

            (user.Join!, posts.Join!)
        })!
    })!
}
```

**Proposed execution rules**

1. The logger opens its file. The task scope starts inside the logger's lifetime.
2. Forking inherits eligible handlers whose lifetimes cover the task scope. This example assumes a shareable logger. Both children share the same logger instance. Their execution order follows §9.3.
3. Joining waits for a child and delivers its result. Normal scope exit waits for outstanding children, including those without an explicit join.
4. An uncaught child failure requests sibling cancellation. Failure or cancellation of the parent requests cancellation of all children. The scope waits for child cleanup before propagating the outcome.
5. After the scope exits, the logger can close its file. Resources acquired in one scope are released in reverse acquisition order.

**Core.** `Task.scope(fn(tasks) { ... })` exposes the same scope selected by `Task.Fork`. A child may capture a capability only if it permits sharing and remains valid for the entire owning task scope. Apply this check to explicit references and inherited defaults. A short-lived default required by a child causes rejection rather than silent fallback to an outer implementation.

**Core.** Only the task that opened a scope forks into it. Reject a child that captures the scope of its parent, by its name or by a `Task.Fork` whose enclosing `Task.scope` is outside the child. A child that needs children of its own opens a scope inside its callback.

```telos
Task.scope(fn(tasks) {
    tasks.Fork(fn {
        tasks.Fork(fn {
            fetch_user(id)
        })
        ()
    })
})!
```

Reject the inner fork. Write `Task.scope(fn(own) { own.Fork(...) })!` in the child instead.

A child may receive a permitted shareable implementation, but it cannot resume through its parent's control target. An implementation whose clauses capture or control the continuation needs a distinct child-local installation or a validated forwarding protocol such as the scoped actor (§9.4). Otherwise reject the fork.

`Task.Fork` starts a child with a zero-argument callback. The caller creates the closure and the child invokes it. Evaluating `handle.Join` waits for the child and delivers its answer. `Task.scope` is an ordinary scoped wrapper.

```telos
Task.scope(fn(tasks) {
    {
        {
            tasks.Fork(fn {
                db.Query("SELECT 1")
            })
            ()
        } given Postgres(url) as db
    }
})!
```

Reject the fork even though the handle is discarded. The database could close first. Move the database installation outside `Task.scope` or open a new task scope inside the database block. Sharing still requires a concurrency-safe implementation.

### 9.1 Expected child failures

**Core.** Starting a task and observing its outcome are separate operations. A fallible child exposes a result when `handle.Join` executes. Use `handle.Join!` to propagate that result. A scope accounts for unhandled child failures even when a handle is discarded. Writing `Task.scope(fn { ... })!` propagates the scope's outer result. Recover inside the child to prevent fail-fast sibling cancellation. Catching a join result cannot reverse cancellation already requested.

**Proposed.** A normal fork treats the outer `Err` returned by a child as a failed task. To keep an error as successful task data, add an explicit success layer. For example, a child returning `Ok((require_user(id)))` with declared outcome `Result<Result<User, LookupError>, Never>` succeeds with the inner lookup result. The task API for expressing a successful result-valued child ergonomically remains open.

For coincident failures, preserve all occurrences in a structured cause with separate concurrent and sequential branches. Ordinary recovery can inspect a primary expected error. A host-level exit report also preserves defects, cancellation and cleanup failures. Selecting a primary error and handling mixed causes remain open. Matching a result or a capturing block (§8.4) must never suppress a defect or cancellation.

### 9.2 Mutation across fibers

**Core.** Ordinary `mut` cells belong to one fiber. Reject access from a child, including read-only access through a closure, handler or promoted cell. A handler that captures an ordinary mutable variable inherits this restriction. In particular, the counter in §1 cannot be shared across fibers. Child fibers can create their own local variables.

Read a shareable snapshot before forking when the child needs only a value.

```telos
mut factor = 2
let snapshot = factor
fn multiply(a: Int, b: Int) -> Int requires _ {
    a * b
}
Task.scope(fn(tasks) {
    let child = tasks.Fork(fn {
        multiply(snapshot, 10)
    })
    factor = 3
    child.Join // 20
})!
```

For shared mutation, use explicit synchronized operations. The following example assumes a library atomic integer whose operations execute directly. Its increment is indivisible. The inner block waits for both tasks before the final read.

```telos
let count = Atomic.int(0)
{
    Task.scope(fn {
        Task.Fork(fn {
            count.increment()
        })
        Task.Fork(fn {
            count.increment()
        })
        ()
    })!
}
count.get() // 2 after successful completion
```

A synchronized reference remains effectful. Shareability and lifetime are separate checks. Merely storing an ordinary mutable reference in an immutable binding never authorizes concurrent access.

### 9.3 Deterministic scheduling

**Core.** Scheduling decisions depend on logical execution state and ordered host inputs. Neither wall-clock time slices, garbage collection pauses nor native thread races can silently choose the next script task. External completions, cancellation requests and timer events enter at defined logical delivery points. The relative order of competing events is part of the input. A durable host preserves that order and its delivery points. An in-memory host needs no journal.

**Proposed reference scheduler.** Use a FIFO ready queue. A fork appends the child and the parent continues. A yield appends the current task. A blocked or completed task leaves the queue. At a turn boundary, deliver pending host events in host sequence order and append newly runnable tasks. Break ties within one event by stable task creation order. A collection pause or an embedding API return for housekeeping preserves the current turn. Parallel implementations must preserve the same observable behavior.

For example, if two children each append a label to a shared deterministic test logger before yielding, their first labels follow fork order. If both first await an external reply, their labels can instead follow host completion order. The same delivered events must reproduce the same labels. Fairness for CPU-bound loops and the exact logical preemption points are open.

### 9.4 Scoped actors

**Core.** `actor` is a standard library wrapper for a scoped installer. One owner fiber runs the implementation. Callers share a scoped capability and use ordinary operation calls. The implementation's mutable state stays private to the owner.

```telos
effect Counter =
    | Increment -> Unit
    | Get -> Int

impl CountingFrom(initial: Int) for Counter {
    mut value = initial

    Increment => {
        value = value + 1
    }

    Get => value
}

fn example() {
    actor(CountingFrom(0), fn {
        Task.scope(fn {
            let a = Task.Fork(fn {
                Counter.Increment
            })
            let b = Task.Fork(fn {
                Counter.Increment
            })
            a.Join
            b.Join
            Counter.Get // 2
        })!
    })
}
```

The actor wrapper takes a configured implementation and an ordinary callback. The owner manages the installation for the callback’s lifetime. Each actor has its own identity and state. Using `expr given CountingFrom(0)` directly keeps state fiber-local.

Install the actor **outside** the task scope that shares it. The inner scope joins its children before the actor shuts down. Joining both children before reading ensures both increments have finished. A read before those joins could run first. To overlap work, fork a computation and keep its task handle. Forking schedules a caller and does not guarantee that its request has arrived.

#### 9.4.1 Installation and calls

1. Evaluate the installer expression once in the installing fiber. The wrapper owns a private structured lifetime for the service fiber. Run setup once on that fiber. The local service loop runs under the installed implementation. Once ready, expose a fresh forwarding capability and run the user's body on the installing fiber. On setup failure skip that body, unwind completed acquisitions and return the failure to the caller.
2. Evaluate arguments once at the call or explicit description site. At dispatch, resolve the receiver as in §5.6.1. If it selects the actor, submit the nominal operation and evaluated arguments to that owner, then suspend the caller for its typed reply. The runtime retains the caller's continuation on the caller's side. No public message, reply handle or instance-bound `Effect` is required.
3. Accept waiting callers in FIFO order of submission under §9.3. Each caller can have one outstanding synchronous call. Keep pending arguments with the blocked caller until acceptance. Execute one operation to completion before accepting another, including when the active operation suspends. Account for blocked callers and retained values under host limits.
4. Deliver the exact ordinary answer, including any optional or error layers, once. A declared `Err` is a reply. The caller decides whether to propagate it. Apply §9.1 if it becomes a child's outer failure. A call returning `Unit` also waits for completion.

The unit of serialization is **one operation**. Two callers can interleave a `Get` followed by a separate update. Put a read and its dependent write in one operation such as `Increment`. Serialization provides no rollback on failure. A slow operation delays all later calls to the same actor.

#### 9.4.2 Safety and lifetime

**Eligibility.** Start with installers that preserve the body's answer and supply ordinary returning operations (implicit-resumption clauses, §7). Require a checked installer contract establishing these properties, including for forwarded routes. Reject clauses that capture, discard or explicitly control the calling fiber's continuation. Reject unsupported installers even if their visible operation signatures match. The owner can suspend using its own local control context.

Check the installer captures and setup dependencies for use on the owner fiber. A private `mut` created during setup is legal. A captured parent `mut` is illegal. Check every argument and reply, including errors and nested captures, for safe transfer and retention in the destination fiber (§6.4). Reject references that could outlive their owners. Resolve implementation dependencies in the owner's installation environment. Callers supply no implicit access to their private handlers. The forwarding capability remains scoped under §9. Never export the owner's private implementation.

**Cancellation.** Order cancellation and acceptance by the scheduler. Before acceptance, withdraw a cancelled request without running its clause. After acceptance, cancellation of that caller alone abandons its reply. The owner finishes the operation unless the service itself is cancelled. Release unused results according to ownership rules. Never retry implicitly. Once accepted, a request must be safe to finish without borrowing from a departed caller.

**Shutdown.** On normal exit stop admission, finish any accepted work, close the loop, run owner cleanup once and join the owner before leaving the wrapper. On exceptional exit or cancellation stop admission, cancel outstanding work and wait for cleanup. An owner defect terminates the service, wakes waiting callers through structured cancellation and reports the defect through the wrapper. Preserve failures and cleanup causes under §9.1. The service loop must receive its stop signal before the wrapper waits for it.

**Liveness.** An owner cannot service a second request while waiting on the first. Reject an evident synchronous self-call through the same proxy. At runtime report a defect before adding a direct actor wait that closes a cycle of owner-to-owner calls. This check does not cover arbitrary dependencies through tasks or external resources.

To choose between task completion and a timeout, observe a forked call through §9.5. A timed-out observer leaves the task and its scope obligations intact. A submitted actor call cannot participate directly in this choice.

### 9.5 Selective waiting

**Core.** `Effect<Wait, A>` describes one synchronization request with answer `A`. Constructing it registers no wait (§5.9). `Effect.perform(request)` waits under the selected provider. An ordinary callback requiring `Wait` can make multiple calls and cannot stand in for a selectable request.

```telos
let short = Effect<Wait>.Sleep(seconds(1))
let long = Effect<Wait>.Sleep(seconds(5))
let either = Effect<Wait>.Choose([short, long])
Effect.perform(either)
```

Construction starts no timers and acquires no scheduler registrations. Each invocation resolves `Wait` once under §5.6.1 and starts a fresh selection. A relative timer starts at that invocation. All alternatives use the same logical start time. Reuse still requires reusable captures.

#### 9.5.1 Operations and composition

**Core contract.** The following signatures are schematic. Type parameters quantify over each operation. `Source<A>` denotes an opaque synchronization source internal to the provider. The notation introduces no general source-language facility for declaring generic methods or constructing sources.

```telos nofmt (not parseable yet)
effect Wait =
    | Offer<A>(source: Source<A>) -> A
    | Sleep(duration: Duration) -> Unit
    | Choose<A>(requests: List<Effect<Wait, A>>) -> A
    | Map<A, B>(request: Effect<Wait, A>, transform: fn(A) -> B) -> B
```

A primitive offer describes a possible transition, such as receiving one item or observing a task's completion. A library can expose a ready-to-bind operation or return a request hiding its source. A source preserves the authority, lifetime and usage restrictions of the resource. Only a provider implementing the synchronization contract may supply primitive offers. Keep provider-private payloads opaque under §5.9.1.

`Choose` offers all alternatives as one decision. Exactly one alternative commits on success. The empty choice has no winner and waits until cancelled. `Map` offers its underlying request, then applies its pure transform in the waiting fiber only if that branch wins. The transform receives the entire answer, including any option or error layers. A post-commit defect cannot reopen the choice. A losing transform never runs. Check retained values, captures and multiplicity throughout the request tree. Reject duplicate use of an affine endpoint even in distinct alternatives.

```telos
type Next =
    | Received(String)
    | TimedOut

fn next(incoming: Effect<Wait, String>) -> Effect<Wait, Next> {
    let message = Effect<Wait>.Map(incoming, Received)
    let delay = Effect<Wait>.Sleep(seconds(5))
    let timeout = Effect<Wait>.Map(delay, fn(unit) {
        TimedOut
    })
    Effect<Wait>.Choose([message, timeout])
}
```

`next` needs no `Wait` evidence. Invoking its result requires `Wait`. If the timer wins, the receive consumes nothing. If the receive wins, the timer cannot wake this invocation again. Another choice can include `next(incoming)` directly. Implementations interpret nested requests under the selected provider without invoking each child independently. Nested `Map` functions run from the winning leaf outward.

#### 9.5.2 Atomic selection

1. Give each invocation a distinct pending decision, including repeated invocations of identical descriptions. Each leaf offers a way to settle that decision. Registration and checking for readiness must prevent a lost wakeup.
2. Use §9.3 to order submissions, host deliveries and cancellations. For alternatives already enabled in the same check, prefer the first eligible leaf in depth-first list order. For that leaf prefer the oldest compatible pending partner. Skip withdrawn registrations. A decision cannot pair with itself. This tie rule makes no starvation guarantee.
3. Commit the resource transition, the selected answer and the winning branch as one indivisible action. For a rendezvous, both distinct decisions must still be pending. Transfer the value and settle both together or change neither. An unsuccessful candidate leaves other alternatives eligible.
4. All sibling registrations become ineffective at commitment. Remove them or safely invalidate them and reclaim their retained resources. Resume each caller through its own scheduler exactly once, subject to cancellation. Run no user mapping or continuation inside the atomic transition.
5. Cancellation before commitment withdraws the entire decision without consuming a resource. After commitment, ordinary task cancellation may interrupt delivery or subsequent code. Never roll back the transfer, select a replacement or leak an undelivered owned value. Preserve the cleanup rules of §7 and §9.

Selecting a completion observation neither starts nor cancels the observed task. Losing a wait on a task never discharges the scope's obligation to account for its failures (§9.1). A general effect request such as `Bank.Withdraw(100)` cannot be converted to a wait by wrapping it in a closure. The `Wait` interface carries a behavioral obligation beyond its signatures. Restrict installation to trusted providers, including deterministic test providers, until protocol conformance can be checked.

#### 9.5.3 Runtime boundary

**Core.** The scheduler provides one trusted synchronization entry point, `coordinate`, for atomic registration, settlement and conditional suspension. Each invocation owns a fresh one-shot decision. The scheduler owns parking, cancellation, wakeup and atomic publication. Trusted library providers interpret request trees and manage resource queues. Use this boundary for rendezvous, buffered communication, task completion, timers and scoped actor calls. Their public protocols remain library concerns.

The following signature describes the internal contract. Backends may specialize it while preserving the observable ordering and atomicity of §§9.3–9.5.2. `Coordination` authorizes restricted access to synchronization state for one serialized transition. Keep decisions and registration callbacks internal. The authority to stage changes expires at the end of the transition. Only a subsequent transition can settle a decision that remains pending.

```telos nofmt (not parseable yet)
coordinate<A>(register: fn(Decision<A>) -> Unit requires Coordination)
    -> A requires Scheduler
```

1. Prepare the request tree and its result transformations outside the transition. Nested alternatives share the root decision. Keep the current continuation with the scheduler. A decision identifies this invocation and grants no authority to run that continuation.
2. Within the transition, trusted provider code can read shared coordination state, stage writes, link an offer to a pending decision and stage settlement of pending decisions. Reads see staged changes. An offer carries its branch path so that a leaf can deliver its own answer type before the winning transformations run. A settlement invalidates all sibling links, including links staged earlier in this transition.
3. Publish state changes, settlements, the current caller's parking status and wakeups together. On an immediate result continue the current turn without also enqueuing the caller. Otherwise install the parked wait before another transition can observe the registrations. Append previously parked winners in deterministic order under §9.3. External deliveries and cancellation use the same mechanism with a nonblocking registration that must finish immediately.
4. Keep registration free of suspension, external effects, user callbacks and reentry. Validate resource limits before publication. A failed preparation discards all staged changes, including tentative wakeups. Once publication begins, finish it without interruption. Run winning transformations in the resuming fiber afterward.

A rendezvous needs one transition containing **both** settlements and the value transfer. A second independent settlement could lose to a timeout after the first succeeds. An actor call instead needs separate acceptance and reply transitions (§9.4). Cancellation can withdraw a queued call or abandon a reply after acceptance. It cannot retract the accepted work.

**Open.** Bound the cost of large choices, waiter cleanup and fan-out without exposing a half-published transition. The representation of sources remains internal.

### 9.6 Delegated tasks

**Proposed.** `Task.Delegate` makes a task without a body in the enclosing scope, and `tasks.Delegate` in a named one. Whoever has its resolver finishes it. This is what tasks need to wait for each other: a queue, a limit or an actor that answers later.

```telos
Task.scope(fn {
    let (answer, resolve) = Task.Delegate
    Task.Fork(fn {
        let _ = resolve(5)
    })
    answer.Join!
})!
```

`answer` is a `Task<Result<A, Abandoned>>` and stays in its scope like any handle. `resolve` is a `Resolver<A>`, an ordinary value that can go in a message, a list, a `mut`, another task or out of the scope. A resolver isn't a handler and has nothing to do with resolving a capability (§5.6.1).

1. The first call of a resolver decides. It gives `Ok(Delivered)` when the task took the value and `Ok(Cancelled)` when nobody waits for it any more. Every later call gives `Err(AlreadyResolved)`, also after `Ok(Cancelled)`, and changes nothing.
2. An `Err` is an answer like any other. `Join` hands it over, and no sibling is cancelled.
3. A scope doesn't wait for its delegated tasks. When the rest of it is done, or it is cancelled, those that nobody resolved are cancelled.
4. `resolve.Waiting` says whether a call would deliver its value. It is `false` as soon as the task's scope is cancelled or over. Nothing else runs between it and a call that directly follows.
5. When no other task can still resolve it, `Join` gives `Err(Abandoned)`, whether those tasks ended or let go of the resolver and went on. This is decided whenever every task waits. A task can still use what its code may read before it assigns it again, what an unfinished expression needs, and the settings and state of the implementations around it, with everything in those values. A closure or the body of a `given` counts with all that it uses. A call that an actor has yet to take counts as the actor's. Garbage collection never decides it (§9.3).

So the side that ends first decides: a scope that ends before the answer gives the resolver `Cancelled`, and a resolver that is gone before the answer gives the scope `Abandoned`. Two tasks that each wait for the other to resolve something are a deadlock, not abandoned.

The value given to a resolver may not depend on any scope (§6.4), since nothing tells which scope waits for it.

### 9.7 Acquiring and releasing

**Proposed.** `bracket(acquire, release, use)` holds a resource for the duration of `use`. It runs `acquire`, passes its answer to `use`, and passes the same answer to `release` when `use` ends, however it ends. Its result is that of `use`.

```telos
bracket(fn { Pool.Take }, fn(connection) { Pool.Return(connection) }, fn(connection) {
    Db.Query(connection, "SELECT 1")
})
```

**A started acquire always finishes, and then releases.** Only the acquire knows whether it holds something already, so a cancellation waits for it.

1. A cancellation that comes before `acquire` starts prevents it. One that comes while it runs waits until it ends. This holds however many steps the acquire takes, for the tasks it forks and for the actor calls it makes.
2. If `acquire` answers while a cancellation waits, skip `use`, run `release` once with the answer and unwind as cancelled. The outcome is the same whether the answer comes before the cancellation, after it or in the same check (§9.3).
3. An `acquire` that ends in any other way, with a failure, a defect or an early exit, has nothing to release. A waiting cancellation goes on from there. It is never lost.
4. A cancellation waits for a running `release` in the same way, also when the release acquires something itself.
5. Everything else that is cancelled unwinds meanwhile. If an acquire joins a task that is cancelled with it, no answer can come, so the acquire ends as cancelled. That goes for a delegated task (§9.6) of a cancelled scope too. One of the acquire's own scope whose resolver went with a cancelled task gives `Abandoned`, and the acquire goes on with that.

These rules hold for every cancellation: by the host, by the failure of a sibling (§9.1), or by a deadline.

**The host.** An acquire often waits for the host. After a cancellation its request stays pending, and the host still has to answer it. A host that can't, because its own work failed, says so. The acquire then ends there with nothing to release. The host has to undo its own part. A release can't be given up this way. It needs an answer, or the host abandons the run without cleanup (§10.4).

**Cost.** A cancellation takes as long as the acquires that are under way. That goes for deadlines and failing siblings too: a scope isn't left before a slow acquire of one of its children ends. Keep an acquire short, and do slow work that holds nothing in `use` or before `bracket`. A host that wants a limit puts it on the request.

### 9.8 Actors

**Proposed.** An `actor` keeps something for as long as its name is used: a room, a job queue, a cart. It takes one message at a time, and what it calls `state` is saved. In a program it is a task, on a host with places for it, such as Cloudflare's Durable Objects, it lives in one of those, and the program is the same.

```telos
actor Room(name: String) {
    message =
        | Say(who: String, text: String)
        | History -> List<String>

    state: { lines: List<String> } = { lines: [] }

    Say(who, text) => {
        state.lines = [..state.lines, "{who}: {text}"]
    }
    History => state.lines
}

fn greet(room: Room) -> List<String> requires Room {
    room.Say("ada", "hi")
    room.History
}

fn main() {
    greet(Room("lobby")) given Room
}
```

```ebnf
actor_declaration = [ "pub" ] "actor" upper [ "(" parameters ")" ] "{" messages { actor_item } { actor_clause } "}"
messages = "message" "=" operations
actor_item = "state" ":" type "=" expression | "given" implementation_operand "as" identifier | statement
actor_clause = operation [ "(" patterns ")" ] [ "," identifier ] "=>" expression
```

`actor` is a word only at the start of a declaration, and `message` and `state` are only at the start of theirs.

**Names.** The parameters are what an actor is called. `Room("lobby")` makes a value of the type `Room`, starts nothing, and is the same room wherever it is written. Equal parameters are the same actor. An actor without parameters is the only one of its kind, and its messages go to it by its name: `Jobs.Put(job)`.

**Messages.** An actor's messages are the operations of an effect with its name, so a function that sends one `requires` it, and a test can answer them with an `impl` or a `machine`.

1. A message without an answer is sent, and its sender goes on at once. One with an answer (`History -> List<String>`) is asked, and its sender waits.
2. An actor takes the messages of one sender in the order that they were sent, and finishes one before it takes the next. Waiting inside a clause holds up everybody else.
3. The clause's value is the answer. `Take, reply => ...` gives the answer later instead: `reply` is a resolver (§9.6), which the actor can keep.
4. If no answer can come any more, because the actor crashed, stopped or let go of the resolver, whoever asked stops with that defect. An answer of the type `Result<A, Abandoned>` says so to its sender instead, as `Err(Abandoned)`. Its clause still gives an `A`, and its resolver is a `Resolver<A>`. The other errors of such a `Result` are the actor's own.
5. Reject an actor that asks itself, which would wait for itself forever. It can send itself a message.

**State.** `state: T = first` is one value, which clauses read and assign, by field too. It is saved when a clause that assigns it is done, before the answer leaves. A `mut` beside it is not saved and starts anew with the actor, and so does everything in an actor without `state`. A saved record keeps the fields that it has in common with the type and gets the first value of the others. Any other saved value that no longer fits the type is a defect each time the actor starts, and it stays as it is.

The parameters, the messages, their answers and the state are data. Reject functions, resolvers and handles there. A resolver goes in a `mut`.

`given Nim as game` among the items holds a machine (§6.5) for as long as the actor lives. The machine's state is saved beside `state`.

**Time and the end.** `self.After(seconds, Message)` sends the actor that message later. The same message again replaces the first, and a different value makes it a different message. The timer is saved with the state. `self.Stop` ends the actor after this message and forgets its state and its timers. The next message with its name starts a new one. `self` is also the actor's own name, to send to others.

**Crashes.** A defect in a clause drops what the clause changed. What was saved before stays, whoever waits for an answer hears of it (rule 4), and the next message starts the actor again. There is nothing to supervise.

**Where it runs.** `body given Room` keeps every room in the program: each name runs on a task of its own, beside `body`, from its first message on. When `body` is done, the actors finish the messages that were sent, and pending timers are dropped. Their state goes with them, and a defect ends the program, as in any task. `body` can fail with `!`, and no other exit leaves it. If nothing in the program gives `Room`, the host runs it (docs/actors.md).

**Compared with `actor(implementation, f)`.** §9.4 shares one installation with the tasks of one scope. It has no name, saves nothing, and its clauses can't answer later.

<!-- spec-nav:start -->
[Index](README.md) · Previous: [8. Expected errors and failure](08-errors.md) · Next: [10. Embedding contract (10–10.6)](10a-embedding-contract.md)
<!-- spec-nav:end -->
