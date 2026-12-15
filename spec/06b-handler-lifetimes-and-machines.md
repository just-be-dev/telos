<!-- spec-nav:start -->
[Index](README.md) · Previous: [6. Parameterized handlers (6, 6.1)](06a-parameterized-handlers.md) · Next: [7. One-shot continuations](07-continuations.md)
<!-- spec-nav:end -->

### 6.2 Resource-backed handlers

```text
fn file_logger(path: String, body) {
    File.open(path, fn(file) {
        let log = impl Logger {
            Info(message) => file.Write("[INFO] {message}")
        }
        body() with log
    })!
}
```

This example assumes `file.Write` is infallible. A fallible write would require an explicit policy or a fallible logger operation.

**Core.** The wrapper opens the file before constructing the installer. The installer handles logging while executing the supplied body. Opening failure skips the body. The file scope encloses the entire installation, so the logger is gone before the file closes. The wrapper reports the resulting failure to its caller.

This is the basic model for dependency construction. Plain higher-order functions can compose several installations. Shared initialization across a dependency graph and automatic dependency resolution remain optional library features.

### 6.3 Scoped lifetimes

**Core.** Identity selects an implementation. Lifetime bounds the use of a reference. One installation introduces both, but multiple distinct resources can share one lifetime. The compiler infers these bounds. Ordinary data uses garbage collection and needs no general ownership annotations.

An instance is valid inside its installation. Aliases may circulate within that lifetime. No result, outstanding requirement, retained callback, mutable store or host reference may carry that instance beyond its lifetime. The rule covers indirect captures, including hidden fields and borrowed results.

```text
fn snapshot() {
    {
        let n = c.Next
        fn() { n }
    } with counting_from(1) as c
}

fn invalid() {
    {
        fn() { c.Next }
    } with counting_from(1) as c
}
```

`snapshot` returns a pure closure over an owned integer. Reject `invalid` because its closure retains `c`. Returning `c.Next` directly would return an owned integer. Returning `describe Counter.Next` would produce an unbound description requiring a counter only on invocation.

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

```text
{
    let get_db = fn() { db }
    let load = fn() { db.Query("users") }
    let current = describe Database.Query("users")
    let cursor = describe Database.Cursor("users")
} with postgres(url) as db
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

```text
fn make_reader(db: Database) {
    fn() { db.Query("users") }
}

fn count_only() {
    {
        let bundle = { count: 42, reader: make_reader(db) }
        bundle.count
    } with postgres(url) as db
}
```

The reader may leave `make_reader` because the caller owns `db`. Returning `bundle` from `count_only` would retain that local installation. Returning `bundle.count` is safe.

#### 6.4.2 Scope and transfer checks

To move a value to a destination, every reachable borrowed root must outlive the destination. Apply this rule to returns, stores, callback retention, error paths, operation arguments and native handles. A diagnostic should show the path from the escaping value to the root and the scope where it expires. When confinement cannot be proved, reject the transfer.

A child task must check the closure, its actual arguments and the evidence resolved for its default requirements against the lifetime and sharing policy of the owning task scope. Check the outcome separately when it crosses back. Multiplicity is an additional constraint. An authorized move of an affine value does not permit copying it.

For suspended paths, distinguish borrowed outer roots from owned inner scopes. Capturing a path moves the inner cleanup obligations to the continuation. Outer borrows still limit its lifetime. An operation clause cannot retain a borrow from the path beyond resumption or disposal without proof of continued validity. Reject uncertain transfers conservatively. Discard unwinds owned scopes once (§7).

Run these checks before erasing capability identities. Capture tracking bounds reachability, escape analysis identifies possible destinations and liveness determines what remains needed at each execution point. The compiler may erase checked summaries from execution while retaining metadata needed for host validation, tracing and suspension.

### 6.5 Machines: state-dependent implementations

**Proposed.** A `machine` is a named implementation whose clauses are selected by the instance's current state as well as by the operation. It adds no handler kind, event system, message protocol or concurrency model. Installation, lookup, lifetime and `requires` follow §§3.4 and 6.1 unchanged. A machine installer has the contract `Impl<…, E>` for the effect `E` it implements (§6.1.8).

```ebnf
machine_decl     = "machine" identifier parameters "for" effect_interface "{" machine_body "}"
                 | "machine" identifier parameters "{" inline_effect machine_body "}"
