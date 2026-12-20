<!-- spec-nav:start -->
[Index](README.md) · Previous: [10. Embedding contract (10–10.6)](10a-embedding-contract.md) · Next: [11. Library and DSL boundary](11-library-and-dsl.md)
<!-- spec-nav:end -->

### 10.7 Continuation-based SSA

**Scope of the compiler models.** Sections 10.7–10.9 illustrate possible realizations of §3.4. Their specific handler representations and instructions apply within those models only. Conformance depends on the observable selection, control, lifetime and cleanup rules.

**Adopted compiler architecture.** Both backends consume a shared, typed intermediate representation (IR) in static single assignment form (SSA). Each value has one definition. Each basic block is a named local continuation with typed parameters. A transfer supplies arguments for those parameters. A loop revisits the same block with new arguments. No runtime continuation object is required for the loop.

The compiler preserves the source semantics in §§2–9. The notation below is internal. It introduces no new surface syntax or public binary format.

| Stage | Information retained | Main work |
| --- | --- | --- |
| Typed high-level IR | Lexical regions, source locations, error kinds, effect identities, scoped captures | Resolve control targets, check callback arguments, elaborate `?`, `!` and `catch`, check lifetimes |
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

```text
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

The error edge can forward directly here because there is no intervening handler or cleanup. For `let r = (require_user(id))`, both edges instead construct the appropriate `Ok` or `Err` at a common join if `r` must be materialized. A `catch` supplies a local error destination. Passing the same occurrence through a destination preserves its identity. An uncaught `Fail` crosses any required cleanup before the function's error destination receives it.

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

Verify at each transformation boundary:

1. Definitions dominate uses. Every block ends in one transfer. Outgoing arguments agree with destination arity, types and error kinds.
2. Each operation identifies a valid instance or declared default requirement. Preserve ordering, lexical targets, lifetime bounds and cleanup edges.
3. A path may transfer, resume or discard an owned continuation once. Insert an explicit discard on an otherwise abandoning path. A merge cannot make a consumed owner available again. Re-entering a loop requires valid ownership on every incoming edge.
4. At each suspension site, compute live values, managed references and outstanding resource obligations separately. Retain all three, including handlers and cleanup actions that no future source expression names.
5. Preserve logical operation sites and scheduling points through inlining and specialization. Backend addresses and block indices are implementation details. Cross-version or cross-backend recovery still requires validated compatibility (§10.3).

### 10.8 Handler semantics before prompt lowering

**Reference semantics.** Use a small executable model to define what programs mean before optimizing them. Start with the sequential fragment below and add a host transition interface for fibers and suspension. The SSA graph in §10.7 is a convenient implementation of this model. The model need not expose register numbers, GC maps, optimized error edges or a physical stack. The following is a candidate calculus, not a complete type soundness proof.

#### 10.8.1 Bindings and transfers

A term binds a value or destination and continues with a body, or it ends in a transfer. Values include literals, immutable products, tagged variants, closures, scoped instances and affine continuation handles. Primitive operations have declared types and evaluation behavior. Only pure, non-transferring primitives can use the simple `let` form below.

```text
term ::= let x = prim(values) in term
       | letfun f(params ; ret) = term in term
       | letcont k(params) = term in term
       | jump k(values)
       | case value of tag(fields) => term ...
       | call f(values) -> k
       | handle H as p, instance in term -> k
       | finish p(value)
       | perform instance.op(values) -> k
       | resume owned(value) -> k
       | discard owned -> k
       | abort p(value)
