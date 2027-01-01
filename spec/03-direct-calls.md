<!-- spec-nav:start -->
[Index](README.md) · Previous: [2. Values, blocks, and types](02-values-blocks-types.md) · Next: [4. Scoped calls](04-scoped-calls.md)
<!-- spec-nav:end -->

## 3. Direct calls and delayed work

**Core.** Apply a fully supplied function by evaluating its callee and arguments once, left to right, then entering its body. The same rule applies to pure functions, effectful functions and callbacks. An operation dispatches to its implementation and resumes with its declared answer. A call can suspend. A requirement never changes the shape of the returned value.

```telos
fn die_roll() -> Int {
    Random.Int(1, 6)
}

let n = die_roll() // Draw now.
let again = die_roll // Save the function.
let later = fn {
    die_roll()
}
let a = again() // Draw again.
let b = later() // Draw again.
```

**Core. Proper tail calls.** A function call that forwards its result unchanged to the caller’s return destination uses bounded additional control stack space across any number of calls. This includes self-recursion, mutual recursion and calls through function values. Tail position extends through a block’s final expression, the selected arm of a tail conditional with a fallback or a `match`, and the operand of `return` when no further work remains.

```telos
fn sum(n: Int, acc: Int) -> Int {
    match {
        n == 0 => acc
        _ => sum(n - 1, acc + n)
    }
}
```

In `sum`, the addition finishes before the call. In `n + sum(n - 1, 0)`, the pending addition keeps the caller live. A required result conversion, a newly installed handler or a pending release can also keep work live across a call. Recursion inside one enclosing handler can share that installation. The guarantee bounds call frames only. Captured data can still grow, and calls still consume execution steps.

A reference to a function retains its invocation contract. Creating a closure checks its captures now and records its body requirements for invocation. A closure referencing an explicitly bound instance retains evidence from that scope and must obey §6.4. A `given` expression supplies implementations for calls made within its scope (§3.4). A stored answer never repeats the call that produced it.

To return delayed work, return a function. For example, `fn later() { fn { die_roll() } }` returns a closure. Calling `later()` needs no random source. Calling `later()()` does.

Pass callbacks inside the argument list, through a pipe, or as a trailing closure (§3.1.1). For example, `Task.Fork(fn { fetch() })` gives the child the work. In `Task.Fork(fetch())`, the parent calls `fetch` first and the call type-checks only if the result is itself a suitable callback.

### 3.1 Partial application and closures

**Core.** Supplying every argument applies the function. Use `_` for each parameter that should remain open. For a function `f` with three parameters, the following forms preserve argument order.

| Expression | Result |
| --- | --- |
| `f(a, b, c)` | Invoke with all three arguments |
| `f(a, _, c)` | A function of the middle argument |
| `f(_, b, _)` | A function of the first and third arguments, in that order |
| `f(a, _, _)` | A function of the second and third arguments |
| `fn { f(a, b, c) }` | A zero-argument closure that evaluates the call when invoked |

An ordinary call must account for every explicit parameter. Resolve implicit implementation parameters separately (§3.4). There is no implicit currying. Each standalone `_` in an immediate argument slot leaves one distinct parameter open. Its type and position come from that slot. Holes belong to the innermost call containing them as arguments. In `List.map(xs, add(1, _))` only `add` is partially applied. In `List.map(_, add(1, _))` both calls are partial. This rule introduces no general expression shorthand such as `_ + 1`.

To delay a calculation, pass a zero-argument closure such as `fn { double(21) }` or `fn { fetch_user(id) }`. The same rule applies to pure and effectful functions. Calling `fetch_user(id)` performs the lookup immediately. Creating the closure defers the lookup and its requirements until invocation.

```telos
fn add(a: Int, b: Int) -> Int {
    a + b
}

let increment = add(1, _)
let later = fn {
    increment(4)
}
let five = later()
```

Evaluate the callee first, then each supplied argument once in source order, skipping holes. Calls and effects in supplied arguments occur at that point. Retain the values in their original slots. Further partial application uses the remaining slots in order. For example, `charge(current_customer(), _)` selects a customer once, while `fn(amount) { charge(current_customer(), amount) }` selects one on each call.

