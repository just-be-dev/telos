<!-- spec-nav:start -->
[Index](README.md) · Previous: [10. Embedding contract (10–10.6)](10a-embedding-contract.md) · Next: [11. Library and DSL boundary](11-library-and-dsl.md)
<!-- spec-nav:end -->

### 10.7 Continuation-based SSA

**Scope of the compiler model.** Section 10.7 illustrates one possible realization of §3.4. Its specific handler representations and instructions apply within that model only. Conformance depends on the observable selection, control, lifetime and cleanup rules.

**Adopted compiler architecture.** Both backends consume a shared, typed intermediate representation (IR) in static single assignment form (SSA). Each value has one definition. Each basic block is a named local continuation with typed parameters. A transfer supplies arguments for those parameters. A loop revisits the same block with new arguments. No runtime continuation object is required for the loop.

The compiler preserves the source semantics in §§2–9. The notation below is internal. It introduces no new surface syntax or public binary format.

| Stage | Information retained | Main work |
| --- | --- | --- |
| Typed high-level IR | Lexical regions, source locations, error kinds, effect identities, scoped captures | Resolve control targets, check callback arguments, elaborate `?`, `!` and capturing blocks, check lifetimes |
| Continuation-based SSA | Typed values, local destinations, calls, prompts, ordered operations and cleanup edges | Verify, inline, specialize handlers, eliminate private cells and classify transfers |
| Lowered execution IR | Resume labels, frame layouts, GC roots, unwind obligations and logical operation sites | Choose direct calls or resumable frames and emit bytecode or Wasm |

**Four distinct entities**

| Entity | Example | Rule |
| --- | --- | --- |
| SSA value | `%n` | Its definition dominates every ordinary use. Values include closures and capability references. |
| Static continuation | `^next(n: Int)` | Typed destination within a function. Cannot be stored as ordinary data. |
| Function | `@double` | Invoked with values and logical result destinations. A closure may be reusable or affine according to its captures. |
| Prompt | `p` | A fresh dynamic delimiter for an installation or control target. Its lifetime bounds transfers to that invocation. |

A captured continuation is an affine **value**. It owns the dynamic path from a suspension site to a matching prompt. A block label identifies code. It cannot identify a particular recursive invocation, retain its live values or own its pending cleanup.

#### 10.7.1 Example — local control flow

```text
fn @abs(%x: Int) -> ^ret(Int) {
  ^entry():
    %negative = lt %x, 0
    branch %negative ^negate() ^done(%x)
  ^negate():
    %n = neg %x
    jump ^done(%n)
  ^done(%value: Int):
    jump ^ret(%value)
}
```

The local join receives exactly one integer from either predecessor. `^ret` is a distinguished destination supplied by the caller. It can lower to an ordinary return instruction. The illustrative arithmetic uses the language's numeric rules. A branch or jump cannot silently bypass a scope with cleanup obligations.

#### 10.7.2 Example — results and failure

```telos
fn name(id: Int) -> Result<String, LookupError> requires Users {
    (require_user(id)!).name
}
```

The graph represents a direct call with evidence for `Users`. The caller supplies arguments and evidence at invocation. The success and error destinations receive the corresponding result payloads.

```text
fn @name(%id: Int) -> Result<^ok(String), ^err(LookupError)> requires Users {
  ^entry():
    call @require_user(%id) ok ^found err ^err
  ^found(%user: User):
    %name = field %user, name
    jump ^ok(%name)
}
```

The error edge can forward directly here because there is no intervening handler or cleanup. For `let r = (require_user(id))`, both edges instead construct the appropriate `Ok` or `Err` at a common join if `r` must be materialized. A capturing block (§8.4) supplies a local error destination. When a `match` consumes its result directly, both edges can enter the selected arms without constructing the result. Passing the same occurrence through a destination preserves its identity. An uncaught `Fail` crosses any required cleanup before the function's error destination receives it.

