<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.23–12.24 Scoped actors, selective waiting](12h-acceptance-concurrency.md) · Next: [12.29 Modules and dynamic loading](12j-acceptance-modules.md)
<!-- spec-nav:end -->

### 12.25 Operation constructors and implementation patterns

| Case | Required outcome |
| --- | --- |
| Evaluate `Directory.Count` | Invoke the nullary operation once. |
| Evaluate `List.map(ids, Directory.Find)` | Perform one lookup per ID in order. |
| Execute `let user = Directory.Find(next_id())!?` | Evaluate the ID once, execute once, propagate failure then absence. |
| Bind `let answer = lookup(42)` | Perform one lookup immediately. Reading the answer never repeats it. |
| Install `MockDirectory` and execute `Directory.Find(42)` and `Directory.Find(7)` | Use the literal arm first, then the fallback for 7. Initialize once. |
| Place `Find(_)` before `Find(42)` | Reject the unreachable literal arm. |
| Override only `Find(42)` on a forwarded interface | Reject incomplete coverage of `Find`. Other operations may still forward. |
| Repeat a nullary clause or omit its only route | Reject the unreachable clause or missing route respectively. |
| Execute a request through an explicit receiver under a different default | Retain the receiver's identity and lifetime. |
| Put a leading pipe or a method-style `fn` before an operation clause | Reject the legacy spelling and suggest `Pattern => body`. |

### 12.26 Direct calls and inferred requirements

| Case | Required outcome |
| --- | --- |
| Evaluate §1 twice | Both calls yield `((10, 11), (12, 13))`. |
| Check `fn now() -> Instant { Clock.Now }` | Infer `requires Clock` without changing the result. |
| Add `requires {}` to that function | Reject the unresolved clock dependency. |
| Export an unannotated wrapper around `now()` | Include `Clock` in its public interface. |
| Add logging to an inferred public helper | Recheck callers with the expanded row. Preserve direct application. |
| Two mutually recursive helpers call each other and one reads the clock | Infer `Clock` for both absent local handling. |
| Return `fn { Clock.Now }` from an otherwise pure factory | Only invoking the returned closure needs a clock. |
| Supply both pure and effectful callbacks to generic map | Instantiate the row independently at each call. |
| Install a logger requiring a console around a logging callback | Replace the handled logger requirement with the console dependency. |
| Close an entry point with no provider for an outstanding capability | Report the missing capability and a call path. |
| Pass an operation answer to a callback parameter | Reject unless the answer is itself a compatible callback. |
| Apply `!` to a direct fallible call | Propagate exactly one result layer. |

### 12.27 Machines

These cases are provisional (§6.5 is **Proposed**).

