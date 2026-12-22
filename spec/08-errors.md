<!-- spec-nav:start -->
[Index](README.md) · Previous: [7. One-shot continuations](07-continuations.md) · Next: [9. Structured concurrency and cleanup](09-concurrency.md)
<!-- spec-nav:end -->

## 8. Expected errors and failure

### 8.1 Error identity

**Core.** Expected errors occupy a distinct kind in the type system. An individual error declaration introduces a nominal identity and a typed payload. Named sets combine these identities transparently (§8.5). A regular record, string or tagged union cannot occupy the error position. Conversely, an error type cannot occupy an ordinary value position. Generic parameters used for errors range over error sets.

```telos
error NotFound(id: Int)
error Unavailable(reason: String)

effect Users =
    | Find(id: Int) -> Result<User?, Unavailable>

fn require_user(id: Int) -> Result<User, NotFound | Unavailable> requires Users {
    Users.Find(id)! ?? NotFound(id)
}
```

Executing `Users.Find` returns an option inside a result. Postfix `!` propagates `Unavailable`. The `??` fallback raises `NotFound` only when the lookup succeeds with `None`. The function returns either `Ok(user)` or an `Err` for one of those errors. Executing it still requires `Users`.

**Proposed reification rule.** A failure carries the declared error identity and its payload at runtime. Two declarations with identical fields remain distinguishable, including across module and host boundaries. Payload fields are ordinary typed values subject to the same lifetime, sharing and ownership checks as a normal result. The runtime may optimize the representation as long as matching and forwarding preserve the identity and payload.

**Core.** Failure is intrinsic to evaluating a declared error. In ordinary expression position a nullary error such as `DivisionByZero`, a payload construction such as `NotFound(id)` and a bound error occurrence such as `err` all have type `Never`. Evaluate payload arguments once in source order, then raise a fresh occurrence. Evaluating a bound occurrence raises the original instead. Patterns inspect occurrences without raising them.

The transfer targets the nearest enclosing failure boundary: a capturing block (§8.4), a function (including a callback) or a returning operation clause. Infer or check failures there. Reject an unhandled alternative rather than skipping an incompatible boundary to reach an outer one. An ordinary block, binding or `return` creates no failure boundary.

Reject `fn f() -> NotFound` and `Err("missing")`. A regular type with the same spelling or layout cannot forge the error. A trace, message renderer or causal chain is optional diagnostic information whose precise representation is open.

### 8.2 Results and propagation

**Core.** `Result` is a value type with a success parameter and a dedicated error parameter. `Ok` carries a value. `Err` carries a reified error occurrence. `Err` explicitly captures its error operand instead of raising it. `Err(NotFound(id))` creates a fresh occurrence and `Err(err)` retains a bound one. Both produce ordinary results. A qualified constructor such as `Result<Int, Missing>.Err` retains this capture behavior when selected through an alias or stored in a binding. Its operand must belong to the selected error set. This special operand position accepts an error construction or bound occurrence, not an arbitrary computation. Payload arguments still evaluate normally: in `Err(NotFound(read_id()!))`, a failure of `read_id` propagates before `NotFound` is constructed.

```telos
type Lookup = Result<User, NotFound | Unavailable>
let outcome: Lookup = (require_user(42))

match outcome {
    Ok(user) => user.name
    Err(NotFound(_)) => "Guest"
    Err(Unavailable(_)) => "Offline"
}
```

| Expression | Value on normal completion | Failure introduced into the surrounding computation |
| --- | --- | --- |
| `(require_user(id))` | `Lookup` | None |
| `(require_user(id))!` | `User` | Either declared error |
| `NotFound(id)` | No value (`Never`) | A fresh `NotFound` |
| `Err(NotFound(id))` | `Result<User, NotFound>` given success type `User` | None |
| `let _ = (require_user(id))` followed by a body | Result of the body | None from the discarded result |

The call still requires `Users` in every case where it runs. A postfix `!` evaluates its operand once and unwraps exactly one result layer. It binds to the preceding expression, so `(load(id)!).name` reads a field of the success value. In `submit(parse(s)!)!` the inner failure skips `submit`. The outer operator handles the result of `submit` alone.

```telos
// Equivalent to (require_user(id))!
match (require_user(id)) {
    Ok(value) => value
    Err(err) => err
}
```

Bare errors and the failure branch of `!` perform the same internal non-resumable operation `Fail<E>`. The operation unwinds intervening scopes once, preserving the occurrence. It never catches cancellation, defects or lexical transfers. `Fail` belongs to internal control flow. Capability rows exclude it. A caller receiving an ordinary `Result` has no outstanding `Fail` from that call. A compiler may eliminate intermediate carriers if the distinction remains observable wherever required.

