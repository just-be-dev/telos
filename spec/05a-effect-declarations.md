<!-- spec-nav:start -->
[Index](README.md) · Previous: [4. Scoped calls](04-scoped-calls.md) · Next: [5. Effect declarations and requirements (5.6–5.9)](05b-generic-effects-and-rows.md)
<!-- spec-nav:end -->

## 5. Effect declarations and requirements

**Core.** Declare an effect as a family of named requests with typed answers. Each alternative begins with `|` and an uppercase constructor. The arrow declares the answer delivered on execution. A nullary case omits parentheses. A payload can use named, typed parameters or positional types such as `Set(Int)`. Parameter names document positions. Argument application and matching are positional. Interface inclusions use `| ..Reader` (§5.6.5).

Applying a constructor evaluates its arguments and immediately dispatches. Dispatch selects an implementation under §5.6. An effect can describe an ordinary dependency or an operation that transfers control. Both use the same declaration form. A line-leading `|` at declaration depth starts the next case. A `|` inside the error argument of `Result` joins error alternatives.

```text
effect Random =
    | Int(min: Int, max: Int) -> Int

effect Logger =
    | Info(message: String) -> Unit

fn roll() -> Int requires Random | Logger {
    let n = Random.Int(1, 6)
    Logger.Info("Rolled {n}")
    n
}
```

### Function signatures

**Core.** The result annotation and the `requires` clause are independently optional on every function with a body, including public functions, recursive functions and closures. Omitting `requires` asks the compiler to infer the outstanding requirements even when the result type is explicit. An explicit clause is a checked upper bound and the advertised contract. An explicit `requires {}` rules out outstanding implicit requirements. Other purity constraints still apply (§5.4). Each default requirement denotes an implicit implementation parameter for that interface. An implicit parameter is identified by its instantiated effect type. The forms `requires source: Database` and `with source = postgres(url)` are invalid. Explicit instance use is tracked separately by identity (§6.1.1).

```text
fn draw() { Random.Int(1, 6) }
fn draw_typed() -> Int { draw() }
fn draw_checked() -> Int requires Random { draw() }
fn draw_inferred_result() requires Random { draw() }
fn double(n: Int) -> Int requires {} { n * 2 }
```

All four draw functions export the same contract. Adding a call to `Logger.Info` inside `draw` expands the inferred rows of `draw` and `draw_typed`. The two explicitly constrained bodies then fail checking unless they satisfy `Logger` locally or extend their contracts.

```ebnf
signature    = [ "->" type { ".." full_row_variable } ] [ "requires" requirements ]
type         = ( ordinary_type | result | "_" ) { "?" }
result       = "Result" "<" type "," errors ">"
errors       = error_term { "|" error_term } | "_"
error_term   = error_name | error_set | ".." error_set
error_set    = error_set_name | error_set_variable
requirements = "{}" | requirement { "|" requirement } | "_"
requirement  = effect_type | row_variable | ".." row_variable
```

In `Result<User?, NotFound | Offline>`, failure carries either error and success can be absent. In `requires Users | Logger`, both capabilities are required. A result annotation constrains completion independently of requirements. Each `_` requests inference only in its own position. Preserve `Result<A, Never>` as a result layer. A plain `Never` has no normal completion.

#### Inference and interfaces