| Case | Required outcome |
| --- | --- |
| Run `session()` from §6.5 with a working `bank` | `Authenticate` moves `Locked` to `Authenticated`. `Withdraw(50)` yields the receipt and keeps the account. `Logout` returns to `Locked`. |
| `Withdraw` while `Locked` | The caller gets `Err(NotAuthenticated)` and the state stays `Locked`. |
| Use `return NotAuthenticated` in the locked withdrawal clause | The operand fails before returning a transition. Deliver `Err(NotAuthenticated)` without committing. |
| Use `Err(NotAuthenticated)` as that clause’s transition | Reject the result value where a state and reply are required. |
| `Bank.Authenticate` fails inside the `Locked, Authenticate` clause | The caller gets the bank error. The state stays `Locked`. |
| `Bank.Withdraw` fails inside the `Authenticated` clause | The caller gets the error. The state is unchanged. No bank effect already performed is undone. |
| Install `Atm` twice with `given`, once nested in the other | Each installation starts at `Locked` with its own state. |
| Pass a live reference (`as a`, then `given a`) | The instance and its state are shared. No initialization runs again. |
| Check `initial` and setup | Evaluated once per installation, in the outer environment, before the first request. |
| Omit the clause for one `(state, operation)` pair | Reject the incomplete coverage. |
| Place a clause shadowing a later one | Reject the unreachable clause. |
| Return a bare state from a non-`Unit` operation | Reject. The clause needs `(state, reply)`. |
| Return a pair from a `Unit` operation | Reject. The clause returns the next state. |
| Return `Ok(receipt)` as the reply of a `Result<Receipt, E>` operation | Reject. Write `receipt`. |
| A bare error escaping a clause whose operation has no error layer | Reject the undeclared failure. |
| Append `, k` or `, _` after the operation in a paired machine clause | Reject. |
| Use `become`, an assignment to the state or a separate event declaration | Reject. These forms do not exist. |
| Write `Locked { Authenticate(pin) => … Logout => … }` and the equivalent paired `Locked, …` clauses | Identical dispatch, answers, coverage and diagnostics except for the source location. |
| Mix groups and paired clauses, with a paired clause between two groups | Accept. Clause order is the expanded source order. Earlier clauses shadow later ones as usual. |
| Group `Authenticated(account) as s { Withdraw(amount) => (s, receipt) }` | Accept. `s` is the current `Authenticated` state and `(s, receipt)` is a valid `(S, T)`. |
| Omit `Withdraw` for `Locked` when only groups are written | Reject the same incomplete coverage as for paired clauses. |
| Repeat `Withdraw(_)` twice in one group, or after a covering paired clause | Reject the unreachable clause. |
| Empty group, nested group, state pattern or continuation binding in a group clause | Reject. |
| A group clause that fails, or whose `Bank` call fails | The caller gets the failure and the state is unchanged, as for a paired clause. |
| A group clause that calls the machine's own operation | Reject or defect as for a paired clause. |
| Bind `account` in the head and again in `Withdraw(account)` inside the group | Reject the duplicate name. |
| `A \| B as s { … }` where only `B` has the alias | Reject. The alternatives bind different names. |
| `A as s \| B as s { … }` and `(A \| B) as s { … }` | Accept. `s` has the state type of the admitted cases. |
| `initial Locked` followed by `Authenticated(account) as s {` on the next line | Parse `Locked` as the whole initial value, then a group. |
| `initial Locked as s` | Reject. `as` is not an expression operator, and `given … as` needs a `given` operand. |
| `Locked, Withdraw(Money(n) as m) => …` | Accept. `m` aliases the argument component. |
| `Locked, Authenticate(pin) as o` or `Authenticate(pin) as o` in a group or `impl` clause | Reject. The operation pattern as a whole is a request, not a value, so only its argument components take `as`. |
| A group head `_ { Logout => Locked }` | Accept. It is `_, Logout => Locked`. |
| Call the machine's own operation from inside a clause | Reject when visible. Otherwise report a defect before the nested clause runs. |
| Declare `machine` at module level without a name, or with a canonical form | Reject. |
| Declare `machine Atm for ATM` or `machine Atm() for ATM` | Accept both as the same machine. A formatter writes the first. |
| Declare `machine atm() for ATM` and use it as `given atm()` | Accept. A formatter writes `machine Atm for ATM` and `given Atm`. |
| Declare `machine door() { effect = Open -> Unit … }` and evaluate `Door.Open given door()` | Accept. A formatter writes `machine Door { … }` and `given Door`. |
| Evaluate `(session() given Atm, session() given Atm)` | Each installation starts at `Locked`, as with `Atm()`. |
| Declare `machine Door { effect = Open -> Unit … }` and evaluate `Door.Open given Door` | Perform the operation of the effect `Door` and answer it with the machine `Door`. |
| Supply an inline machine with parameters by its name alone | Reject. The name of the effect is no implementation of it. |
| Mix inline `effect =` with `for E` | Reject. |
| Use different binder names in the alternatives of `P1 \| P2, Op` | Reject. |
| Call a state constructor from outside the machine | Reject unless the machine uses `state = T` for an existing `T`. |
| Run the `Game` machine in §6.5.1 for an illegal first move | `Err(IllegalMove)` and the state stays `Choosing(Black)`. |
| Complete a jump that can continue | `Jumping(player, at)`. The next `Move` must come from that piece. |
| `Winner` before and after `Resign` | `Err(InProgress)`, then `Ok` with the opponent of the resigner. |
| Supply `Board` outside `Checkers` and omit it elsewhere | Accept. The machine requires `Board` and discharges `Game`. |

### 12.28 Alias patterns

These cases are provisional (§2.3.6 is **Proposed**).

| Case | Required outcome |
| --- | --- |
| `match e { Click(p) as c => f(c, p) … }` | Accept. `c` is the whole matched value, `p` its payload. Existing `match` without `as` is unchanged. |
| `Click(p) \| Move(p) as e` | Parse as `Click(p) \| (Move(p) as e)` and reject the differing binders. |
| `Click(p) as e \| Move(p) as e` | Accept. Both alternatives bind `e` and `p`. |
| `(Click(p) \| Move(p)) as e` | Accept. `e` has the union of the two cases. |
| `Some(A \| B as e)` versus `Some((A \| B) as e)` | The first aliases `B` only and is rejected if `A` binds differently. The second aliases the payload. |
| `(x as a, y as a)`, `Some(x) as x` | Reject the duplicate name. |
| `..rest as r` | Reject. |
| `_ as x` and `y as x` | Accept. Both names denote the same value. |
| Alias an affine value and also bind an owned part | Reject. An alias of a reusable value is accepted. |
| Add `as` to an arm that is otherwise unreachable or non-exhaustive | The coverage result is unchanged. |
| Use `as` in an `impl` clause such as `Find(Id(n) as id) => …` | Accept. Binders are local to the clause. |
| Use `as` inside an `Err` pattern | Accept. The alias names the occurrence. |
| Use `as` in the state pattern of a machine clause | Accept. It names the whole matched state. |
| `e given x as a` in an arm body, and `Foo as f` in the arm's pattern | Both accepted and unrelated: one names an instance, the other a matched value. |
| `given` inside a pattern, or `as` after an expression that is not a `given` operand | Reject. |
| Pattern `x as y` where `y` shadows an outer name | Accept. The alias shadows as any binder does. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.23–12.24 Scoped actors, selective waiting](12h-acceptance-concurrency.md) · Next: [12.29 Modules and dynamic loading](12j-acceptance-modules.md)
<!-- spec-nav:end -->