Preserve the result, completion layers, symbolic rows and invocation requirements of the original callable after substitution. Check captures, lifetimes, ownership and sharing at every step (§6.4). Partial application preserves any restriction on reuse and inherits restrictions from the stored arguments. Filling the last open slot calls the original function.

Implementation values have their own contract (§6.1.8). To save a configuration, write `let rng = SeededRandom(42)` and later evaluate `roll() given rng`.

A closure that captures a one-shot continuation by ownership is itself usable at most once. A combinator that repeats a callback, such as `retry`, requires a reusable closure. Reusability makes another call legal. It gives no guarantee that repeating external actions is safe.

An anonymous function with zero parameters omits the parameter list. Write `fn { work() }`, `fn -> Int { 1 }` or `fn requires Clock { Clock.Now }`. Named functions and function types retain their parameter lists.

#### 3.1.1 Trailing closures

**Core.** A call may take its last argument after the closing parenthesis as an anonymous function. Write `f(a) |x, y| { body }` for `f(a, fn(x, y) { body })`, with the parameters between bars. For zero parameters, write `f(a) { body }` for `f(a, fn { body })`. A name or member with only a trailing closure may omit empty call parentheses. Format `ui.div() { body }` as `ui.div { body }` and `on() |key| { body }` as `on |key| { body }`.

```telos
fn fold(xs: List<Int>, init: Int, f: fn(Int, Int) -> Int) -> Int {
    mut acc = init
    for x in xs {
        acc = f(acc, x)
    }
    acc
}

let total = fold(numbers, 0) |sum, n| {
    sum + n
}
let same = fold(numbers, 0, fn(sum, n) {
    sum + n
})
```

Bars belong to trailing closures. Everywhere else an anonymous function is `fn(x, y) { body }`. Bars hold at least one parameter, so `||` is always "or": `ready() || { true }` has a block as its right operand. A bar ends the list, so put alternatives in parentheses, as in `f(a) |(Left(x) | Right(x))| { body }`.

`f(a) fn(x, y) { body }` is the older form and means the same. Format it with bars. A closure with a written result or requirements keeps `fn`, as in `f(a) fn(x) -> Int { body }`.

A trailing closure accepts the same irrefutable patterns (§2.1) and annotations as an inline function. For `List.map` and `List.each`, a known list element type supplies the callback parameter type before checking its body, including all fields of a record. For example, `List.map(pairs) |(x, y)| { x + y }` takes one pair per call. `apply(1) |n: Int| { n + 1 }` names its parameter type. There is no implicit parameter. Scope, captures (§6.4), requirements and control transfers are those of the explicit closure: `return` leaves the closure and `break` or `continue` cannot reach a loop outside it. Evaluation order is unchanged: the callee and the parenthesized arguments are evaluated first, then the closure is created, and its body runs only when the callee calls it.

A trailing closure is always the last argument of the call it follows. A call takes at most one. The first bar, `{` or `fn` must be on the same line as the callee or closing `)`. On a later line, `{` and `fn` start a separate statement and a bar is an error. It is never a record: write `f({ name: value })` to pass one. Holes keep their meaning, so `f(_) |x| { x }` is `f(_, fn(x) { x })`. Keep parentheses for computed callees and when they contain comments.

In the header of a `while`, `for` or `match`, outside any brackets, the first `{` after a call starts the body or the arms, so `while ready() { ... }` keeps its meaning. A call in a header takes its closure inside the parentheses or is parenthesized whole, as in `while (any(xs) |x| { x > 0 }) { ... }`.

Value pipes put their input before a trailing closure, which stays last: `xs |> fold(0) |s, n| { s + n }` is `fold(xs, 0, fn(s, n) { s + n })`. Because `->` and `<-` add the last argument, reject them on a call that has a trailing closure, unless a hole says where their input goes (§3.2).

### 3.2 Pipelines

**Core.** A pipe calls what its arrow points at. A bar passes a value, which goes first. A dash passes a zero-argument closure, which goes last.

```telos nofmt
x |> f(a, b) // f(x, a, b)
f(a, b) <| x // f(x, a, b)
x -> f(a, b) // f(a, b, fn { x })
f(a, b) <- x // f(a, b, fn { x })
```

