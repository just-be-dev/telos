<!-- spec-nav:start -->
[Index](README.md) · Previous: [6. Parameterized handlers (6.2–6.5)](06b-handler-lifetimes-and-machines.md) · Next: [8. Expected errors and failure](08-errors.md)
<!-- spec-nav:end -->

## 7. One-shot continuations

**Core.** A continuation represents the rest of one suspended execution up to its handler. It is affine. It may be resumed once or discarded. Moving it transfers the right to resume. Copying it, resuming it twice or using it after transfer is invalid.

**Proposed.** A normal clause returns the operation's result and resumes implicitly. An explicit clause takes responsibility for the continuation.

```text
impl fixed(value: Int) for Counter {
    Next with resume => {
        resume(value)
    }
}
```

For a result-preserving handler around a body returning `A`, an operation returning `T` gives the clause a continuation accepting `T` and producing `A` with the remaining effects. The clause itself must produce `A`. A handler that changes the answer type also needs a rule for normal body completion. The surface syntax for this rule is open.

Discarding a continuation must unwind its suspended scopes and run pending cleanup once. A scheduler may own a suspended computation while waiting for the host. Cancellation and completion must compete for the same one-shot right. A late completion cannot resume cancelled work. The API for transferring ownership out of a clause remains open.

### 7.1 Scoped control transfers

**Core.** Each invocation or loop has a fresh control target. Model transfers as non-resumable operations addressed to that target. The target handles its own transfers. Ordinary failure handlers and `retry` leave them alone. A compiler may use direct jumps when no intervening cleanup is required.

A `return` inside a callback finishes that invocation. It cannot return from the function that passed the callback. Likewise, `break` and `continue` can only target loops inside the same function.

The library exposes an explicit scoped exit through `boundary`. The callback's normal result and the argument to `exit` must agree.

```text
fn first_negative(numbers) {
    boundary(fn(exit) {
        List.each(numbers, fn(n) {
            if n < 0 {
                exit(Some(n))
            }
        })
        None
    })
}
```

Each `boundary` handles only its own exit. Invoking an outer exit unwinds through intervening boundaries. Abandon the remaining work, run cleanup once in nesting order and deliver the value to the target. An early transfer out of a task scope cancels and drains its children before leaving. A transfer within the scope leaves the scope active.

Targets are fiber-local. A callback that can transfer to an enclosing target must run on its owning fiber during the target's lifetime. Reject storage beyond that lifetime and transfer to a child fiber. Suspension and later resumption of the same live fiber are valid. A callback may run repeatedly before it exits. Each transfer abandons its own continuation.

### 7.2 Shared propagation semantics

**Core.** Both postfix operators evaluate the operand once, inspect one outer tag and yield its payload on success. The other branch has type `Never` and performs a typed, non-resumable transfer. Check both the operand and the destination even if the transfer appears unlikely. Neither operator adds a capability to the ambient effect row. Evaluating the operand still contributes its own requirements.

| Operator | Continue with | Transfer on | Destination and payload |
| --- | --- | --- | --- |
| `x?` for `Option<T>` | `v: T` from `Some(v)` | `None` | Lexical return target with `None` for `U?` or `Ok(None)` for `Result<U?, F>` |
| `x!` for `Result<T, E>` | `v: T` from `Ok(v)` | `Err(e)` | Active failure boundary accepting `E`, preserving occurrence `e` |

The payload type `T` may differ from the enclosing success type `U`. Absence uses the nearest function’s return target (§2.2). The compiler constructs the required absence value directly, independently of any implicit wrapping of ordinary returns. An explicit nested `fn` creates a fresh return target. The failure branch of `!` and a bare error target the same nearest failure boundary (§§8.1–8.4), including callback boundaries and local block `catch` recovery. Both paths honor cleanup, task draining and fiber ownership. Neither path creates a resumable continuation.

```text
fn lookup(id: Int) -> Result<User?, Unavailable> requires Users {
    let attempt = fn() { scoped(fn() {
        let user = Users.Find(id)!?
        Ok(Some(user))
    }) }
    retry(3, attempt)!
}
```

Assume the declarations of §8.1 and a scoped wrapper `scoped` that invokes its callback once and cleans up on every exit. Each attempt executes `Users.Find` once. On `Err(e)`, the callback captures the failure and `retry` may repeat the effect. The final `!` propagates any remaining failure. On `Ok(None)`, the callback returns `Ok(None)`. After cleanup, `retry` accepts this success and `lookup` forwards the absence. On `Ok(Some(user))`, the callback completes normally.

The meaning of each operator is fixed by its operand type and destination. No `impl` can redefine it. Absence is ordinary optional data, carries no error occurrence and does not by itself trigger failed-child cancellation. Converting it to a failure requires an explicit choice (§8.1).


<!-- spec-nav:start -->
[Index](README.md) · Previous: [6. Parameterized handlers (6.2–6.5)](06b-handler-lifetimes-and-machines.md) · Next: [8. Expected errors and failure](08-errors.md)
<!-- spec-nav:end -->
