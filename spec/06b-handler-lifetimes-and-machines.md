<!-- spec-nav:start -->
[Index](README.md) · Previous: [6. Parameterized handlers (6, 6.1)](06a-parameterized-handlers.md) · Next: [7. One-shot continuations](07-continuations.md)
<!-- spec-nav:end -->

### 6.2 Resource-backed handlers

```telos
fn file_logger(path: String, body) {
    File.open(path, fn(file) {
        let log = impl Logger {
            Info(message) => file.Write("[INFO] {message}")
        }
        body() given log
    })!
}
```

This example assumes `file.Write` is infallible. A fallible write would require an explicit policy or a fallible logger operation.

**Core.** The wrapper opens the file before constructing the installer. The installer handles logging while executing the supplied body. Opening failure skips the body. The file scope encloses the entire installation, so the logger is gone before the file closes. The wrapper reports the resulting failure to its caller.

This is the basic model for dependency construction. Plain higher-order functions can compose several installations. Shared initialization across a dependency graph and automatic dependency resolution remain optional library features.

### 6.3 Scoped lifetimes

**Core.** Identity selects an implementation. Lifetime bounds the use of a reference. One installation introduces both, but multiple distinct resources can share one lifetime. The compiler infers these bounds. Ordinary data uses garbage collection and needs no general ownership annotations.

An instance is valid inside its installation. Aliases may circulate within that lifetime. No result, outstanding requirement, retained callback, mutable store or host reference may carry that instance beyond its lifetime. The rule covers indirect captures, including hidden fields and borrowed results.

```telos
fn snapshot() {
    {
        let n = c.Next
        fn {
            n
        }
    } given CountingFrom(1) as c
}

fn invalid() {
    {
        fn {
            c.Next
        }
    } given CountingFrom(1) as c
}
```

`snapshot` returns a pure closure over an owned integer. Reject `invalid` because its closure retains `c`. Returning `c.Next` directly would return an owned integer. Returning `Effect<Counter>.Next` would produce an unbound description requiring a counter only on invocation.

| Value | May be copied? | May outlive the installation? |
| --- | --- | --- |
| Owned data with no scoped captures | Yes | Yes |
| Ordinary scoped instance or borrowed cursor | Yes, subject to resource rules | No |
| Closure capturing a scoped instance | If all captures permit it | No |
| One-shot continuation | No | Only while its suspended scopes remain live under transferred ownership |

**Core.** For a new installation check the handled expression under a fresh abstract identity and lifetime. For a rebound instance retain its existing bounds. A reference valid in the enclosing context may survive a temporary rebinding, subject to the original owner’s lifetime. Fix the external result and residual effect row outside those quantifiers. Check captures and writes separately so a closure returning `Unit` cannot hide a capability in a longer-lived cell. Reject code when safe use cannot be established. Diagnostics should point to both the introduction and the attempted escape.

Promoting a variable changes the storage lifetime of its cell only (§5.2). The lifetime of each capability stored in it remains independently checked.

### 6.4 Inferred capture tracking

**Core.** A capture summary bounds the tracked capabilities a value can retain, directly or through other values. A tracked root has a stable symbolic identity, a validity region and a sharing policy. Examples include scoped instances, mutable locations, borrowed host resources and fiber-local escape targets. Ordinary immutable data can be physically present in a closure without contributing a tracked root. No source capture annotation, explicit boxing or new ownership keyword is required.

For a function, infer these facts independently and retain them in the checked interface of a separately compiled module.

| Fact | Question at a use site |
| --- | --- |
| Value type and multiplicity | What can be passed or returned, and can the value be duplicated? |
| Closure captures | What does retaining the function value keep reachable? |
| Invocation effects | What operations can a call perform, including through explicit and default instances? |
| Result captures | What can the returned value retain as a function of arguments, captured values and resolved defaults? |
| Retention constraints | What can be stored or transferred beyond the call, and for how long? |

```telos
{
    let get_db = fn {
        db
    }
    let load = fn {
        db.Query("users")
    }
    let current = Effect<Database>.Query("users")
    let cursor = Effect<Database>.Cursor("users")
} given Postgres(url) as db
```

For these examples assume rows and errors are owned and a cursor borrows its connection. The installation bound to `db` is explicit. Write `D` for the default database chosen at each invocation.

| Value | Captures | Execution uses | Result may retain |
| --- | --- | --- | --- |
| `get_db` | `db` | Nothing | `db` |
| `load` | `db` | `db` | Nothing |
| `current` | Nothing | Default Database | Nothing |
| `cursor` | Nothing | Default Database | `D` |

`cursor` can leave this installation. A cursor produced by invoking it here may not. The compiler must substitute the selected instance into the result summary, including through wrappers. Bindings for opaque host operations must specify ownership, borrowing, sharing and retention. Unknown contracts cannot justify an escape.

#### 6.4.1 Propagation through data and generic calls