The call that a pipe points at is its _stage_. The two directions of a pipe mean the same. Both value pipes evaluate the input before the stage, wherever it is written (§3.2.1). Both closure pipes delay the input (§3.2.3). A bare stage has no arguments of its own, so either value pipe calls `f(x)` and either closure pipe calls `f(fn { x })`.

```telos
fn double(n: Int) -> Int {
    n * 2
}

let result = [1, 2, 3]
    |> List.map(double)
    |> List.map(add(1, _))
// [3, 5, 7]
```

An explicit hole in the stage's immediate argument list overrides the default position, for all four pipes. Both `10 |> subtract(3)` and `3 |> subtract(10, _)` compute `subtract(10, 3)`, and `f(_, a) <- x` is `f(fn { x }, a)`. A nested hole belongs to its own call (§3.1). Holes belong to a pipe only in a call that a pipe points at. Outside a pipeline, ordinary arity rules still apply.

A pipeline stage accepts a named or inline callback like any other call.

```telos
xs |> List.map(double) // List.map(xs, double)
xs |> List.map(fn(x) {
    x * 2
}) // List.map(xs, fn(x) { x * 2 })
```

Library functions normally put data first and callbacks last. A wrapper such as `retry(attempts, body)` takes a reusable callback. Here the callback returns a result and retry observes failures before any propagation by the caller.

```telos
let outcome = retry(3)
    <- timeout(5.seconds)
    <- Http.Get(url)
```

This calls `retry(3, fn { timeout(5.seconds, fn { Http.Get(url) }) })`, and reads in the order the calls nest. Each attempt gets a separate deadline. Reversing the stages puts one deadline around all attempts. Written from the inside out, the same chain is `Http.Get(url) -> timeout(5.seconds) -> retry(3)`. A value pipe into a callback slot requires an actual callable value.

A stage between two pipes that both point at it takes both inputs. They fill its holes in the order the chain is read, and an input without a hole goes to its default position. Two values, or two closures, that go to the same place keep that order. Reject a stage with more holes than inputs.

```telos nofmt
x |> f(a) <- y // f(x, a, fn { y })
x |> f <| y // f(x, y)
x |> f(_, a, _) <- y // f(x, a, fn { y })
```

Choose the expansion syntactically. For an unparenthesized call stage with no immediate holes, a value pipe prepends the input and a closure pipe appends it. Never retry a failed arity check by interpreting the call as a function factory. To invoke a returned unary function, write `x |> (make_stage())` or bind it to a name first. Check arity after filling the selected hole or inserting the input in its default position. Never use argument types to choose a position.

#### 3.2.1 Evaluation and typing

For either value pipe, evaluate the input once, then the callee and supplied arguments once in source order, then invoke the completed call. This holds for `combine(suffix()) <| read()` too, where the input is written last. Of two value inputs, the one that comes first in the chain runs first. For example, `read() |> combine(suffix())` expands as follows using a fresh internal name.

```telos
let input = read()
combine(input, suffix())
```

The temporary introduces no source bindings, generalization points, closures or control boundaries. If a step transfers control out of the pipeline, skip the remaining steps. If it suspends, preserve the live values and resume at the suspended step without repeating earlier work. Check each call with ordinary argument and result inference, including generic specialization, capture, ownership, lifetime and usage checks. Account for effects of the input, stage construction and invocation. The result is the call's full return value.

```telos
let answer = id |> Directory.Find
let user = (id |> Directory.Find)!?
```

Each line performs one lookup. The first retains the result. The second propagates failure and absence in a compatible context.

#### 3.2.2 Parsing and propagation

In expression position, recognize each contiguous pipe spelling as one token. A line beginning with any of the four continues the preceding expression in the same block. In signatures and types, `->` retains its result-type meaning. Write `x < -y` for comparison with a negative operand. All four bind more loosely than arithmetic, comparisons, Boolean operators and `??`, and more tightly than assignment. Thus `total = a + b |> double` assigns `double(a + b)`. The right-pointing `|>` and `->` bind more tightly and associate to the left. The left-pointing `<|` and `<-` bind most loosely and associate to the right. A single `|` in a row, pattern or type retains its existing meaning.