1. Infer requirements from direct operations, invoked callees after substitution, evaluated arguments, cleanup and all reachable branches. Combine them by union. Keep instance identities distinct. Forming a callback or partial application contributes only immediate evaluation and capture costs. Track explicit receiver uses by the corresponding argument or captured identity, independently of default slots.
2. Resolve evidence under §5.6. Subtract requirements handled in a `with` scope and include setup, clause, forwarding and cleanup dependencies. Installing an implementation around an already evaluated argument cannot handle that argument's effects.
3. Solve mutually recursive definitions together to the least consistent rows, respecting explicit bounds. Generalize permitted row variables at function boundaries. Report genuinely ambiguous constraints at their source. A recursive result type may independently need an annotation.
4. Record inferred rows in exported interfaces and check callers against those interfaces. A changed public row requires rechecking dependent callers. At a closed entry point reject any requirement left after host provisioning, showing a call path to each missing capability. Installers are legal in any scope. Supplying infrastructure in `main` is a convention.
5. **Proposed.** In a parameter type, an omitted callback requirement introduces a fresh inferred row. Reflect it in the enclosing contract if invoked. Signature-only external declarations need a known contract from a provider or interface. Never silently assume purity across an unknown boundary. Use `requires {}` for a callback that needs no implicit implementations. Check §5.4 separately when purity is required.

```text
fn twice<A, E, R>(work: fn() -> Result<A, E> requires R)
    -> Result<(A, A), E> requires R {
    (work()!, work()!)
}
```

The callback must be reusable. The first failure skips the second call. Multiple calls do not duplicate a requirement. A function that returns a callback can have a different row from that callback. Parenthesize the returned callable type to separate the two clauses.

### 5.1 Local mutation

**Core.** Each evaluation of `mut x = initial` evaluates `initial` once in the surrounding environment, then introduces a fresh private state instance for the remainder of the block. Reading `x` requests its current value. Assigning `x = e` evaluates `e` once, replaces the stored value and yields `()`. Both reading and writing carry the same state requirement. A compound assignment such as `x += n` reads, adds and writes. It provides no atomicity guarantee.

```text
fn sum(numbers: List<Int>) -> Int {
    mut total = 0
    for n in numbers {
        total += n
    }
    total
}
```

The following expansion describes the semantics. `private_state` is compiler notation for a primitive scoped installation. It binds a fresh identity without changing any default handler. In particular, declaring a variable inside a user-defined `State` handler cannot redirect an existing `State.Get` execution.

```text
fn sum(numbers: List<Int>) -> Int {
    private_state(0, fn(cell) {
        for n in numbers {
            cell.set(cell.get() + n)
        }
        cell.get()
    })
}
```

The loop and final read require `cell`. The enclosing installation discharges that requirement because its location remains private. The result is an integer. Effects from the initializer or other operations still propagate. For example, changing the initializer to `Clock.Now` in a suitably typed binding leaves a `Clock` requirement.

A callback may access the location repeatedly within its lifetime. Each execution of a `mut` declaration creates a separate location, including executions in different loop iterations. A closure captures the location. A value read into a `let` binding captures the value at the time of the read.

### 5.2 Escaping state

**Core.** If the location must survive its declaring block, the compiler automatically promotes it to a persistent, garbage-collected cell. Use the same `mut` syntax in both cases. The effect `Heap` tracks persistent mutable state. It covers creation of a fresh persistent cell and all its reads and writes, including reads through apparently read-only callbacks. Ordinary allocation of immutable data carries no `Heap` requirement.

```text
fn counter() -> (fn() -> Int requires Heap) requires Heap {
    mut count = 0
    let step = fn() -> Int requires Heap {
        count += 1
        count
    }
    step
}
```

The outer row records creation. The inner row records invocation. Each execution of `counter()` creates a fresh cell. Copying the resulting closure preserves its cell.

```text
let a = counter()
let alias = a
let b = counter()
(a(), alias(), b())  // (1, 2, 1)
```

| Use of a binding | Effect at the enclosing boundary |
| --- | --- |
| Return the current integer value | Private state is discharged. |
| Capture a mutable location in a callback that finishes locally | Private state is discharged if no alias escapes. |
| Return a closure that only reads the location | Creation and subsequent reads require `Heap`. |
| Return a closure over an immutable snapshot | No state requirement from the snapshot. |
| Store a capturing closure in a longer-lived location | Promote the captured cell and account for the store separately. |

