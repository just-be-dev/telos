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

### 12.26 Direct calls and inferred requirements

| Case | Required outcome |
| --- | --- |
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

### 12.27 State machines

`session` and `atm` are those of §6.5.

| Case | Required outcome |
| --- | --- |
| Run `session()` with a working `Bank` | `Authenticate` moves `Locked` to `Authenticated`. `Withdraw(50)` gives the receipt and keeps the account. `Logout` goes back to `Locked`. |
| `Withdraw` while `Locked` | The caller gets `Err(NotAuthenticated)`. The state stays `Locked`. |
| `Bank.Authenticate` fails in `or_stay` | The caller gets the bank's error. The state stays `Locked`. |
| Use `!` on that call without `or_stay`, or answer with a bare `NotAuthenticated` | Reject. The step's result has no error layer. |
| Leave out the arm for one state and operation | Reject, naming the pair. |
| Give the next state alone, or an answer of another type than the operation's | Reject. |
| Install `Machine<ATM>(Locked, atm)` twice, one inside the other | Each installation starts at `Locked` with its own state. |
| Install a live reference (`as a`, then `given a`) | The state is shared. |
| A step asks for the effect that its own `Machine` answers | The installation outside answers. |
| A step calls back to its own installation through a reference | A defect, before a second step runs. |
| Declare `machine Atm for ATM { … }` at the top level | Reject with one error at `machine` that names `std/machine`. |
| Write `let machine = 1` in a function | Accept. |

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
| Match `(Locked as s, ATM.Logout) => …` on a state and a request | Accept. `s` names the whole state. |
| `e given x as a` in an arm body, and `Foo as f` in the arm's pattern | Both accepted and unrelated: one names an instance, the other a matched value. |
| `given` inside a pattern, or `as` after an expression that is not a `given` operand | Reject. |
| Pattern `x as y` where `y` shadows an outer name | Accept. The alias shadows as any binder does. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.23–12.24 Scoped actors, selective waiting](12h-acceptance-concurrency.md) · Next: [12.29 Modules and dynamic loading](12j-acceptance-modules.md)
<!-- spec-nav:end -->