```

`letfun` closes over lexical values and gives each call its own return destination. `letcont` permits mutually recursive local destinations and compiles to blocks. `case` dispatches on a tag and binds its fields. A handler definition `H` supplies an operation table and a normal completion clause. For a delimiter used solely for lexical exit, the table can be empty. The prompt carries the expected answer type and owning fiber. Its instance selects the operation table. Default lookup is a read of the current handler environment.

The minimal core passes `Result` as a tagged value through a single return destination. The split destinations in §10.7.2 are derived. Likewise, `capture` is internal to performing an operation that requires an explicit continuation. An unrestricted primitive for capturing any point on the stack is unnecessary.

#### 10.8.2 The handler protocol

Write `B` for the normal body type, `A` for the handler answer and `T` for one operation's result. A handler's normal completion clause maps `B` to `A`. For a result-preserving handler it is the identity. A resumable clause receives its operation arguments and an affine handle `Cont1<T, A>` whose full type also tracks residual requirements, lifetime and fiber ownership.

| Transition | Meaning |
| --- | --- |
| `handle H as p, i in body -> out` | Create a fresh prompt and instance, install the default binding and run the body with `out` as the final destination. |
| `finish p(v)` | Feed normal body completion through the handler's completion clause. Deliver the answer to the current destination for this activation. |
| `perform i.op(args) -> next` | Resolve the selected installation. For an explicit clause, detach the path starting at `next` up to the selected prompt. Pass ownership to the clause. Same-effect delegation follows §6.1. |
| `resume r(v) -> after` | Consume `r`, restore its dynamic context and enter its saved destination with `v`. Reinstall the handled delimiter for subsequent operations. Route the resumed answer to `after`. |
| Clause completion | Deliver the clause answer to the destination saved for that invocation, without applying the normal body clause a second time. |
| `discard r -> done` | Consume `r` and unwind its abandoned scopes before transferring `()` to `done`. Cleanup can suspend. |
| `abort p(v)` | Abandon the intervening computation and deliver an answer to the targeted escape boundary after cleanup. No resumption right is produced. |

Lower `Op(args), k => body` by binding the owned handle to `k`. A call through that binding lowers to the IR resumption instruction regardless of the source spelling. For `Op(args), _ => body`, discard the handle and enter the body at the discard destination. On every exit from a named clause discard any handle still owned there. A resumed or transferred handle is no longer owned by the clause.

An implicit-resumption clause can use an ordinary call when its control behavior permits. Closing a resumed segment must leave the installation's outer resource owner alive until the original handler invocation finishes. Cleanup belongs to one owner at a time, including during cancellation.

#### 10.8.3 Worked example — returning to a handler

```text
effect Choose =
    | Value -> Int

impl add_one() for Choose {
    Value, resume => {
        let answer = resume(10)
        answer + 1
    }
}

fn main() -> Int {
    (Choose.Value * 2) given add_one
}
```

The following graph spells out the clause's answer destination. The body in the example returns an integer, and the normal completion clause is identity.

```text
fn @main() -> ^ret(Int) {
  ^entry():
    handle @add_one as p, %i in ^body(%i) -> ^ret
  ^body(%choice: Instance<Choose, p>):
    perform %choice.value() -> ^multiply
  ^multiply(%x: Int):
    %product = mul %x, 2
    finish p(%product)
}