inline_effect    = "effect" "=" operation_case { operation_case }
machine_body     = state_decl { statement } initial_decl machine_item { machine_item }
machine_item     = machine_clause | clause_group
state_decl       = "state" "=" ( state_case { state_case } | type )
state_case       = "|" Constructor [ "(" field { "," field } ")" ]
initial_decl     = "initial" expression
machine_clause   = state_patterns "," operation_pattern "=>" ( expression | block )
state_patterns   = state_pattern { "|" state_pattern }
clause_group     = state_patterns "{" group_clause { group_clause } "}"
group_clause     = operation_pattern "=>" ( expression | block )
```

`state_pattern` is an ordinary pattern (§2.3), so it may carry an alias: `Authenticated(account) as s`. `as` binds tighter than `|` (§2.3.6). Write `A as s | B as s` or `(A | B) as s`.

`operation_case` and `operation_pattern` are the forms of §§5 and 6. `machine atm() for ATM { … }` implements the existing effect `ATM`. The inline form declares the effect in place. It is sugar for a separate `effect` declaration whose name is the machine name with an upper-case first letter, so `machine atm()` declares `Atm`. Use the external form to choose another name. A machine has no canonical form: reject a machine without a name or a parameter list.

**State.** `state = | A | B(x: T)` declares a nominal tagged union (§2.3.3) private to the machine. Its constructors are visible only in `initial` and in clause patterns and bodies. Callers can neither name nor observe the state. `state = T` instead uses an existing type, whose constructors keep their ordinary visibility. A machine has exactly one state value per instance.

**Initialization.** Evaluate arguments, then run the statements between `state` and `initial` once, then evaluate `initial` once. All of this happens in the outer environment of the `with` (§3.4.2). Parameters and setup bindings are visible in `initial` and in clauses. Setup and `initial` cannot select the new instance as their own default or read its state. Failure in any of them skips the left operand and releases acquisitions. Each installation initializes its own state, so `machine` instances never share state unless a live reference is supplied.

**Dispatch.** Dispatch by nominal operation identity, then try the clauses for that operation in source order. A clause matches when its state pattern matches the current state and its operation pattern matches the evaluated arguments. Execute only the first match. Patterns bind immutable locals for that clause. In `P1 | P2, Op(…)` every alternative must bind the same names with the same types. Apply the usefulness and exhaustiveness checks of §2.3.4 to the pair (state, arguments) of each operation. Reject an operation with an uncovered state and an unreachable clause. Refuse an operation in a state by writing a clause that fails (below). Reject `with resume` clauses in a machine. A clause is an ordinary returning clause. Group the clauses with the same state pattern only for notation: they dispatch exactly as the paired clauses they expand to.

**Grouped clauses.** A `clause_group` states a state pattern once for several operations. It is only source sugar for paired clauses. Expand each group in place, in source order: every `group_clause` `Op(…) => body` becomes the paired clause `head, Op(…) => body`, where `head` is the group's state patterns with any alias. The expanded clauses take the place of the group among its neighbours, so groups and paired clauses may be mixed freely in any order and the whole body has one clause order. Dispatch, matching, the first-match rule, coverage, usefulness, transitions, commit, failure, requirements and self-call rules (all above and below) apply to the expansion and nowhere else. A group has no state of its own, does not evaluate its head, and cannot be named, nested or given statements. Reject an empty group, a nested group, a state pattern inside a group clause, and `with resume`. Diagnostics for an expanded clause point to the group clause and name its head.

The head's bindings, including an alias, are visible in every group clause body together with that clause's operation bindings. They form one scope per expanded clause, so a name used by the head and an operation pattern is a duplicate and is rejected (§2.3.6). The alias is the whole state value matched, typed as the narrowed state case. A head with alternatives follows the alternative rule above: each alternative binds the same names, and an alias must cover every alternative.

```text
machine atm() for ATM {
    state =
        | Locked
        | Authenticated(account: Account)

    initial Locked

    Locked {
        Authenticate(pin) => {
            let account = Bank.Authenticate(pin)!
            Authenticated(account)
        }
        Withdraw(_) => NotAuthenticated
    }
    Authenticated(account) as s {
        Withdraw(amount) => {
            let receipt = Bank.Withdraw(account, amount)!
            (s, receipt)
        }
        Authenticate(_) => s
    }
    _, Logout => Locked
}
```

This is the same machine as the one above, except that `Authenticate(_) => s` returns the matched state. It expands to the paired clauses `Locked, Authenticate(pin)`, `Locked, Withdraw(_)`, `Authenticated(account) as s, Withdraw(amount)`, `Authenticated(account) as s, Authenticate(_)` and `_, Logout`, in that order, and so has the same coverage and answers.

**Syntax check.** A clause or group begins at the start of a line after `initial` and each previous item. `initial` takes one expression, which ends at the end of its line unless the line continues by §3.2.2 or is incomplete. So in `initial Locked` followed by `Locked {`, the first `Locked` is the whole initial value. After the state patterns, the next token chooses the form: `,` starts a paired clause, `{` starts a group, and `as` continues the last state pattern. A constructor or tuple pattern takes `(…)` and never `{`, so `Locked {` is not read as a constructor with a body. The `as` of a state pattern is not the `as` after a `with` operand: the latter appears only in an expression, and the head begins a new line. `Authenticated(account) as s {` is therefore unambiguous after `initial`, after a paired clause and after another group.

**Transition.** Let `S` be the state type and `T` the success payload of the operation's declared answer, taken structurally under §8.3.1. The clause value is checked as follows.

| Declared success payload `T` | Clause value | Operation answer |
| --- | --- | --- |
| `Unit` | `S`, the next state | `()` or `Ok(())` as the answer shape requires |
| any other type | `(S, T)`, the next state and the reply | the reply, with `Some` or `Ok` inserted under §8.3.2 |

The rule keys on the declaration, never on the shape of the value. Write the reply as a plain `T`. An already wrapped `Ok(…)` or `Some(…)` is not a reply. The state is never assigned and there is no `become`. A clause reads the state only through its state pattern, and the next state is its value.

**Commit and failure.** The instance keeps one private state cell. On a request, read it, run the selected clause in the implementation's outer environment (§6.1), and write the next state only when the clause completes normally. The write happens before the answer is delivered. A bare error or bound occurrence, the failure branch of `!` and the absent branch of `?` skip the transition when they exit the clause. The caller receives the failure or absence as the operation's `Err` or `None`, subject to the declared answer (§7.2), and the state is unchanged. Cancellation, defects and other transfers out of the clause also leave the state unchanged. An explicit `Err(e)` is data, not a substitute for a transition. Only the state cell is covered. Effects the clause already performed, such as a bank call, writes through captured `mut` cells and external operations, are not undone. A clause that must be all-or-nothing orders its effects so the fallible step comes last. A `return` in a clause targets the clause and takes the value shape of the table above.

**Requirements and calls.** Clauses, setup and `initial` use direct calls. The compiler infers their requirements as for `impl`. An optional `requires` row after `for E` bounds them. A call in a clause such as `Bank.Authenticate(pin)!` resolves in the environment outside the installation (§6.1), so a machine cannot satisfy its own requirement. The machine installation discharges `E` and leaves the rest.

**Self calls.** A clause runs to completion with the old state, and the new state is not yet visible. A request from a clause to its own instance, by default lookup from a nested supplier or through a captured reference, would observe stale state. Reject it when the check sees it at compile time and report a defect at runtime before the nested clause runs. A request to a different instance of the same machine is ordinary. Helper functions are ordinary and receive the pattern bindings as arguments.

**Scope and fibers.** The state cell is fiber-local like a handler's `mut` (§9.2). Its clauses are ordinary returning clauses, so `actor` (§9.4) can own a machine installation to share it. Nothing else changes about actors. The reference given by `as` has the lifetime of the installation.

```text
error NotAuthenticated

effect ATM =
    | Authenticate(pin: String) -> Result<Unit, BankError>
    | Withdraw(amount: Money) -> Result<Receipt, BankError | NotAuthenticated>
    | Logout -> Unit

machine atm() for ATM {
    state =
        | Locked
        | Authenticated(account: Account)

    initial Locked

    Locked, Authenticate(pin) => {
        let account = Bank.Authenticate(pin)!
        Authenticated(account)
    }
    Authenticated(account), Withdraw(amount) => {
        let receipt = Bank.Withdraw(account, amount)!
        (Authenticated(account), receipt)
    }
    Locked, Withdraw(_) => NotAuthenticated
    Authenticated(account), Authenticate(_) => Authenticated(account)
    _, Logout => Locked
}

fn session() {
    ATM.Authenticate("1234")!
    let receipt = ATM.Withdraw(50)!
    ATM.Logout
    receipt
}

fn main() { session() with atm() with bank(connection) }
```

The machine requires `Bank` (supplied by the outer `with`) and discharges `ATM`. `session` requires `ATM`. `main` returns `Result<Receipt, BankError | NotAuthenticated>` with nothing outstanding. A bank failure in `Authenticate` leaves the state `Locked`. `Withdraw` before `Authenticate` fails with `NotAuthenticated` and the machine stays `Locked`.

#### 6.5.1 Checkers

The game state is the machine state. The effect has one fallible unit operation, one reply operation and one infallible one.

```text
error IllegalMove(reason: String)
error GameOver
error InProgress

effect Game =
    | Move(from: Square, to: Square) -> Result<Unit, IllegalMove | GameOver>
    | Resign -> Unit
    | Winner -> Result<Player, InProgress>

machine game() for Game {
    state =
        | Choosing(player: Player)
        | Jumping(player: Player, piece: Square)
        | Over(winner: Player)

    initial Choosing(Black)

    Choosing(player), Move(from, to) => {
        check_move(player, None, from, to)!
        match apply_move(player, from, to) {
            Again(at) => Jumping(player, at)
            Ended => Choosing(opponent(player))
        }
    }
    Jumping(player, piece), Move(from, to) => {
        check_move(player, Some(piece), from, to)!
        match apply_move(player, from, to) {
            Again(at) => Jumping(player, at)
            Ended => Choosing(opponent(player))
        }
    }
    Over(_), Move(_, _) => GameOver

    Choosing(player) | Jumping(player, _), Resign => Over(opponent(player))
    Over(winner), Resign => Over(winner)

    Over(winner), Winner => (Over(winner), winner)
    Choosing(_) | Jumping(_, _), Winner => InProgress
}
```

`check_move` returns `Result<Unit, IllegalMove>` and `apply_move` returns `Outcome` and needs `Board`, so `game()` requires `Board`. An illegal move fails and leaves the player to move. A failure after `apply_move` has written the `Board` would keep those writes and leave the state unchanged, which is why `check_move` runs first. A helper outside the machine cannot name its private state type, so transitions are written inline or return a tuple that the clause maps. 

**Prototype.** The current prototype has `impl` with literal, `_` and binder patterns, tuples and no `match`, tagged unions, `Result`, `!`, intrinsic failure, `as` patterns or clause groups. `machine`, grouped clauses and alias patterns are therefore design targets there, and `examples/checkers/checkers.telos` cannot use any of these forms yet. A first implementation can expand clause groups to paired clauses first, then lower `machine` to `impl` with a private `mut` state cell. It can lower `P as x` to `P` plus a binding of the matched component to `x`, which is exact where state payloads are limited as below. It can restrict state payloads to `Int`, `Bool`, `String` and tuples and encode the constructors by an `Int` tag. Dispatch is first match over clauses in source order, with the state cell tested before the argument patterns. Failure and commit are only meaningful where the prototype has a failure mechanism, so it can implement the commit on normal completion and skip commit when the clause throws. These restrictions are prototype choices, not part of the design.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [6. Parameterized handlers (6, 6.1)](06a-parameterized-handlers.md) · Next: [7. One-shot continuations](07-continuations.md)
<!-- spec-nav:end -->