Lower `NotFound(id)` by evaluating the payload, creating a fresh occurrence and transferring to the nearest failure destination through cleanup. A bare bound `err` uses the same edge with the existing occurrence. Neither has a normal successor: emit no binding or lexical return on that path even in `let x = err` or `return err`. In `Err(err)` instead, construct a result on the normal path. For §8.5’s proposed `caused_by`, retain the original as a diagnostic link on the new occurrence before transfer or capture.

**Core.** Ordinary value returns are the baseline for generic, indirect and host calls. A backend may split the completion modes established in §8.3 into internal destinations. For `Result<User?, E>` these are `success(User)`, `absent()` and `failure(e)` carrying the original occurrence. A caller using `!?` can route those edges to its continuation, lexical absence exit and active failure boundary respectively. A caller retaining the outcome must observe `Ok(Some(user))`, `Ok(None)` or `Err(e)`. Keep deeper layers as data. Preserve cleanup, diagnostic identity, scheduling and logical metering on both backends.

An explicit `!` after a scoped execution forwards one outer failure after the wrapper finishes. Each retry executes the same reusable callback afresh.

#### 10.7.3 Classification and verification

**Proposed.** Store continuations in a function-local graph with indexed blocks and explicit terminators. Preserve lexical region membership separately. Initially preserve the order of observable instructions and use explicit edges for all transfers. A later pass may merge straight-line continuations and prove ordinary calls safe.

| Transfer | Native bytecode | Direct Wasm |
| --- | --- | --- |
| Local branch or loop | Jump with register moves | Structured branch or loop |
| Synchronous call destination | Return PC and destination register | Ordinary call and locals |
| Potential suspension | Saved PC, register liveness and dynamic context | Resume label and saved live slots |
| Explicit delimited capture | Owned, detachable segment chain | Owned chain of resumable frames |
| Transfer across cleanup | Unwind state and target | Same protocol in linear memory |

Compute transitive control summaries before discarding evidence of locally handled effects. Track suspension, capture across a caller, non-local unwind and allocation separately. An unknown callee uses a conservative convention. A synchronous allocating call still needs GC roots. An internal capture bounded wholly inside a callee need not force its caller into a resumable frame.

A clause that names its reply (§9.4.3) needs no captured continuation either. Bind the name to a function that settles the caller's pending decision (§9.5.3), and let the end of the clause settle nothing. Only a pending decision can be settled, so that function may be copied, used again and outlive the clause.

Keep the full requirement row as a static contract. A public row cannot certify the absence of internal suspension, and a count of hidden arguments cannot certify what a closure retains (§6.4). Specialization and direct calls must preserve evidence choices, prerequisite identities, each clause's environment and the resumption environment (§6.1). Tail resumption alone does not justify running a clause under the caller's current defaults (§12.5).

Verify at each transformation boundary:

1. Definitions dominate uses. Every block ends in one transfer. Outgoing arguments agree with destination arity, types and error kinds.
2. Each operation identifies a valid instance or declared default requirement. Preserve ordering, lexical targets, lifetime bounds and cleanup edges.
3. A path may transfer, resume or discard an owned continuation once. Insert an explicit discard on an otherwise abandoning path. A merge cannot make a consumed owner available again. Re-entering a loop requires valid ownership on every incoming edge.
4. At each suspension site, compute live values, managed references and outstanding resource obligations separately. Retain all three, including handlers and cleanup actions that no future source expression names.
5. Preserve logical operation sites and scheduling points through inlining and specialization. Backend addresses and block indices are implementation details. Cross-version or cross-backend recovery still requires validated compatibility (§10.3).


<!-- spec-nav:start -->
[Index](README.md) · Previous: [10. Embedding contract (10–10.6)](10a-embedding-contract.md) · Next: [11. Library and DSL boundary](11-library-and-dsl.md)
<!-- spec-nav:end -->