clause @add_one.value(%r: Cont1<Int, Int>) -> ^answer(Int) {
  ^entry():
    resume %r(10) -> ^after
  ^after(%n: Int):
    %result = add %n, 1
    jump ^answer(%result)
}
```

| Step | Transfer | Value |
| --- | --- | --- |
| 1 | Executing `Choose.Value` hands the clause a continuation starting at `^multiply`. | Live owner `%r` |
| 2 | The clause consumes `%r` and saves `^after` as the resumed destination. | `10` |
| 3 | `finish p` delivers the computed product to `^after`. | `20` |
| 4 | The clause delivers its answer to the original `^ret`. | `21` |

A backend returning `20` skipped the rest of the clause. A backend returning `21` must also pass the repeated-operation and discard cases in §12.4. This checks more than a tail-only handler can exercise.

#### 10.8.4 What can be derived?

| Source feature | Core construction |
| --- | --- |
| Block, `let`, `?`, `?>`, `??`, `match` | Bindings, tagged case analysis and a join destination |
| Closure pipe (§3.2.3) | Expand to an ordinary call with a zero-argument closure first or last before lowering its body |
| Value pipe (§3.2) | Evaluate the input and stage in order, then apply the stage to the saved input |
| Loop, local `break` and `continue` | Recursive local destinations with loop-carried parameters |
| Explicit scoped exit through `boundary` | Lexically selected escape prompt and `abort` with cleanup |
| Callback argument | Ordinary function value with its own return target (§3) |
| Postfix `?` | Option case split and lexical return on absence, with cleanup |
| Bare error or bound occurrence | Non-resumable `abort` to the failure delimiter with a fresh or existing occurrence respectively |
| `Err` | Construct a result without aborting |
| `!`, `catch` | Case analysis with failure transfer, and result recovery with a local failure delimiter for blocks |
| `mut` | Private state operations, optimized to block arguments when confined |
| Handler with implicit resumption | An operation clause ending in tail resumption |
| Explicit operation description | Evaluate arguments and retain the nominal tag, answer contract and payload |
| `given { ..p, h }` | Evaluate entries in order and retain winning configurations and dependency contracts without setup (§3.4.4). |
| `e given p` for a provision | Install the surviving entries in dependency order, share their identities and unwind in reverse order. |
| `e given h` | Install a configuration or rebind a live instance for the implicit parameters and operations of `e` |
| `fn f(x) -> A requires R` | Resolve the implicit parameters of `R` at the call and return the answer directly |
| `let x = F.Name(a)` | Dispatch with the current evidence and bind the resumed answer |
| High-level concurrency combinators | Functions over trusted scheduler operations and scoped cleanup |

**Core lowering rule (§7.2).** Lower both operators to a tag test with a payload destination and a transfer destination. For `Users.Find(id)!?` in §7.2, the following schematic destinations operate on one call result. The failure destination belongs to the current callback and the return destination belongs to that same callback.

```text
case result of
    Err(e)  => abort callback_failure(Err(e))
    Ok(opt) => case opt of
        None    => abort callback_return(Ok(None))
        Some(u) => jump continue_with_user(u)
