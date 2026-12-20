<!-- spec-nav:start -->
[Index](README.md) · Previous: [10. Embedding contract (10.7)](10b-lowering-and-ssa.md) · Next: [11.5–11.6 Modules and dynamic loading](11b-modules.md)
<!-- spec-nav:end -->

## 11. Library and DSL boundary

**Core.** Ordinary functions, closures and handlers provide the initial tools for embedded DSLs. Custom grammars are deferred.

```telos
fn settings() {
    window("Settings", fn() {
        column(fn() {
            text("Preferences")
            button("Save", fn() {
                save()
            })
        })
    })
}
```

Here `window` and `column` decide when to invoke their body. `button` receives a callback that may run later. If the callback requires an effect, its invoker must provide that effect. A stored callback cannot retain a borrowed resource past its scope.

Candidate libraries include schedules, retries, timeouts, tracing, queues, streams and dependency composition. None requires a dedicated keyword in this draft.

### 11.1 Testing with scoped implementations

**Core library design.** A test is an ordinary function or closure. The runner supplies an isolated scope and installs implementations through scoped calls. A mock is a scoped `impl` that answers operations and checks expectations. The same scoping, effect selection, typed errors, cancellation and capture rules apply in tests and production. No testing keyword or global replacement of module bindings is needed.

**Core.** In an isolated test, every externally observable request and output within the harness contract must be accounted for. Unexpected operations on a strict mock fail at the call. An unmet expectation fails at scope exit. Expected errors remain typed results. Unexpected failures, including child failures during teardown, fail the test. Run cleanup even after a failed assertion and preserve the original failure as primary. Record the triggering step and outstanding obligations where possible.

### 11.2 Testing a component

**Core UI library design.** A component has an initial model, a deterministic update and a view. A transition can produce a new model and inspectable command descriptions. The interpreter that runs a command is separately testable against scoped implementations. A mounted component owns a task scope for commands and subscriptions. Disconnect it from message delivery before cancelling and joining its children.

| Harness | Inputs and observations | Work under test |
| --- | --- | --- |
| Story | Supply a model, send messages, inspect model and requests. | Exercise one component's transitions without rendering. Supply command outcomes explicitly. |
| Scene | Start from a fixture, interact through rendered controls, check visible output. | Exercise one view and its transitions. Supply command outcomes and simulate child events. |
| Play | Drive controls and check output on an in-memory host. | Run the component tree, command interpreters and subscriptions using the supplied implementations. |

A Scene or Play handle exposes neither direct message injection nor model access. Keep the types distinct even when sharing helper functions. A reusable case names props, optional initial state, setup and dependencies for tests and interactive previews. Cases obey the lifetimes of their contents. Test platform-specific input, accessibility and layout separately on the target host.

**Proposed API.** The counter starts at zero. Its delayed reset requests a one-second delay whose completion delivers the reset message. In the Story the test supplies the outcome. In the Play virtual time wakes the real command.

```telos
test("increment during a pending reset", fn() {
    story(Counter, fn(s) {
        s.send(ResetLater)
        let delay = s.pending(Effect<Clock>.Sleep(seconds(1)))
        s.keep_pending(delay)
        s.send(Add(1))
        assert(s.model() == 1)
        s.resolve(delay, ())
        assert(s.model() == 0)
    })
})

test("increment is wired to the button", fn() {
    scene(Counter, fn(s) {
        s.click(button("+"))
        s.expect(output()).text("1")
    })
})

test("reset waits for the full second", fn() {
    test_clock(fn(clock) {
        play(Counter, fn(app) {
            app.click(button("+"))
            app.click(button("Reset in 1 second"))
            clock.advance(milliseconds(999))
            app.expect(output()).text("1")
            clock.advance(milliseconds(1))
            app.expect(output()).text("0")
        })
    })
})
```

**Acknowledgement.** In Story and Scene, before a further action, acknowledge emitted events, outgoing messages and any interaction that delivered no message. A missing or ambiguous target is a lookup failure. Only an interaction with an identified target can be acknowledged as ignored. Resolve blocking commands and outstanding loads before another input unless the test explicitly allows overlap or the command policy permits it. Assertions may inspect the intermediate state. Permission to overlap leaves the obligation open.

Match each settlement to one pending invocation and check its declared outcome. Require disambiguation for identical requests. Reject duplicate settlement. At scope exit fail on outstanding requests, missing query answers or unacknowledged outputs, including work deliberately kept pending. A recorded cancellation can discharge its request. In Play, the runtime delivers outcomes. Check for late failures and leaked work after orderly shutdown. Long-lived subscriptions may remain active until unmount.

### 11.3 Time, exploration and replay

**Core runtime contract for tests.** Provide virtual time and deterministic scheduling controls to the test host. Settle before and after Play actions and before observations. Run ready tasks, deliveries and rendering until none can progress at the current instant. Leave future timers asleep. Advancing time visits deadlines in order and settles work at each deadline. Identify unfinished waits when completion is required. Bound execution and report exhaustion separately from successful settling.

**Core testing library design.** Support seeded generation of valid inputs and settlements, invariant checks after initialization and each transition, and shrinking that preserves causal prerequisites. Support bounded breadth-first exploration over a declared finite choice set, including alternative completion orders. Report a shortest failing sequence within that model. Merge states only when future behavior is equivalent, including pending work and delivery order. An exhausted search budget is inconclusive. Report the bounds of a passing search.

Vary only choices permitted by the runtime contract (§9 and §10.4). For example, vary external delivery or rendering opportunities while preserving specified task order. Record the initial case, inputs, external outcomes, scheduling choices and version information needed to reproduce the failure. Replay supplies recorded observations without repeating external writes. Sensitive or unsupported values require a host policy. Report any gap in replay coverage. Durability remains a host decision.

### 11.4 Typed expectations and commands

**Core library design.** A mock matching an `Effect<F, A>` accepts answers of type `A`. A UI command can pair the same description with a mapping from `A` to its message type. A heterogeneous command queue hides each entry's answer type while preserving the relationship between request and mapping. The mapping must satisfy the queue's capture, transfer and lifetime checks. A stored closure can prevent serialization even if the request is portable.

```telos
command(Effect<Clock>.Sleep(seconds(1)), fn() {
    Reset
})
```

Here executing `Sleep` returns `Unit`. The explicit zero-argument closure is the unit-specific library adapter. The Story in §11.2 supplies `()` and the component's own mapping produces `Reset`. For a fallible operation the mapping receives the full result, including any reified error. A strict mock for `Directory.Count` can return `Ok(3)` or a declared `Err`, and must reject `Ok(None)`.

**Core.** A pending invocation has a distinct identity and a scoped one-shot right, written `Pending<A>`. Matching a pending request must establish its answer index before exposing this right. Observing or allowing overlap borrows the right. Resolution consumes it. Two invocations with identical arguments have separate rights. Settlement and cancellation compete for the same right (§7). Reject statically visible reuse and guard asynchronous races at runtime. Dropping a handle never satisfies an outstanding test obligation.

A pending command may be a queue entry with a mapping. It need not suspend a fiber. If it does own suspended work, the runtime retains responsibility for cancellation, unwinding and cleanup. A public API for inspecting a sequence of suspended operations remains open.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [10. Embedding contract (10.7)](10b-lowering-and-ssa.md) · Next: [11.5–11.6 Modules and dynamic loading](11b-modules.md)
<!-- spec-nav:end -->