```telos nofmt
x |> f |> g // g(f(x))
f <- g <- x // f(fn { g(fn { x }) })
f <- x |> g // f(fn { g(x) })
x |> f |> g <- y // g(f(x), fn { y })
```

No chain needs parentheses. A formatter adds them where the grouping is easy to misread, as in `f <- (x |> g)` and `(f <- x) given Handler`, and writes a stage that takes from both sides as a call that takes from one: `x |> f(a) <- y` becomes `f(x, a) <- y`.

Calls, member selection and postfix operators bind more tightly than the four pipes. Write `(x |> f)!` to propagate the call's failure. In `x |> f!`, the `!` applies to `f` itself. A pipeline can be the subject of a `match` that recovers its failure. The pipe never unwraps, propagates or catches a completion implicitly. Postfix `*` requires a symbolic full-row call (§5.8.2).

#### 3.2.3 Closure pipes

**Core.** Expand the chain before evaluating it. At each `->` or `<-`, enclose the input in an ordinary `fn { ... }` and insert it at its hole or as the last argument. The input of `->` is the chain to its left, up to a left-pointing pipe. The input of `<-` is the rest of the chain to its right. No subsequent statement enters the closure.

The generated closure always has zero parameters. In `add(_, 10) -> consume(tag)`, the expansion is `consume(tag, fn { add(_, 10) })`. Calling the body returns a partial application (§3.1). Neither `_ + 1` nor `_.name` becomes legal. To pass a parameterized callback, use a value pipe, as in `add(_, 10) |> List.map(xs, _)`, or write it after the call (§3.1.1). `apply <- fn(x) { x }` passes a closure that returns the function.

```telos nofmt
twice <- read() |> parse
twice(fn {
    parse(read())
})

summarize <| twice <- read()
summarize(twice(fn {
    read()
}))
```

Each pair shows equivalent expressions. In the first pair, calling the body twice repeats both reading and parsing. In the second, the value pipe passes the result of `twice` to `summarize` once.

Evaluate the expanded call normally. The callee and configuration arguments are evaluated before the body can run. The callee decides whether and when to call the closure. Apply ordinary `fn()` rules for capture, control transfers, lifetime and reuse. No pipe implicitly unwraps a result or invokes a returned closure.

Closure pipes create ordinary callbacks. Use `given` to supply an implementation. For example, `retry(3) <- fetch() given Client(config)` installs one client around the entire retry operation.

### 3.3 Operations and answers

A payload operation such as `Directory.Find(id)` dispatches when fully applied. Selecting `Directory.Find` alone yields a callable. A nullary operation such as `Counter.Next` dispatches on evaluation. Use `fn { Counter.Next }` to defer it. Patterns and declarations never dispatch. Select `Effect<Directory>.Find` to obtain a pure request constructor or `Effect<Counter>.Next` to construct a nullary request (§5.9).

```telos
let answer = Directory.Find(id)
let user = Directory.Find(id)!?
Logger.Info(user.name)
```

Each lookup returns its declared result. Neither an ordinary call nor a pipe implicitly unwraps an answer. Postfix propagation and recovery follow §§7–8.

### 3.4 Supplying implementations with `given`

**Core.** `expression given implementation` is a primitive expression. A function’s `requires` row declares implicit implementation parameters. Inferred requirements have the same meaning. A `given` expression supplies a matching implementation to operations and calls in its left operand. This rule specifies dispatch directly. It introduces no ordinary function, callback, return target or implicit result conversion.

```telos
fn pair() -> (Int, Int) requires Counter {
    (Counter.Next, Counter.Next)
}

fn four() {
    (pair(), pair())
}

let values = four() given CountingFrom(10)
```

`four` inherits one `Counter` parameter. The installation supplies that parameter when `four` is called. Each call to `pair` forwards the same instance. Each `Counter.Next` selects the `Next` clause on that instance, and its answer becomes the value of that operation. The result is `((10, 11), (12, 13))`. An unrelated requirement, such as `Logger`, would remain on the enclosing function unless separately satisfied.

#### 3.4.1 Syntax and grouping