Promotion applies to compiler-created variable cells only. It cannot extend a database lifetime, make a continuation reusable or make a fiber-local capture shareable. Reject an escape that would retain a shorter-lived capability, including through an alias or a nested record. A scoped reference stored temporarily in a local variable remains subject to §6.3.

**Core.** Track reachable captures through results, stores, operation arguments and callback contracts. Require `Heap` when a mutable location may escape and confinement cannot be established. If a closed requirement row rules out promotion, report the capture site and the path by which it escapes. Check effects before optimization, so inlining and storage choices cannot change an exported signature. A VM may use registers, shared upvalues or heap cells for private state.

### 5.3 Records, collections and aliases

**Core.** Ordinary records and lists are immutable values. A mutable binding can be reassigned to an updated value. Separate bindings retain their previous values.

```text
mut a = { x: 1 }
let b = a
a.x = 2
(a.x, b.x)  // (2, 1)
```

**Proposed update syntax.** For a mutable root, `a.x = 2` abbreviates `a = { ..a, x: 2 }`. Similarly, `items[i] = v` replaces the binding with the result of a functional list update. Evaluate the original aggregate, index if present, and right-hand side once each, in that order. Reject these updates through a `let` root. Implementations may share storage or reuse it when no alias can observe a change.

Explicit mutable collections and references have shared identity. An immutable record containing a reference preserves that reference when copied. Reading or modifying the referenced contents still carries the corresponding effects. A `let` binding alone provides no proof of deep immutability or safe sharing.

### 5.4 Observational purity

**Core.** Purity describes evaluation. Within the trusted execution model, a closed, empty residual requirement projection (§5.7) certifies purity at a function boundary. A result annotation alone says nothing about the inferred requirements. Check the full residual projection including explicit instance uses. An empty list of implicit parameters alone cannot certify purity. An open or unresolved requirement projection provides no such guarantee. Instantiating a polymorphic row with `{}` can establish it. There is no separate `pure` keyword.

For the same inputs, including the closure environment, a pure invocation cannot observe ambient mutable state, expose fresh allocation identity to ordinary code, make external changes or depend on external time or scheduling. It may use isolated local mutation, allocate immutable data and return an effectful closure. Check the returned closure's own effects when it runs. Purity guarantees neither termination nor freedom from defects.

```text
error DivisionByZero

fn divide(a: Int, b: Int) -> Result<Int, DivisionByZero> {
    if b == 0 {
        fail(DivisionByZero)
    }
    a / b
}
```

`divide(6, 0)` produces `Err(DivisionByZero)`. Its expected failure does not require an ambient capability. `divide(6, 0)!` also transfers control on that path. The compiler must preserve that transfer, including which expressions are skipped and which cleanup actions run.

| Property | What it guarantees |
| --- | --- |
| Pure | Evaluation satisfies the observation rules above. |
| Infallible | The expected error set is empty. A function requiring `Clock` can be infallible. |
| Total | Every valid input terminates with a normal outcome. A returned `Err` is a normal result value. |
| Deterministic | The same inputs and ordered external observations produce the same behavior (§2.4). |

**Error observations.** Ordinary result comparison, when supported, uses the variant, nominal error type and comparable payload fields. Distinct declarations remain distinguishable even with identical fields. Diagnostic occurrence identity, origin, trace and diagnostic causes are outside this comparison. Observing them requires an explicit diagnostic capability (§8.5). Equal semantic results may therefore carry different diagnostics. Optimizations must preserve what authorized diagnostic observers can see, including fresh occurrences and the identity of forwarded errors.

A handler removes the requests it implements. Its implementation must account for every remaining observation. In particular, private state can be discharged only if the behavior exposed by the computation remains pure. The scheduler follows §9.3. External timing and completion order are inputs to effectful operations.