**Proposed diagnostics.** Reject an implicitly discarded result in statement position, including under one or more option layers. Use `let _ = f()` to discard intentionally. Reject `!` on a non-result. A statically infallible result such as `Result<A, Never>` can still be unwrapped to obtain `A`.

#### 8.2.1 Combining absence and failure

**Core.** Apply postfix operators from left to right. Each step consumes exactly one outer layer. In the following example, assume `User.name` is a string and use the `Users` declaration in §8.1.

```telos
fn find_name(id: Int) -> Result<String?, Unavailable> requires Users {
    let user = Users.Find(id)!?
    Ok(Some(user.name))
}
```

| Expression | Value on continuation | Early exit from `find_name` |
| --- | --- | --- |
| `Users.Find(id)` | `Result<User?, Unavailable>` | None from the call's returned value |
| `Users.Find(id)!` | `User?` | Propagate the original `Err` |
| `Users.Find(id)!?` | `User` | Propagate the original `Err` or return `Ok(None)` |

The sequence `!?` means `(expr!)?`. It evaluates the call once. For the opposite nesting `Result<User, Unavailable>?`, use `expr?!`. A postfix `!` always requires a result and never forces an option or panics. A postfix `?` always requires an option. To turn absence into an error, explicitly construct the desired failure as in §8.1.

### 8.3 Function and callback boundaries

#### 8.3.1 Structural completion modes

**Core.** A return type describes both the value produced by an ordinary call and the ways its body can complete. Expand transparent aliases. Recognize at most one outer `Result`, then at most one `Option` in its success position or at the top level if there is no result. The remaining type is the successful payload. Preserve every deeper layer as data. Keep the presence of a result layer separate from its error set, including when the set is empty.

| Return type | Successful payload | Successful completion | Absence | Failure |
| --- | --- | --- | --- | --- |
| `T` (plain) | `T` | `x` | — | — |
| `T?` | `T` | `Some(x)` | `None` | — |
| `Result<T, E>` (plain `T`) | `T` | `Ok(x)` | — | `Err(e)` |
| `Result<T?, E>` | `T` | `Ok(Some(x))` | `Ok(None)` | `Err(e)` |
| `Int??` | `Int?` | `Some(x)` | `None` | — |
| `Result<Int, E>?` | `Result<Int, E>` | `Some(x)` | `None` | — |
| `Result<Int, Never>` | `Int` | `Ok(x)` | — | Impossible |

An ordinary call returns the complete value. The inferred or declared row describes requirements independently. Cancellation, panic and transfers to other targets are outside these three modes. Section 7.2 determines which boundary receives each transfer.

#### 8.3.2 Checking and forwarding

**Core.** Check each explicit return and each normally completing tail against its destination. Return position extends through the final expression of a block and the arms of a tail conditional with a fallback or a `match`. Apply the same rules to closures, callback returns and operation implementations. A non-local return uses its own destination.

Evaluate the operand before transferring control. In `return NotFound(1)` the failure prevents the return, just as `let x = NotFound(1)` never binds `x` or runs its body. Neither an expected result type nor a tail position implicitly captures an error. In contrast, `return Err(NotFound(1))` returns a complete value to the lexical return target, bypassing any intervening failure handler.

For a normally completing expression `x`, first accept the complete expected type unchanged. Allow widening of the outer error set when the success type matches, preserving the occurrence. Otherwise try only `Some(x)`, `Ok(x)` and `Ok(Some(x))` as permitted by the recognized outer layers. Prefer the fewest insertions. For `Result<Int?, E>`, a returned `None` becomes `Ok(None)`, a returned integer becomes `Ok(Some(n))` and an already matching result passes through unchanged.

Preserve explicit constructors. Never insert a constructor inside an existing one, flatten nested outcomes, or interpret an ordinary value as a propagated transfer. For example, `Ok(42)` cannot complete `Result<Int?, E>` by silently changing its payload. Use `42` or `Ok(Some(42))`. Ordinary arguments, initializers, assignment values, record fields and collection elements receive no such conversions.

```telos
fn forward(id: Int) -> Result<User, NotFound | Unavailable> requires Users {
    (require_user(id))
}

fn name(id: Int) -> Result<String, NotFound | Unavailable> requires Users {
    (require_user(id)!).name
}
```