```ebnf
handled_expression = pipeline [ "given" ( provision_list | implementation_operand [ "as" identifier ] ) ]
provision_expression = "given" provision_list
provision_list = "{" [ entry { "," entry } [ "," ] ] "}"
entry = [ ".." ] expression
implementation_operand = primary { selection | arguments }
```

A provision expression is a primary expression. Immediately after infix `given`, braces introduce a provision list (§3.4.4). To use a block as the operand, parenthesize it: `given ({ ... })`. The right operand must supply a configured installer, a provision or a live capability reference. Reserve `as` for a single installer or live reference. A name alone supplies an implementation without parameters, as in `session() given Atm` (§6). Empty configuration parentheses are also allowed, and a formatter removes them. Parenthesize a compound implementation expression. An optional `as name` introduces a lexical reference to the selected instance only in the left operand. The name is out of scope in its own configuration and after the expression. A live reference is supplied directly, without configuration parentheses.

`given` binds below all four pipes and above assignment. A leading `given` on the next line continues the preceding expression in the same block when possible. In expression-start position, such as after `=` or at the start of a block, `given { ... }` constructs a provision. A handled expression takes at most one infix `given`. To supply several implementations, write `expression given { a, b }`; reject a second unparenthesized `given`. Explicitly parenthesize an inner handled expression to nest installation scopes. Parenthesize a handled expression before piping its result or applying a suffix to the installation’s outcome. An ordinary block can be the left operand.

```telos
(retry(3) <- fetch()) given Client(config)
retry(3) <- (fetch() given Client(config))

{
    let first = Counter.Next
    (first, Counter.Next)
} given CountingFrom(10)
```

The first form installs one client for the retry loop, with or without its parentheses. The second installs a fresh client for each attempt. The block returns `(10, 11)`. A following statement is outside its scope.

#### 3.4.2 Evaluation, dispatch and exit

1. Evaluate the right operand once in the outer environment. For a provision apply these rules to the surviving entries as specified in §3.4.4. For a configured implementation, check prerequisites there and initialize a fresh instance. Configuration, setup and forwarding cannot select the new instance as their own default. On acquisition failure skip the left operand and release completed acquisitions. For a live reference, check its lifetime and permissions, then select the existing instance without initialization.
2. Evaluate the left operand with that instance available for the supplied interface and its declared projections. Resolve each operation and each implicit parameter of a call by §5.6.1. Explicit receivers keep their identity. For a selected operation, use the route for its nominal identity, match the evaluated arguments against the selected clauses and return the operation answer or follow the clause’s control behavior (§7). A forwarded route retains its original destination.
3. Account for the requirements of configuration, setup, clauses, forwarding and cleanup. A fresh installation discharges the uses it supplies. Rebinding resolves the corresponding default to the existing identity and records use of that identity whenever the supplied capability is used. It cannot erase the dependency on its owner. Preserve all other requirements and the handler’s answer contract. A returned function keeps its own invocation requirements. The scope does not extend to later calls merely because the function value was produced inside it.
4. Restore the outer environment on exit. Rebinding ends only the temporary default selection. The original owner retains cleanup responsibility. For a fresh installation honor cleanup exactly once on completion, failure, transfer, cancellation or abandonment. A suspension retains the live scope until resumed or discarded. Lexical `return`, `break`, `continue` and propagation keep their existing targets. A source block retains its own cleanup rules.

For explicit nesting, `(e given a) given b` establishes two scopes. Establish `b` first, then `a`. Thus `a` may depend on `b`. When both supply the same interface, `a` is nearest to `e`. Leave the scope of `a` before that of `b`. A rebound instance retains its original clause environment, forwarding destinations and control target. Resumption restores the caller’s environment (§6.1).

**Open implementation strategy.** Implicit parameters describe which implementation each operation uses. No calling convention, representation of handlers, lookup algorithm or control mechanism is prescribed. Every backend must preserve the behavior above.

#### 3.4.3 Using two instances of one effect

**Core.** Identify implicit requirements by nominal effect type, including type arguments. Keep any distinction between two instances local to the code that needs it. For example, assume a database with infallible operations on owned rows.

