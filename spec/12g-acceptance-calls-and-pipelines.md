<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.16–12.20 Scoped implementations, testing contracts, operation descriptions](12f-acceptance-implementations-and-testing.md) · Next: [12.23–12.24 Scoped actors, selective waiting](12h-acceptance-concurrency.md)
<!-- spec-nav:end -->

### 12.21 Partial application and callable refinements

| Case | Required outcome |
| --- | --- |
| For ternary `f`, invoke `f(_, next(), _)(a, _)(c)` | Evaluate `next()` once before `a`, then evaluate `c`. Invoke `f` once with the stored value in the middle. |
| For binary `add`, compare `add(1)`, `add(1, _)` and `add(1, 2)` | Reject the missing argument. The second form produces a unary function and the third returns the sum. |
| Invoke `fn { lookup(next_id()) }` twice | Evaluate the ID generator and perform the lookup once per call. |
| Evaluate `List.map(xs, add(1, _))` | Invoke the outer map immediately. |
| Invoke `fn { Clock.Now }` twice | Observe the clock twice. |
| Bind `draw = Effect<Random>.Int`, then call `draw(1, 6)` | Build a typed request without needing a Random implementation. |
| Select `Effect<Random, String>.Int` when the answer is Int | Reject the incompatible answer index. |
| Apply `Option<Int>.Some` to a string | Reject the incompatible payload. |
| Select `U.[k]` in a structural variant implementation | Produce a function of the normalized payload, preserving the selected constructor identity. |
| Match `Effect<Random>.Int(1, 6)` against `Random.Int(lo, hi)` | Bind both limits without drawing. |
| Select an operation where a canonical implementation exists, then invoke under a matching local installation | Use the local installation. |
| Match an ordinary closure as an operation description | Reject. Only explicit descriptions support operation patterns. |
| Supply `store.Read("name")` as `Effect<Storage, String?>` | Reject loss of the explicit receiver. |
| Compare `f { body }`, `f() { body }` and `f(fn { body })` | Evaluate identically. Format the first two as `f { body }`. |
| Compare `ui.on_key \|k\| { k }` and `ui.on_key() \|k\| { k }` | Supply one closure with one parameter. |
| Compare `fold(xs, 0) \|s, n\| { s + n }` with `fold(xs, 0, fn(s, n) { s + n })` | Check, evaluate and report both identically. A bare trailing block takes zero parameters. |
| Write `f(1) fn(n) { n }` and `f(1) fn(n) -> Int { n }` | Accept both. Format the first as `f(1) \|n\| { n }` and keep the second. |
| Write `f() \| \| { 1 }`, `f(\|x\| { x })` or `let g = \|x\| { x }` | Reject each. Bars hold at least one parameter and only follow a call. |
| Write `ready() \|\| { true }` | Read `\|\|` as "or". The block is its right operand. |
| Write `return`, `break` or an operation inside a trailing closure | Treat each as inside the explicit `fn`: `return` leaves the closure, `break` cannot reach an outer loop and the operation is handled where the closure runs. |
| Write `f() { a: 1 }`, `f() { 1 } { 2 }` or `f() \|y\| { y } <- x` | Reject each. A trailing closure is never a record, a call takes one and `->` or `<-` cannot add an argument after it. Accept `f(_) { y } <- x`. |
| Write `while ready() { body }` and `while ready() \|n\| { n } { body }` | Run `body` when `ready()` holds. Reject the second; a header call takes its closure inside parentheses. |

### 12.22 Pipelines

| Case | Required outcome |
| --- | --- |
| Compare `10 \|> subtract(3)` and `subtract(3) <\| 10` | Yield `7` for both. |
| Evaluate `combine(prefix(), _) <\| read()` | Evaluate `read` once before `prefix`, then call with the prefix first. |
| Expand `f(a, _, b) <\| x` and `f(a, _, b) <- x` | Supply `x`, or a closure of it, in the middle. |
| Expand `add(_, 10) -> consume(tag)` | Pass a zero-argument closure returning a unary partial application as the last argument. |
| Expand `x -> f(a) <- y` | Produce `f(a, fn { x }, fn { y })`. |
| Expand `x \|> f <- y`, `x \|> f <\| y` and `x \|> f(_, a, _) <- y` | Produce `f(x, fn { y })`, `f(x, y)` and `f(x, a, fn { y })`. |
| Write `x \|> f(_, _)` | Reject. The call has more holes than its pipes have inputs. |
| Pass `skip(config()) <- read()` to a helper that ignores its body | Evaluate configuration once and never call `read`. |
| Expand `g(b) <- f(a) <- x` and `x -> f(a) -> g(b)` | Produce `g(b, fn { f(a, fn { x }) })` for both. |
| Expand `f <- x \|> g` | Produce `f(fn { g(x) })`. |
| Evaluate `twice() <- read() \|> parse` with two body calls | Read and parse twice. |
| Capture an owned one-shot continuation in a body passed to a repeating helper | Reject as for an explicit closure. |
| Parse `x < -y` and `x<-y` | Compare in the first case and form a closure pipe in the second. |
| Chain two value stages across lines | Pass the first result to the second. Evaluate the input and each stage once. |
| Pipe `read()` into `combine(suffix())` with pure helpers | Evaluate `read` before `suffix`, then `combine`. |
| Pipe a list into `List.map(double)` or `List.map(fn(x) { double(x) })` | Pass the list first and the callback last in both forms. |
| Pipe a list into `List.map(add(1, _))` | Prepend the list. The hole belongs only to `add`. |
| Compare `10 \|> subtract(3)` and `3 \|> subtract(10, _)` | Both call `subtract(10, 3)` and yield `7`. |
| Pipe an integer into binary `add` or `add(_, _)` | Reject both. Accept `add(1)` and `add(_, 1)` as equivalent stages. |
| Evaluate `retry(n) <- timeout(d) <- fetch()` | Establish a new timeout around each attempted fetch. |
| Compare `x \|> f()` and `x \|> (f())` | Check `f(x)` and `f()(x)` respectively. Never switch forms on an arity error. |
| Pipe an ID into `Directory.Find` | Dispatch once with current evidence and retain the whole answer. |
| Pass `None` to a stage accepting an option | Invoke the stage with `None`. An explicit `?` on the input instead exits before evaluating the stage. |
| Execute `(x \|> f)*` | Require the call to have a symbolic full row. Preserve its opaque payload. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.16–12.20 Scoped implementations, testing contracts, operation descriptions](12f-acceptance-implementations-and-testing.md) · Next: [12.23–12.24 Scoped actors, selective waiting](12h-acceptance-concurrency.md)
<!-- spec-nav:end -->
