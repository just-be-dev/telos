<!-- spec-nav:start -->
[Index](README.md) · Previous: [11.5–11.6 Modules and dynamic loading](11b-modules.md) · Next: [12.1–12.3 Durability, determinism, cross-target](12b-acceptance-durability-determinism-targets.md)
<!-- spec-nav:end -->

## 12. Acceptance examples

These are expected outcomes. Cases involving proposed rules are provisional.

| Case | Expected outcome |
| --- | --- |
| End a block with `n = 2` after `mut n = 1` | The assignment and block yield `()`. |
| Evaluate the mixed binding block in §2.1 | Returns `21`. Neither local name escapes. |
| Check `true ? 42` | Infer `Int?`. Reject a plain `Int` destination without a fallback. |
| Use `break 1` and `break "done"` on reachable paths of one loop | Reject incompatible result types. |
| Evaluate `List.map([1, 2], fn(x) { x + 1 })` | Return `[2, 3]` through ordinary application. |
| Check `sum` in §5.1 against `-> Int` | Accept. The private cell stays local. |
| Introduce a private `mut` under a default state handler | Default operation lookup is unchanged. |
| Initialize a local variable from `Clock.Now` | Retain `Clock` unless separately handled. |
| Invoke the counter aliases in §5.2 | Obtain `(1, 2, 1)`. Each call selects one explicit Counter installation. |
| Return a closure that only reads a captured `mut` | Promote the cell. Reject an empty invocation row. |
| Return a closure over an owned integer snapshot instead | No effect requirement from the original location. |
| Return a closure retaining a scoped database through a promoted cell | Reject the lifetime escape. |
| Update `a.x` in §5.3 | Obtain `(2, 1)`. Reject the assignment if `a` is immutable. |
| Evaluate `List.filled(3, 0)`, `List.filled(0, "x")` and `List.filled(-1, 0)` (§5.3.1) | Obtain `[0, 0, 0]` and `[]`. The negative count is a defect at the call. |
| Infer `List.filled(8, List.filled(8, 0))` | Type `List<List<Int>>`. |
| Read `[10, 20, 30][1]`, `xs[-1]`, `xs[3]` for a three-element `xs`, and index 0 of an empty `List<Int>` | Obtain `20`. Each other read is a defect at its `[`. |
| Read `List.get([10, 20], 1)`, `List.get([10, 20], 2)` and `List.get([10, 20], -1)` | Obtain `Some(20)`, `None` and `None`. |
| Index a `String`, a tuple or a record, or use a `Bool` index | Reject the type mismatch. |
| Write `grid[0][0] = 1` after `mut grid = List.filled(8, List.filled(8, 0))` | `grid[1][0]` remains `0`. |
| Write `copy[0] = 99` after `let original = [1, 2, 3]` and `mut copy = original` | `original[0]` remains `1`. |
| Write `xs[0] = 1` through a `let`, a parameter or `f()[0]` | Reject. |
| Write `"text"` into a `List<Int>` element | Reject the type mismatch. |
| Evaluate `order_demo` in §5.3.1 | Obtain `("rcv", [[0, 0], [5, 0]])`. Each index and the value run once. |
| Write `grid[1][9] = mark("v", 5)` on a 2×2 grid | `mark` runs once, then a defect at the second `[`. Cleanup observes `grid` unchanged. |
| Parse `xs` and `[0]` on consecutive lines | Two statements: a variable, then a list literal. |
| Parse `xs?[0]` or `grid[1, 2]` | Reject. Suggest `(xs?)[0]` or `grid[1][2]`. |
| Evaluate `[0, ..[1, 2], 9, ..[]]` (§2.3.10) | Obtain `[0, 1, 2, 9]`. Each part runs once, from left to right. |
| Evaluate `[..xs, change(), ..xs]` where `change` assigns to `xs` | The first spread has the old items, the second the new ones. |
| Spread a `Range`, an `Int?` or a `List<String>` into a `List<Int>` | Reject the type mismatch. Say that only a list spreads for the first two. |
| Match `[]`, `[7]`, `[0, 5]` and `[1, 2, 3]` with the arms `[]`, `[0, ..]`, `[_]`, `[a, .., z]` | Take the first, third, second and fourth arm. |
| Match `[1, 2, 3]` with `[first, ..rest]`, and `[1]` with it | Bind `rest` to `[2, 3]` and to `[]`. |
| Match a list with only `[]` and `[_, _, ..]` | Reject. Name the missing `[_]`. |
| Compare two `Money` that differ only in what their `Equal` leaves out (§2.3.11), bare, in a list, in a record and through a type parameter | Equal each time. |
| Install a named `Equal<Int>`, or let an `Equal` require `Log` | Reject. |
| Interpolate a record with a list of `Money` | Text through `Display<Money>`, with nothing imported for the record. |
| Interpolate a function | Reject. It has no `Display`. |
| Compare two values of type `T` in a body with `requires {}` | Reject. `Equal<T>` is missing. |
| Evaluate `"～" < "😀"` | `true` on every target. |
| Add `[a, b]` after `[] \| [_]` and `[_, ..]` | Reject the unreachable arm. |
| Write `let [first, ..rest] = xs`, or two `..` in one list pattern | Reject. |
| Evaluate `xs = [..xs, 3]` after `let before = xs` | `before` has the old items. |
| Evaluate `xs = [..xs, bad()!]` where `bad` fails | `xs` has the old items. |
| Read a parent variable via a promoted closure in a child | Reject the fiber-local capture. |
| Run the snapshot example in §9.2 | Obtain `20` on success. |
| Check `require_user` against `-> Result<User, _> requires _` | Infer `NotFound` and `Unavailable` as alternatives and require `Users`. |
| Check the same body against `-> User requires _` | Reject unhandled expected failures. |
| Check the same body against `-> Result<User, _>` | Reject the missing `Users` requirement. |
| Use `String` or an ordinary record as the error argument of `Result` | Reject the error kind mismatch. |
| Use `Fail<NotFound>` in the capability row | Reject and suggest `Result<A, NotFound>`. |
| Evaluate `let x = NotFound(1)` inside a fallible function | The initializer has type `Never`. Raise `NotFound(1)` without binding `x` or running the body. |
| Initialize `let r: Result<Int, NotFound> = Err(NotFound(1))` | Bind the result and continue without a transfer. |
| Evaluate `Err(NotFound(read_id()!))` when `read_id` fails | Propagate the original failure once. Construct no `NotFound`. |
| Evaluate `NotFound(1)` inside a callback declared to return `Int` within an outer function that handles it | Reject the callback. Its failure cannot skip the callback boundary. |
| Use `NotFound` as an ordinary return type or construct `Err("missing")` | Reject the kind mismatch. |
| Match two distinct error declarations with identical fields | Dispatch by nominal identity. |
| Run `display_name` for a missing user | Return `"Guest"`. An unavailable service still propagates `Unavailable`. |
| Cancel a computation inside a fallible function | Propagate cancellation without constructing `Err`. |
| Cancel a run while an acquire waits for its answer (§9.7), then answer | Skip the use. Release once, then end as cancelled. |
| Answer an acquire and let its sibling fail, in either order or together | Release once. The scope gives the sibling's failure. |
| Cancel at the second request of an acquire | Finish the acquire, then release. |
| Cancel an acquire or a release that then leaves through an outer exit | End as cancelled. Skip what follows the target of the exit. |
| Bind `let r = (require_user(id))` for a missing user | Store `Err(NotFound(id))` and continue. |
| Evaluate `(require_user(id))!` for the same input | Skip subsequent work and preserve the occurrence. |
| Return a matching result directly from a fallible function | No duplicate `Ok` wrapper. |
| Evaluate a fallible installation with or without an explicit receiver | Retain the same full result. |
| Return `Err` before invoking the callback | Skip the callback and return the failure. |
| Apply `!` to a wrapper outcome of `Ok(Err(inner))` | Yield `Err(inner)` as data. |
| Pass a result as the callback argument of an infallible wrapper | The binding retains the result. |
| Compare `work()` and `work()!` for a fallible callback | Retain the outcome or propagate failure respectively. |
| Evaluate `retry(3, fetch)!` | Retry failed attempts and propagate a final failure. |
| Discard a fallible statement under §8.2 | Require explicit discard or handling. |
| Match a `Result<Int, NotFound \| Unavailable>` with `Ok(n) => n`, `Err(NotFound(_)) => 0` and `Err(err) => err` | `err` has only `Unavailable`. The match raises only that error. |
| Guard the `NotFound` arm above without covering its complement | `err` has both alternatives. |
| Omit the `Err(err)` arm above | Reject the match as not covering `Err(Unavailable)`. |
| Match `Result<Int, Never>` with only `Ok(n) => n` | Accept. |
| Bind `let r = try { require_user(id)!.name }` for a missing user, with `try` of §8.4 | Store `Err(NotFound(id))` and continue. |
| Evaluate `try { Ok(1) }` as a `Result<Int, Never>` | `Ok(1)`. |
| Evaluate `try { require_user(id) }` | Forward the result with one result layer. |
| Compare `({ load()! })`, `f({ load()! })`, `({ load()! }, 1)` and `({ load()! } given Files)` | Parentheses only group. Each failure propagates to the surrounding boundary. |
| Evaluate `(NotFound(1))` or `match { load()! } { ... }` | The parentheses or header block are no boundary. The failure propagates. |
| Raise in a recovery arm | The failure leaves the match and is not matched by its arms. |
| Parse `load() catch { ... }` | Reject. Suggest a `match` on the result. |
| Evaluate `err` in an `Err(err)` match arm | Type as `Never` and re-raise the same occurrence to the surrounding boundary. |
| Capture that binding with `Err(err)` | Produce a result normally, preserving occurrence and source. |
| Translate `Unavailable` with `ServiceUnavailable caused_by err` under §8.5’s proposal | Raise only a fresh `ServiceUnavailable` with the original occurrence as diagnostic cause. |
| Drop a failed child handle | The owning scope still accounts for failure. |
| Invoke `main` from §1 twice | Both calls return `((10, 11), (12, 13))`. |
| Under `CountingFrom(1)`, call `Next`, run `pair` under `CountingFrom(8)`, then call outer `Next` | Values are `1`, `(8, 9)`, `2`. |
| Bind `let f = pair` and evaluate `f() given CountingFrom(5)` | Return `(5, 6)`. |
| Evaluate `roll() given SeededRandom(42)` | Supply `Random` and retain `Logger`. |
| Declare `effect Default<T> = Value -> T` (§5) | Accept. Identical to `effect Default<T> = \| Value -> T`. |
| Declare `effect E =` with `A -> Int` on the next line (§5) | Reject the syntax. A case on its own line starts with `\|`. |
| Declare `effect E = A B`, `effect E = \| \| A`, `effect E = A \| \| B` or `effect E = A \|` | Reject the syntax. Only the first `\|` is optional. |
| Declare `type T = A(Int) \| B` or `type T = \| A(Int) \| B` (§2.3.3) | Accept. Both declare the same union. |
| Declare `type T = Int` and `type U = \| Int` | `T` is an alias of `Int`. `U` is a union whose constructor is named `Int`. |
| Declare `type T =` with `A(Int)` on the next line, or `type T = \| \| A` | Reject the syntax. |
| Bind `Task.scope(fn(tasks) { ... })` | Accept. Both `tasks` and the default address one scope. |
| Fork into the scope of the parent from a child, by its name or with `Task.Fork` | Reject. A child forks into a scope that it opened itself. |
| Supply an ordinary callback as the right operand of `given` | Reject the missing implementation contract. |
| Run `sample()` in §6.1 | Returns `(10, (50, 11, 51), 12)`. |
| Remove an unused binding from a handler installation | Default routing and initialization count stay unchanged. |
| Return the closures in §6.3 | Accept `snapshot` and reject `invalid`. |
| Store a local instance in a longer-lived mutable cell | Reject the write, including through an alias. |
| Run `first_negative([2, -3, -4])` in §7.1 | Yield `Some(-3)` and stop before visiting `-4`. |
| Target an outer loop with `continue` or `break` inside a file callback | Reject the transfer across the function boundary. |
| Invoke an enclosing boundary exit through `retry` and a resource manager | Release once and skip further attempts. |
| Invoke a parent boundary exit in a forked child | Reject the cross-fiber transfer. |
| Leave a `given` by an `exit`, `return`, `?` or `break` when a clause of its implementation has a child resume the continuation | Reject the cross-fiber transfer. Accept a target inside the `given`. |
| Discard a continuation whose release makes a request that a child resumes | Release once, then go on with the discard. The clause that forked the child doesn't continue. |
| Fork inside a shorter-lived database installation as in §9 | Reject the capture. |
| Request an operation in a forked child when each clause of its parent's implementation takes the continuation | Reject the fork. Accept an installation inside the child. |
| Pass an effect owning a one-shot continuation to a retry combinator | Reject the potentially repeated use. |
| Evaluate `(Counter.Next * 2)` with the three installers of §7 | Obtain `20`, `21` and `7` respectively. |
| Rename `resume` to `k` consistently in `AddOne` | Preserve the result. A local function named `resume` in an ordinary clause has no special meaning. |
| Compare `Find(_), k` and `Find(_), _` for a unary operation | Each covers every argument. Reject the second as unreachable if both appear in that order. |
| Write `Find(id), id => id` | Reject the duplicate binding. |
| Use `Next, k => k(10)` in a body returning a string | Accept. The argument is an integer and the clause answer is a string. Reject `Next, _ => 10` in that context. |
| Discard with `Next, _ => 7` while the suspended computation owns a resource | Complete its cleanup once before entering the clause body. Skip the suspended remainder. |
| Return from a named clause without using its continuation | Discard exactly once on exit. Never insert an implicit resume. |
| Resume once on each of two mutually exclusive branches | Accept if neither branch otherwise consumes the continuation. |
| Resume twice on one reachable path | Reject the second use. |
| Return a child handle from its scope | Reject the escaping handle. |
| Cancel a task waiting on native work, then deliver completion | Run cleanup once and reject the stale token. |
| Start an entry point requiring an unavailable host effect | Reject before the first script action. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [11.5–11.6 Modules and dynamic loading](11b-modules.md) · Next: [12.1–12.3 Durability, determinism, cross-target](12b-acceptance-durability-determinism-targets.md)
<!-- spec-nav:end -->