```telos
fn get_users() requires Database {
    Database.Query("SELECT * FROM users")
}

fn save_users(rows) requires Database {
    Database.Insert(rows)
}

fn migrate(source: Database, destination: Database) {
    let rows = get_users() given source
    save_users(rows) given destination
}

fn main() {
    (migrate(old, new_db)
            given Postgres(old_url) as old)
        given Postgres(new_url) as new_db
}
```

The two Postgres installations each own one connection. The read and write reuse those connections. Neither helper knows the role of its database. `migrate` takes two ordinary arguments and needs no additional implicit `Database`. Renaming either parameter or either local alias cannot affect dispatch. Two arguments can refer to the same instance. Separate installations here establish distinct identities.

`as` also leaves the selected instance available as the default. In the example, an unqualified database operation directly in `main`’s handled expression would select the nearer `old` installation. In `migrate`, an unqualified operation outside the two rebindings would introduce a separate implicit `Database` requirement. The compiler never chooses an explicit parameter by its name or position.


#### 3.4.4 Reusable provisions

**Core.** A prefix `given { ... }` constructs a provision whose reuse depends on its captures (§6.1.8). An infix
`given` supplies its right operand to its left operand. Both forms use the same
rules for a braced list. Extracting the list into a binding at the same evaluation
point preserves behavior. The type of the left operand never changes the meaning
of infix `given`, even when that operand returns an installer.

```telos nofmt (not parseable yet)
fn defaults() {
    given { CountingFrom(10), SeededRandom(42) }
}

fn example() {
    let test = given { ..defaults(), CountingFrom(0) }
    (pair() given test, pair() given test)
}
```

With the counter and `pair` of §1, the result is `((0, 1), (0, 1))`.
Writing `pair() given { ..defaults(), CountingFrom(0) }` directly has the
same effect as one of those calls. Constructing `test` runs no counter setup.
Each installation creates a fresh counter.

**Expansion.** Evaluate entries once from left to right in the surrounding
environment. An ordinary entry contributes one configured installer. A spread
`..p` contributes the surviving entries of an already constructed provision
in their relative order, without repeating their configuration. Use the nominal effect and its key
type arguments (§5.6.6). Distinct keys of one effect coexist. Keep the last occurrence of each key
at its final position. Replacement is shallow and leaves the source unchanged.
An empty provision supplies nothing.

Configuration calls and arguments can perform effects or fail, even for an entry
later replaced. A failure stops construction. Superseded installers contribute
no setup, clause, forwarding or cleanup requirements and never acquire resources.
Recompute dependencies after expansion. These replacement rules apply only inside
a provision. They do not change interface inclusion, canonical selection or type
row expansion.

**Proposed installation rules.** Match each surviving installer's outstanding
implicit prerequisites against the other survivors. Prefer an exact key, then a
unique eligible projection (§5.6). Reject ambiguous projections. Leave unmatched
requirements to the surrounding scope. Preserve explicit references and evidence
already selected inside checked bodies. Never use an installer to satisfy its own
prerequisite. A wrapper may still request an outer implementation of its effect.

Install prerequisites before their consumers, choosing the earliest surviving
entry among those ready at each step. Reject dependency cycles. Each consumer
shares the same installed instance of a prerequisite. Supply all surviving keys
to the body as one scope, applying the same exact-key and projection rules.
On failed acquisition, skip the body and unwind successful installations. On all
exits release acquired instances in reverse installation order (§3.4.2).

For example, if `payments` requires `Http`, spreading `given { payments, client }`
and replacing `client` with a mock for `Http` routes payments through the mock.
Replacing `payments` with a self-contained wallet in `given { payments, wallet }`
removes its `Http` prerequisite entirely.

**Nesting.** `(Counter.Next given CountingFrom(1)) given CountingFrom(8)`
installs both counters and returns `1`. In contrast,
`Counter.Next given { CountingFrom(1), CountingFrom(8) }` installs only
the second counter and returns `8`. Use nested scopes for explicit instance
aliases, live rebinding or deliberate shadowing.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [2. Values, blocks, and types](02-values-blocks-types.md) · Next: [4. Scoped calls](04-scoped-calls.md)
<!-- spec-nav:end -->