| Computation | Requirement after handling |
| --- | --- |
| `sum` above | `-> Int` |
| `main` in §1 | `-> ((Int, Int), (Int, Int))` because the counter is local and deterministic |
| A deterministic seeded generator returning two owned integers | `-> (Int, Int)` when its helpers are pure |
| A logger that forwards to `Console.Print` | `Console` until further handled |
| A native console that writes to the terminal | An external I/O requirement at the host boundary |
| A closure reading a persistent mutable cell | `Heap` on invocation |

`Heap` represents a trusted runtime operation. A script cannot declare persistent mutation pure by installing an empty handler. Host operations that read time, mutate persistent state or perform I/O must expose the corresponding observable effects (§10). The host can satisfy these requirements to run a program. Doing so does not change the script's inferred signature.

### 5.5 Derived constraints

**Core.** Check each property at its point of use from existing effect rows, capture summaries (§6.4), multiplicity, lifetime relationships and relevant host contracts. These checks introduce no new source keywords. The compiler cannot assume that an unknown implementation permits sharing or recovery.

| Question | Required evidence |
| --- | --- |
| Is the closure capture-free? | Its tracked capability set is empty. Ordinary lexical data can still be present. |
| Can a value move to a child? | All retained roots remain valid for the destination and permit transfer. Moving an affine value consumes the source owner's right. Fiber-local control targets cannot move. |
| Can children share a value? | Its representation permits shared access and its reachable roots support sharing throughout the destination lifetimes. |
| Can children invoke a closure repeatedly? | Check reusability, actual arguments, captured roots, resolved defaults and the return path. A one-time transfer does not establish permission to duplicate. |
| Can a host run it in isolation? | The host grants every dependency used or conveyed across its boundary, including explicit arguments, retained capabilities and invocation-time evidence. Check returned capabilities against export policy. |

For example, `fn() { db }` can be pure while retaining a restricted database capability. A host granting no access to that database must reject importing this closure. Conversely, `Clock.Now` can be capture-free while requiring a clock at execution. Static summaries assist authorization. The host enforces its permissions and native binding contracts.

Sharing permission does not imply that overlapping operations commute. Neither purity nor sharing licenses parallel reordering that changes the observable trace (§2.4).

#### 5.5.1 Caching, snapshots and remote execution

**Design constraints.** Automatic memoization is deferred. An explicit library combinator remains a candidate. A cross-scope cache would require pure evaluation, reusable inputs and outputs, no escaping borrows and a stable key. It must preserve occurrence diagnostics, control transfers, scheduling and logical metering. A cache must not turn an affine result into a reusable one.

```text
fn adder(n: Int) {
    fn(x: Int) { x + n }
}

let a = adder(1)
let b = adder(2)
```

Both closures have empty tracked capture sets. They share code and differ in immutable environment. A cache keyed only by code and explicit arguments would conflate `a(10)` and `b(10)`. A remote executor likewise needs the ordinary captured data. Use separate caches per closure or include all behavior-relevant immutable environment data with code version and arguments. Skip caching when equality or encoding is unknown.

Replay eligibility follows from deterministic reconstruction and the host's operation recovery contracts (§10.2). A direct snapshot separately requires encodable live values, compatible code, recoverable pending operations and preservation of owned scopes and cleanup (§10.5). An intermediate value reconstructed by replay need not have a snapshot codec. Remote execution additionally requires portable code and environment data, safe transfer and authorization at the destination. None of these follows from purity alone.

**Experiment.** The companion `capture_model.py` checks supplied summaries. In a bounded grid of 36 profiles, three binary judgments realize all eight combinations: empty residual effects, empty tracked closure captures and safe repeated invocation in a child. The grid varies the closure environment, a default requirement, its supplied implementation and the argument. This tests independence in the model. The model assumes supplied summaries and does not infer them from source. Its snapshot and cache checks are conservative probes, not production permissions.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [4. Scoped calls](04-scoped-calls.md) · Next: [5. Effect declarations and requirements (5.6–5.9)](05b-generic-effects-and-rows.md)
<!-- spec-nav:end -->