- **Transitivity.** The reachable roots of a composite include those of every retained component. Keep separate summaries for immutable record fields, tuple positions and each possible variant payload, including `Option`, both sides of `Result` and diagnostic causes. Projecting an owned field can yield an empty set even when another field borrows a resource. Refine a tagged value after a successful pattern test.
- **Alternatives.** At a join, union possible roots at corresponding positions. For a dynamic index use the union of possible elements. Reuse stable symbolic identities for aliases. If `chosen` selects either `a` or `b`, two copies of `chosen` refer to the same selection. Distinct executions of a generative installation remain distinct even at the same source site. Conservatively include either possible root in effect and lifetime checking.
- **Generic calls.** Quantify over capture summaries along with generic values. `identity(x)` preserves the entire summary of `x`. A pair preserves both projections. A function creating a closure over its argument transfers that argument's retained roots into the closure. An invocation that merely reads an owned field need not retain the whole argument in its result. Track effects of invocation separately.
- **Mutation.** Set a conservative retention bound for each mutable location, shared across aliases. Require every write to satisfy it, even when another write might overwrite that value later. Reads include every possible retained root. Promotion to a longer-lived cell rechecks all writes. Promotion never lengthens the lifetime of its contents.

```telos
fn make_reader(db: Database) {
    fn {
        db.Query("users")
    }
}

fn count_only() {
    {
        let bundle = { count: 42, reader: make_reader(db) }
        bundle.count
    } given Postgres(url) as db
}
```

The reader may leave `make_reader` because the caller owns `db`. Returning `bundle` from `count_only` would retain that local installation. Returning `bundle.count` is safe.

#### 6.4.2 Scope and transfer checks

To move a value to a destination, every reachable borrowed root must outlive the destination. Apply this rule to returns, stores, callback retention, error paths, operation arguments and native handles. A diagnostic should show the path from the escaping value to the root and the scope where it expires. When confinement cannot be proved, reject the transfer.

A child task must check the closure, its actual arguments and the evidence resolved for its default requirements against the lifetime and sharing policy of the owning task scope. Check the outcome separately when it crosses back. Multiplicity is an additional constraint. An authorized move of an affine value does not permit copying it.

For suspended paths, distinguish borrowed outer roots from owned inner scopes. Capturing a path moves the inner cleanup obligations to the continuation. Outer borrows still limit its lifetime. An operation clause cannot retain a borrow from the path beyond resumption or disposal without proof of continued validity. Reject uncertain transfers conservatively. Discard unwinds owned scopes once (§7).

Run these checks before erasing capability identities. Capture tracking bounds reachability, escape analysis identifies possible destinations and liveness determines what remains needed at each execution point. The compiler may erase checked summaries from execution while retaining metadata needed for host validation, tracing and suspension.

### 6.5 State machines

**Core.** A state machine is an ordinary implementation that keeps its state in a `mut` (§6). `Machine` in [`std/machine`](../lib/std/README.md#stdmachine) is one for any effect (§5.6.8). It takes the first state and a step function. The step gets the state and the request, an [`Effect<F, A>`](05b-generic-effects-and-rows.md#59-typed-operation-descriptions), and gives the next state and the answer. The step has a [generic function type](05b-generic-effects-and-rows.md#510-generic-function-types), since each operation has an answer type of its own.

```telos
import std/machine {Machine, or_stay}

error NotAuthenticated

effect ATM =
    | Authenticate(pin: String) -> Result<Unit, BankError>
    | Withdraw(amount: Money) -> Result<Receipt, BankError | NotAuthenticated>
    | Logout -> Unit

type Atm = Locked | Authenticated(account: Account)

let atm = Machine<ATM>(Locked) fn(state, request) {
    match (state, request) {
        (Locked, ATM.Authenticate(pin)) => or_stay(state) {
            let account = Bank.Authenticate(pin)!
            (Authenticated(account), ())
        }
        (Authenticated(account), ATM.Withdraw(amount)) => (state, Bank.Withdraw(account, amount))
        (Locked, ATM.Withdraw(_)) => (state, Err(NotAuthenticated))
        (Authenticated(_), ATM.Authenticate(_)) => (state, Ok(()))
        (_, ATM.Logout) => (Locked, ())
    }
}

fn session() {
    ATM.Authenticate("1234")!
    let receipt = ATM.Withdraw(50)!
    ATM.Logout
    receipt
}

fn main() {
    session() given { atm, CityBank(connection) }
}
```

1. The state is written when the step returns, before the answer is delivered. A defect or a cancellation in the step leaves it as it was. What the step already asked of other effects isn't undone.
2. An answer is the operation's whole declared answer, such as `Err(NotAuthenticated)`. An error can't leave the step, because the pair that it gives has no error layer. `or_stay` runs a transition that can fail. Its error becomes the answer, and the state stays.
3. The `match` has to cover every operation in every state (§2.3.4, §5.9.1).
4. A request in the step goes outside the installation, as in any clause (§6.1). A request to the same installation from inside its own clause, through a reference or a callback, is a defect. That goes for every implementation but a canonical one.
5. A module-level `let` names a machine (§11.5). Each `given` that installs it starts in the first state. The state belongs to one installation and one fiber (§9.2). Tasks share it through an `actor` (§9.4).

`machine` isn't a keyword. `machine Name` at the top level is rejected with one error, which says to write a step function and install it with `Machine`.

<!-- spec-nav:start -->
[Index](README.md) · Previous: [6. Parameterized handlers (6, 6.1)](06a-parameterized-handlers.md) · Next: [7. One-shot continuations](07-continuations.md)
<!-- spec-nav:end -->