```

Here the failure delimiter accepts a result as its answer. For a local recovery delimiter, route the same occurrence to its recovery logic. The bytecode and Wasm backends may use direct branches when they preserve all intervening cleanup, occurrence identity, scheduling and metering. No separate absence prompt, public propagation interface or new VM instruction is required.

**Trusted operations.** The pure sequential fragment cannot by itself supply mutable storage, clocks, host I/O, scheduler fairness or resource release. Give these operations explicit contracts. A reference evaluator needs an environment, a store for cells, a stack of prompts and cleanup obligations, and ownership of suspended paths. Its scheduler extension adds the ready queue, task tree and ordered host events. The evaluator can use ordinary host memory without committing either production backend to its representation.

The executable probe in §10.9.4 tests a subset of these rules. Comparing full traces across SSA and both production backends remains future work.

### 10.9 Typed prompt lowering

**Open.** This section explores typed prompts and implementation passing as one candidate. Other strategies may implement the same primitive. No hidden argument layout, evidence record, prompt representation or dispatch mechanism is part of the source contract.

#### 10.9.1 Capability selection and control transfer

A fresh installation introduces a fresh capability identity `i` with a validity region `s`. A capability packages operations and their environment. Select the route by operation identity on the chosen view (§6.1.2). An operation that needs delimited control also knows its private prompt. Reach the prompt of the chosen route even if the visible interface belongs to a newer installation. A prompt is a dynamic control target, so lowering an ordinary service operation can eliminate a prompt while retaining the instance's identity and lifetime obligations.

The following internal notation describes the control fragment. Data, closures, local destinations, case analysis, stores and trusted runtime operations remain as in §10.8.

```text
prompt p : A in body -> out
shift0 p at next as k in clause
resume k(value) -> after
discard k -> done
```

- `prompt` introduces a fresh delimiter with answer type `A` and runs the body. Deliver its answer to `out`. Each dynamic activation has its own identity even at a recursive source site.
- `shift0` detaches the path from `next` through the selected delimiter, including intervening prompts, environments and cleanup obligations. Run the clause outside that delimiter with one affine owner `k`. The clause's final answer goes to the delimiter's original destination.
- `resume` consumes that owner, reinstalls the delimiter and the intervening context, and delivers the operation value to `next`. When the resumed path answers, continue at `after`. This is deep resumption. A second operation can capture a new path.
- `discard` consumes the owner, completes cleanup, then transfers to `done`. An abandoning clause inserts this step if the owner has not moved. An abort can be expressed by shifting, discarding and delivering the supplied answer. Direct unwinding is valid when equivalent.

For a handler with body type `B`, answer `A` and operation result `T`, the completion clause maps `B` to `A`. The resumption accepts `T` and yields `A`. Normal body completion invokes the completion clause in the installation's outer environment. An operation clause returning its own answer bypasses that conversion. Keep the activation's outer resource owner alive until the installation is finished.

```text
// Schematic translation of §10.8.3
prompt p : Int in {
    let choose = {
        value: fn() {
            shift0 p as k {
                let n = resume(k, 10)
                n + 1
            }
        }
    }
    let x = choose.value()
    x * 2
} -> out
```

Here `next` is implicit in expression notation. It begins with the use of `x`. The prompt takes the answer type, while the operation determines the input type. One prompt can support operations returning different types.

#### 10.9.2 Static discipline

**Adopted constraints.** Generate a fresh abstract identity only for a new installation. Rebinding preserves the original identity, control target and lifetime. For a new installation apply the following escape check. The enclosing result, remaining requirements, retained callbacks and longer-lived stores cannot depend on that identity or a shorter-lived borrow. The compiler also checks operation arguments, error causes and transferred cleanup obligations. A clause outside the delimiter cannot retain an argument borrowed from the captured path after that path has been discarded. Conservatively reject such transfers unless the checker proves the borrow ends before its owner is consumed.

| Internal entity | Information required by the checker |
| --- | --- |
| Capability | Interface, instance identity, validity region, captured resources and sharing policy |
| Prompt | Fresh control identity, answer type, validity region and owning fiber |
| Resumption | Input and answer types, residual effects, owned path, captured borrows, owning fiber and affine use |
| Default evidence | Interface slot and current implementation supplied at invocation |

A capability hides the private answer type from its clients. The same `roll() -> Int requires Random` can run under a handler whose answer is an integer or a string. Implementations may use closures with hidden environments or an existential package. The row exposes the requested capability. Internal checking still tracks the operation's control target, residual effects and lifetimes. Exact binder and existential encodings remain open.

A child may receive a permitted shareable implementation. A child cannot resume through its parent's prompt. A control-capable implementation needs a distinct child-local installation or a validated forwarding protocol. Otherwise reject the fork. Each visible installation still follows the identity and lifetime rules in §6.

#### 10.9.3 Can a row be reduced to function parameters?

**Core.** A default requirement asks the caller to supply an implementation. An explicit requirement records use of an instance that is already available. The latter needs no duplicate argument.

| Source contract | Possible internal operands | What must remain checked |
| --- | --- | --- |
| `fn roll() -> Int requires Random` | A hidden default Random capability | Selection at execution |
| `fn roll_with(r: Random) -> Int` | The explicit parameter `r` | Instance identity and lifetime |
| `fn both(r: Random) -> Int requires Random` | A hidden default plus `r` | They may alias on one call and differ on another |
| `fn twice<A, R>(f: fn() -> A requires R) -> (A, A) requires R` | Callback plus evidence for unresolved slots | Reuse and capture constraints |

**Candidate lowering.** Elaborate §5.6 before lowering handlers. Pass selected evidence as hidden operands. Directly call known canonical methods and retain the dynamic operation path for supplied handlers. An unknown implementation may suspend or transfer control. Preserve these possibilities through generic calls on both backends. Specialization must preserve the original evidence choices and the identities of prerequisites.

The compiler can project a small environment for known rows and forward an opaque remainder for row-polymorphic calls. When the explicit argument equals the current default, specialize that invocation only. A function calling `Random.Int(1, 6)` must receive the invocation's default. A function calling `r.Int(1, 6)` retains `r` and its lifetime. The implicit implementation parameters of §5 have no prescribed physical representation.

**Conclusion.** Default slots can become hidden arguments. Keep the full row as a static contract. Counting hidden arguments would lose explicit instance uses and observable state such as `Heap`. A closure returning a captured database and a closure returning a constant can both be pure and take zero arguments. Only the former requires a live database. Likewise an empty public row cannot certify absence of internal suspension.

#### 10.9.4 A counterexample for direct calls

Suppose an outer handler for `D` returns 1. Install `C` inside it. Its operation clause asks the default `D` and resumes with that number. Now install another `D` returning 2 inside the body of `C`.

```text
(({
    let from_clause = C.Read
    (from_clause, D.Read)
} given fixed_d(2)) given read_d_through_c) given fixed_d(1)
```

The correct result is `(1, 2)`. The clause runs outside the `C` prompt and sees the outer `D`. Resumption restores the inner `D`. Inlining the clause with the caller's current defaults would produce `(2, 2)`. A direct-call optimization must preserve the clause environment, the resumption environment and any intervening transfers. Tail resumption alone is insufficient evidence.

**Executable probe.** The companion `prompt_model.py` runs one synchronous control machine in two lookup modes. One searches the active prompt stack. The other passes explicit evidence for default selection and locates the selected delimiter by identity. Four calls under three nested installations give 256 routes through the three explicit capabilities and the current default. Both modes agree with independently specified expected values for all routes. The suite also exercises answer conversion, repeated operations, delegation, cleanup and invalid consumption.

This is a bounded check of selection and control semantics. Both modes share the capture implementation. It provides no independent proof of capture correctness or static lifetime safety. The model uses Python closures, runtime identity checks and synchronous cleanup. It has no source parser, type checker, async scheduler, bytecode or Wasm backend.

#### 10.9.5 Typed operation records

**Candidate representation.** Elaborate an effect interface to a compiler-internal record indexed by nominal operation identities. Expand included interfaces by composing these fields. Keep declared inclusion proofs for projection (§5.6.5). A user record with equally spelled functions neither supplies evidence automatically nor grants capability authority. Source `effect` and `impl` retain their distinct roles.

Use separate types for what clients invoke and what an implementation supplies. For an operation taking arguments `P` with materialized result `T`, the following internal notation isolates control. The full contracts also carry declared requirements, captures, ownership and lifetime information.

```text
Client operation on instance i    P -> T requires i
Private clause for answer A      (P, Resume1<T, A>) -> A
```

The client operation record hides the answer type. A clause that needs control receives the affine owner of the continuation through its selected delimiter. Construct a client entry by closing over the route to that delimiter and the typed clause. Run the clause in the selected installation's outer environment and restore the caller on deep resumption. An implicit-resume clause may specialize to an ordinary closure when equivalent. Canonical implementations use ordinary method records with their prerequisites and no fresh delimiter. A named installation retains its identity and scope even when the compiler can eliminate a prompt.

Project by restricting fields without changing identity. A forwarding implementation forms an updated record with fresh identity, preserving the original routes of unchanged fields (§6.1.2). A single view can therefore contain operations targeting different prompts. Keep the view's scope distinct from the destination of each operation. Never extend the validity of an extracted operation simply because a forwarded route still exists.

One possible lowering maps unresolved default slots to a hidden evidence record keyed by instantiated requirements. In that lowering, pass an explicit receiver directly. Preserve the full contract and the reachability of transitive dependencies for lifetime and garbage collection checks. Both backends may use closures, shared tables, compact per-field routes or specialized calls. No allocation per operation is required. Optimization must preserve observable control, cleanup, metering and occurrence identity.

**Experiment.** The companion `operation_records.py` compares closure and table representations on a synchronous prompt machine. Its 12 cases cover projection, routing, answer changes, ownership and cleanup. The model checks nullary operations at runtime and leaves static checking and asynchronous cleanup to later work.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [10. Embedding contract (10–10.6)](10a-embedding-contract.md) · Next: [11. Library and DSL boundary](11-library-and-dsl.md)
<!-- spec-nav:end -->