`forward` returns the existing result. `name` unwraps it, uses the user and captures any propagated failure at its own boundary. A bare result in a tail position is a value. In an ordinary block, `!` can instead skip the rest of the enclosing computation. A lexical `return` continues to target the function selected in §2.2.

#### 8.3.3 Inference and generic definitions

**Core.** Collect all normal return paths and outgoing transfers for the same destination before deciding how to wrap any path. Branch order must not affect inference. A transfer with type `Never` supplies no normal payload. Account for absence at its lexical target and failures at their active failure boundary. Check residual effects independently.

1. Preserve a common ordinary return type when it already accommodates the required outcomes. An option or result returned as a value does not itself propagate.
2. Otherwise infer the least compatible outer shape that admits all paths under §8.3.2. Reuse compatible existing layers. Union propagated errors with those of forwarded outer results. An absence transfer requires an optional success position. Unify payload types across the paths, including explicit `None` branches.
3. Require an annotation or explicit constructors or propagation if there is no unique compatible interpretation. Never guess between restructuring a returned container and preserving it as nested data. A bare `None` supplies no payload type. Use context, generalize where permitted, or request a type. Discarded input types provide no evidence for that payload.

For example, `positive` infers `Result<Int?, Negative>`. A negative input raises an error, zero returns an absent success and a positive input returns a present success.

```telos
error Negative(n: Int)

fn positive(n: Int) {
    n < 0 ? {
        Negative(n)
    }
    n == 0 ? {
        return None
    }
    n
}

fn increment(n: Int?) {
    n? + 1
}
```

The `?` in `increment` supplies the absence path even without an explicit `None`, so the return type is `Int?`. If `?` itself is the tail, apply normal completion only to the present payload. The absence exit always supplies `None` or `Ok(None)` directly.

When absence and failure both propagate and a tail call returns `Result<Int, E>`, use `call()!` to contribute an integer and propagate its errors. An explicit nested return type can instead preserve that result as data.

Decide forwarding and insertion while checking the generic definition with rigid parameters. For example, `fn choose<T>(x: T, keep: Bool) { keep ? x }` returns `T?`. Thus `choose(None, true)` yields `Some(None)` and `choose(None, false)` yields `None`. Record that decision in the elaborated body. Later type substitution, inlining and specialization preserve it.

```telos
fn map_option<A, B>(x: A?, f: fn(A) -> B) -> B? {
    f(x?)
}

fn flat_map_option<A, B>(x: A?, f: fn(A) -> B?) -> B? {
    f(x?)
}
```

The first body inserts `Some` around the callback result. The second forwards it. If a callback returns `None` of type `Int?` on a present input, the first yields `Some(None)` with `B = Int?` and the second yields `None` with `B = Int`. An identity function checked at abstract `T` simply returns its argument even when later instantiated with a result or option.

### 8.4 Recovery

**Core.** Recover by matching the result. `match` has no separate error form: an `Ok(value)` arm supplies the success value and `Err(pattern)` arms inspect the occurrence, with the evaluation order, guards, coverage and typing of any other match (§§2.2, 2.3.4).

```telos
fn display_name(id: Int) -> Result<String, Unavailable> requires Users {
    let user = match require_user(id) {
        Ok(user) => user
        Err(NotFound(_)) => return "Guest"
        Err(err) => err
    }
    user.name
}
```

The `NotFound` arm exits `display_name`. The last arm re-raises the original `Unavailable` (§8.1). A failure raised in an arm belongs to the surrounding computation and cannot re-enter the same match.

**Core. Remaining errors.** A binding in the error position of `Err`, plain or introduced with `as`, has the error alternatives that no earlier unguarded arm fully covers. In the example `err` can only be `Unavailable`, so evaluating it adds only `Unavailable` to the enclosing error set. `Err(err)` captures it with the same narrowed set. A guarded arm or a partial payload pattern leaves its alternative in the remainder. If the operand's error set is still unknown, the binding keeps that whole set.

Omit an arm for a case that has no values. `Ok(value) => value` alone covers `Result<A, Never>`, and the `Err` arms alone cover `Result<Never, E>`.

**Core. Capturing blocks.** A block that is the whole content of grouping parentheses, `({ ... })`, is a local failure boundary. It evaluates the block immediately and once, and yields a result. A bare error or a propagated `!` in the block becomes `Err` with the same occurrence, including after a scoped call. Normal completion becomes `Ok`. Use it to recover from a sequence.

