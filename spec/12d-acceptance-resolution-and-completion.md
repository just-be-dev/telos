<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.4–12.6 Handler control, handler environments, capture tracking](12c-acceptance-lowering-and-capture.md) · Next: [12.10–12.15 Computation rows, expansion, interface projection, operation records](12e-acceptance-rows-and-interfaces.md)
<!-- spec-nav:end -->

### 12.7 Unified implementation resolution

Use the declarations and assumptions in §5.6. Each row is an independent check.

| Case | Required outcome |
| --- | --- |
| Run `render(42)` with no installation | Resolve the canonical integer implementation and return `"42"`. |
| Evaluate `render(42)`, `decimal(42)` and `configurable(42)` under `Hexadecimal` | Return `"0x2A"`, `"42"` and `"0x2A"` for input `42`, including after inlining. |
| Bind a formatter as `fmt`, then install another for the same type | `fmt.Show(42)` keeps the first identity. An unqualified call uses the inner installation. |
| Resolve `Display<List<Int>>` under `Hexadecimal` | Supply the installed implementation to the list implementation. A direct list installation takes precedence. |
| Infer `Display<T>` with only an integer implementation available | Keep the generic requirement. Never infer `T = Int` from availability. |
| Select a canonical implementation requiring an unavailable `Locale` | Infer `Locale` or reject a closed signature. |
| Supply two overlapping canonical heads in different modules | Reject in either import order. Named alternatives remain legal. |
| Require the same head recursively without decreasing its argument | Reject the implementation. |
| Return a closure or map retaining a local formatter through list evidence | Reject the escape even when the outer evidence is canonical. |
| Lookup under a different hash strategy | Use the map's original strategy. |
| Replay compiled code after another implementation becomes available | Preserve the pinned implementation graph and the original exported rows. |
| Call `count(Countdown(4))` with `count<S>` requiring `Iterate<S>` (§5.6.6) | Select the canonical `Iterate<Countdown, Int, Int>` by its key and return `4`. The body of `count` treats the item and state as abstract. |
| Supply `Iterate<Countdown, Int, Int>` and `Iterate<Countdown, String, Int>` canonically | Reject the second as overlapping: keys alone decide overlap. A named alternative remains legal. |
| Declare `impl<T> Iterate<Countdown, T, Int>` | Reject: `T` is not covered by the key or by a prerequisite. |
| Call `total() requires Iterate<Countdown, String>` with only `Iterate<Countdown, Int, Int>` | Reject the request by improvement; try no other evidence. |
| Use the item of `Iterate.Next(Countdown(3), s)` as a `String` | Reject: improvement fixes the item as `Int` at the request. |
| Traverse `reversed([1, 2, 3])` and `reversed(reversed(1..3))` | Visit `3, 2, 1`. Reject the second: no `Reverse<Reversed<Range>>` evidence. |
| Declare `impl Reverse<Countdown, Int, Int>` and traverse `reversed(Countdown(3))` | Visit the items its implementation yields. |

### 12.8 Optionality, errors and effects

| Case | Required outcome |
| --- | --- |
| Read `Result<User?, DbError> requires Database` as a return signature | Require `Database` and produce `Result<Option<User>, DbError>`. |
| Run `find_name` on a present user, a missing user and a failed lookup | Produce `Ok(Some(name))`, `Ok(None)` and the original `Err` respectively. Invoke the lookup once per run. |
| Propagate absence inside a callback returning an option | Return absence from that callback and resume the caller normally. |
| Execute a wrapper answering `Result<Option<T>, E>` with a final `!` | Propagate only failure and retain the option. |
| Apply `?` to a result or `!` to an option | Reject the mismatched outer layer. |
| Match `Some(None)` against `Int??` | Preserve both layers. |
| Evaluate `user?.name ?? fallback()` under §2.3.1 | Evaluate the receiver once. Run the fallback only for absence. |
| Run §7.2 with a retryable failure followed by a missing user | Observe two calls, cleanup once per exited scope and a successful `Ok(None)`. |
| Use `?` on `None` inside an explicit nested optional function | Return from that function only. Its caller can inspect the option. |
| Return `None` as a normal optional child outcome | Do not cancel siblings for an expected failure. |
| Propagate through an installed alternative implementation | Preserve the same operators, lexical destination and failure occurrence. |

### 12.9 Completion modes and forwarding

| Case | Required outcome |
| --- | --- |
| Check the same body against `Result<Int?, E>`, `Result<Option<Int>, E>` and an alias | Make the same insertion and forwarding choices. |
| Return `42`, `None` or `Ok(Some(42))` at that boundary | Produce `Ok(Some(42))`, `Ok(None)` or the unchanged result respectively. |
| Return `Ok(42)` there or return `42` at `Int??` | Reject implicit mapping or repeated optional wrapping. |
| In a function returning `Result<Int, NotFound>`, match `(fn { flag ? { return NotFound(1) } ?? NotFound(2) })()` with `Ok(n) => n` and `Err(NotFound(_)) => 7`, bind the value to `n` with `flag` true, then return `n + 1` | The operand fails before the lexical return. Recover locally and return `Ok(8)`. |
| Replace the `return` operand above with `Err(NotFound(1))` | The closure returns `Err(NotFound(1))` directly. The match recovers it as well, and the function returns `Ok(8)`. |
| Evaluate `return 1` in a `try` block of §8.4 | End the block with `Ok(1)`. The surrounding function goes on. |
| Evaluate `?` on `None` there | End the block with `Ok(None)`. |
| Evaluate `break` or `continue` there, for a loop around the block | Reject. The transfer cannot leave the closure. |
| Assign to an enclosing `mut` there and then fail | Keep the assignment. |
| Initialize `let x: Int? = 42` | Require `Some(42)`. |
| Reverse the branches of an integer and `None` in tail position | Infer `Int?` in either order. |
| Forward `Result<Int, E>` alongside a propagated failure of type `F` | Infer one result with the union of both error sets. |
| Pass the same absent-producing callback to both functions in §8.3.3 | Preserve the difference between `Some(None)` and `None` after specialization. |
| Compare a materialized call and split destinations for `Result<T?, E>` | Preserve all three outcomes, occurrence identity, cleanup and observable execution order. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.4–12.6 Handler control, handler environments, capture tracking](12c-acceptance-lowering-and-capture.md) · Next: [12.10–12.15 Computation rows, expansion, interface projection, operation records](12e-acceptance-rows-and-interfaces.md)
<!-- spec-nav:end -->
