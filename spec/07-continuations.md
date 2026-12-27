<!-- spec-nav:start -->
[Index](README.md) · Previous: [6. Parameterized handlers (6.2–6.5)](06b-handler-lifetimes-and-machines.md) · Next: [8. Expected errors and failure](08-errors.md)
<!-- spec-nav:end -->

## 7. One-shot continuations

**Core.** A continuation represents the rest of one suspended execution up to its handler. It is affine. It may be resumed once or discarded. Moving it transfers the right to resume. Copying it, resuming it twice or using it after transfer is invalid.

**Core.** The clause head determines who resumes the suspended computation.
For an operation returning `T` inside a result-preserving handler whose body
returns `A`, the three forms have these contracts.

| Clause | Expected body type | Behavior |
| --- | --- | --- |
| `Next => value` | `T` | Supply the operation result and resume implicitly once on success. |
| `Next, k => body` | `A` | Bind the one-shot continuation as `k`. The clause supplies the handled answer. |
| `Next, _ => body` | `A` | Discard the continuation without binding it. The clause supplies the handled answer. |

The name after the comma is local to the clause body. `resume` is an ordinary
identifier. Calling `k(value)` consumes the continuation, supplies a `T` at the
operation site and returns the resumed computation's answer `A` with its remaining
effects. Neither explicit form inserts a resumption on any path. A named continuation
still owned on exit is discarded. The wildcard gives up the right to resume
on entry. Both forms obey the same cleanup and borrowing rules.

```telos
impl Fixed(value: Int) for Counter {
    Next => value
}

impl AddOne for Counter {
    Next, resume => {
        let answer = resume(10)
        answer + 1
    }
}

impl Stop for Counter {
    Next, _ => 7
}
```

For the body `(Counter.Next * 2)`, `given Fixed(10)` yields `20`.
Replacing the ordinary clause with `Next, k => k(value)` gives the same result.
With `given AddOne`, the multiplication yields `20` and the clause returns `21`.
With `given Stop`, the multiplication never runs and the result is `7`.
The last two implementations require an integer answer (§6.1.8).

A handler that changes the answer type also needs a rule for normal body completion. The surface syntax for this rule is open.

**Core.** Write `B` for the handled body's type and `A` for the handler's answer. The normal completion clause maps `B` to `A`. For a result-preserving handler it is the identity. It runs in the environment immediately outside the installation. The answer of an operation clause goes directly to the installation's destination and bypasses that conversion. Calling `k(value)` is not a tail call: the resumed computation's answer returns to the clause, which continues from there. Resumption reinstalls the handler and the intervening context, so a later operation in the resumed body captures a new continuation. A handler's answer type stays private to its installation. The same `fn roll() -> Int requires Random` can run under a handler whose answer is `Int` or one whose answer is `String`.

Discarding a continuation must unwind its suspended scopes and run pending cleanup once. A resumed or transferred continuation is no longer owned by the clause. Closing a resumed path keeps the installation's outer resource owner alive until the original handler invocation finishes. Cleanup belongs to one owner at a time, including during cancellation. A scheduler may own a suspended computation while waiting for the host. Cancellation and completion must compete for the same one-shot right. A late completion cannot resume cancelled work. The API for transferring ownership out of a clause remains open.

### 7.1 Scoped control transfers

**Core.** Each invocation or loop has a fresh control target. Model transfers as non-resumable operations addressed to that target. The target handles its own transfers. Ordinary failure handlers and `retry` leave them alone. A compiler may use direct jumps when no intervening cleanup is required.

A `return` inside a callback finishes that invocation. It cannot return from the function that passed the callback. Likewise, `break` and `continue` can only target loops inside the same function.

The library exposes an explicit scoped exit through `boundary`. The callback's normal result and the argument to `exit` must agree.

```telos
fn first_negative(numbers) {
    boundary(fn(exit) {
        List.each(numbers, fn(n) {
            n < 0 ? {
                exit(Some(n))
            }
        })
        None
    })
}
```

Each `boundary` handles only its own exit. Invoking an outer exit unwinds through intervening boundaries. Abandon the remaining work, run cleanup once in nesting order and deliver the value to the target. An early transfer out of a task scope cancels and drains its children before leaving. A transfer within the scope leaves the scope active.

Targets are fiber-local. A callback that can transfer to an enclosing target must run on its owning fiber during the target's lifetime. Reject storage beyond that lifetime and transfer to a child fiber. Suspension and later resumption of the same live fiber are valid. A callback may run repeatedly before it exits. Each transfer abandons its own continuation.

A clause may hand its continuation to a child fiber, which then runs the rest of the handled body. A target inside the body goes along. A target outside the installation stays with the parent. When a clause of the installed implementation can hand on its continuation, reject every transfer from the body, or from a clause that serves it, to a target outside the installation. That goes for an `exit`, `return`, `?`, `break` and `continue`, and for a fork into a scope outside. An error is no such transfer: it fails the child.

A child may also finish cleanup that its parent began, when a release makes a request and the clause hands the rest of that release to the child. Run the release once. If a discard, a cancellation or the failure of another child began it, then end the child and its siblings, abandon the clause that forked it, and go on with that in the parent.

### 7.2 Shared propagation semantics

**Core.** Both postfix operators evaluate the operand once, inspect one outer tag and yield its payload on success. The other branch has type `Never` and performs a typed, non-resumable transfer. Check both the operand and the destination even if the transfer appears unlikely. Neither operator adds a capability to the ambient effect row. Evaluating the operand still contributes its own requirements.

| Operator | Continue with | Transfer on | Destination and payload |
| --- | --- | --- | --- |
| `x?` for `Option<T>` | `v: T` from `Some(v)` | `None` | Lexical return target with `None` for `U?` or `Ok(None)` for `Result<U?, F>` |
| `x!` for `Result<T, E>` | `v: T` from `Ok(v)` | `Err(e)` | Active failure boundary accepting `E`, preserving occurrence `e` |

The payload type `T` may differ from the enclosing success type `U`. Absence uses the nearest function’s return target (§2.2). The compiler constructs the required absence value directly, independently of any implicit wrapping of ordinary returns. An explicit nested `fn` creates a fresh return target. The failure branch of `!` and a bare error target the same nearest failure boundary (§§8.1–8.4), including callback boundaries and capturing blocks. Both paths honor cleanup, task draining and fiber ownership. Neither path creates a resumable continuation.

```telos
fn lookup(id: Int) -> Result<User?, Unavailable> requires Users {
    let attempt = fn {
        scoped(fn {
            let user = Users.Find(id)!?
            Ok(Some(user))
        })
    }
    retry(3, attempt)!
}
```

Assume the declarations of §8.1 and a scoped wrapper `scoped` that invokes its callback once and cleans up on every exit. Each attempt executes `Users.Find` once. On `Err(e)`, the callback captures the failure and `retry` may repeat the effect. The final `!` propagates any remaining failure. On `Ok(None)`, the callback returns `Ok(None)`. After cleanup, `retry` accepts this success and `lookup` forwards the absence. On `Ok(Some(user))`, the callback completes normally.

The meaning of each operator is fixed by its operand type and destination. No `impl` can redefine it. Absence is ordinary optional data, carries no error occurrence and does not by itself trigger failed-child cancellation. Converting it to a failure requires an explicit choice (§8.1).


<!-- spec-nav:start -->
[Index](README.md) · Previous: [6. Parameterized handlers (6.2–6.5)](06b-handler-lifetimes-and-machines.md) · Next: [8. Expected errors and failure](08-errors.md)
<!-- spec-nav:end -->