```telos
let label = match ({
    File.open(path, fn(file) {
        let contents = file.ReadAll!
        let id = parse_int(contents)!
        display_name(id)!
    })!
}) {
    Ok(name) => name
    Err(FileNotFound(_)) => "Missing file"
    Err(_) => "Unavailable"
}
```

The parentheses are significant only directly around a block. Parentheses around any other expression only group: `require_user(id)` and `(require_user(id))` are the same result, and `(NotFound(id))` still raises.

| Form | Meaning |
| --- | --- |
| `({ load()! })` | Capture. The value is a result. |
| `{ load()! }` | An ordinary block. The failure leaves it. |
| `f({ load()! })`, `Some({ load()! })` | Argument parentheses. The block is ordinary. |
| `f(({ load()! }))` | Pass the captured result. |
| `({ load()! }, 1)` | A tuple. The block is ordinary. |
| `({ load()! } given files())` | Grouped `given`. The block is ordinary. Write `({ { load()! } given files() })` to capture it. |
| `({ x: 1 })`, `({ x, y })` | A grouped record. |
| `({ load()! })!` | Capture, then propagate. Equivalent to the ordinary block. |

The type is `Result<T, E>`, where `E` collects the failures that reach the boundary. Complete the block under §8.3 with only the result layer available. A tail that is already a result is forwarded and its errors join `E`; any other normal value is wrapped in `Ok`, including an option. A block that cannot fail has type `Result<T, Never>`.

A capturing block is not a function. `return`, `break`, `continue` and the absence exit of `?` keep the targets they have outside the parentheses and leave the block without producing a result. Assignments update enclosing `mut` locations directly. An explicit `fn` inside the block remains its own boundary. Leaving the block cleans up the scopes opened within it before any arm of a surrounding match runs. The boundary installs no handler, adds no requirement, never resumes the failed work and never captures cancellation or a defect.

In the header of a `match`, `match { ... } { ... }` still matches the value of an ordinary block whose failures propagate.

### 8.5 Reification, forwarding and diagnostics

**Proposed.** Bind the original occurrence in an error context with `as`. A bare binding such as `err` in `Err(err)` receives the remaining error alternatives (§8.4). Use the binding alone to re-raise it, inside `Err` to capture it or as a diagnostic cause below. The payload fields can be used as ordinary values.

```telos
error ServiceUnavailable

fn translated(id: Int) -> Result<User, NotFound | ServiceUnavailable> requires Users {
    match require_user(id) {
        Ok(user) => user
        Err(NotFound(_) as err) => err
        Err(Unavailable(_) as err) => ServiceUnavailable caused_by err
    }
}
```

Bare `err` and postfix `!` preserve an occurrence. `NotFound(id)` creates a new one.

**Proposed cause syntax.** Write `NewError(args) caused_by err` (or `ServiceUnavailable caused_by err` for a nullary error). This is a single error construction. Attach the bound occurrence on the right as a diagnostic cause without raising it. The construction raises only the fresh replacement, or captures it in `Err(ServiceUnavailable caused_by err)`. Only the replacement enters the error set. Captured outcomes and causes obey lifetime and sharing checks. Trace collection is host-configurable. Inspection of origin, trace and occurrence identity requires a diagnostic capability to preserve purity.

**Core.** Named error unions are transparent aliases. Expand a named set with `..Name` in a union. Repeated identities merge. The alias cannot be constructed or matched as an additional error. A `|` before the first member is allowed and changes nothing. Expansion adds no wrapper and preserves occurrence identity on forwarding. Grouped declarations introduce individual nominal identities and a union of those identities.

```telos
error LookupError = NotFound | Unavailable
error RequestError = ..LookupError | ServiceUnavailable

error FileError {
    FileNotFound(path: String)
    PermissionDenied(path: String)
}
```

Recovering `FileNotFound` exhaustively from `FileError` leaves `PermissionDenied`.

### 8.6 Capturing several operations

Use a capturing block (§8.4) to retain the outcome of a sequence that runs now.

```telos
let outcome = ({
    let user = require_user(id)!
    user.name
})
```

`outcome` has type `Result<String, NotFound | Unavailable>`. Use a nested function when the sequence is delayed or repeated.

```telos
let load_name = fn {
    let user = require_user(id)!
    user.name
}
let outcome = load_name()
```

Its execution boundary also reifies failures, but only if its body can fail. It also receives any `return` or `?` in its body and hides enclosing loops. This requires no additional library combinator.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [7. One-shot continuations](07-continuations.md) · Next: [9. Structured concurrency and cleanup](09-concurrency.md)
<!-- spec-nav:end -->
