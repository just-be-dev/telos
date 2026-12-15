<!-- spec-nav:start -->
[Index](README.md) · Previous: [2. Values, blocks, and types](02-values-blocks-types.md) · Next: [4. Scoped calls](04-scoped-calls.md)
<!-- spec-nav:end -->

## 3. Direct calls and delayed work

**Core.** Apply a fully supplied function by evaluating its callee and arguments once, left to right, then entering its body. The same rule applies to pure functions, effectful functions and callbacks. An operation dispatches to its implementation and resumes with its declared answer. A call can suspend. A requirement never changes the shape of the returned value.

```text
fn die_roll() -> Int { Random.Int(1, 6) }

let n = die_roll()             // Draw now.
let again = die_roll           // Save the function.
let later = fn() { die_roll() }
let a = again()                // Draw again.
let b = later()                // Draw again.
```

A reference to a function retains its invocation contract. Creating a closure checks its captures now and records its body requirements for invocation. A closure referencing an explicitly bound instance retains evidence from that scope and must obey §6.4. A `with` expression supplies implementations for calls made within its scope (§3.4). A stored answer never repeats the call that produced it.

The direct model replaces the former `run` prefix and automatic wrapping in `Effect<A, R>`. Migrate an ordinary producer to `fn f() -> A` with inferred requirements or `fn f() -> A requires R`. To return delayed work explicitly, return a function, e.g. `fn later() { fn() { die_roll() } }`. Calling `later()` needs no random source. Calling `later()()` does.

Pass callbacks inside the argument list or through a pipe. A following block never supplies an argument. For example, `Task.Fork(fn() { fetch() })` gives the child the work. In `Task.Fork(fetch())`, the parent calls `fetch` first and the call type-checks only if the result is itself a suitable callback.

### 3.1 Partial application and closures

**Core.** Supplying every argument applies the function. Use `_` for each parameter that should remain open. For a function `f` with three parameters, the following forms preserve argument order.

| Expression | Result |
| --- | --- |
| `f(a, b, c)` | Invoke with all three arguments |
| `f(a, _, c)` | A function of the middle argument |
| `f(_, b, _)` | A function of the first and third arguments, in that order |
| `f(a, _, _)` | A function of the second and third arguments |
| `fn() { f(a, b, c) }` | A zero-argument closure that evaluates the call when invoked |

An ordinary call must account for every explicit parameter. Resolve implicit implementation parameters separately (§3.4). There is no implicit currying. Each standalone `_` in an immediate argument slot leaves one distinct parameter open. Its type and position come from that slot. Holes belong to the innermost call containing them as arguments. In `List.map(xs, add(1, _))` only `add` is partially applied. In `List.map(_, add(1, _))` both calls are partial. This rule introduces no general expression shorthand such as `_ + 1`.

To delay a pure calculation, pass a zero-argument closure such as `fn() { double(21) }`. For a function with a dependency, `fetch_user(id)` already produces a computation. Wrapping it in `fn() { fetch_user(id) }` adds a step that returns the computation.

```text
fn add(a: Int, b: Int) -> Int { a + b }

let increment = add(1, _)
let later = fn() { increment(4) }
let five = later()
```

Evaluate the callee first, then each supplied argument once in source order, skipping holes. Explicit executions in argument expressions happen at that point. Retain the values in their original slots. Further partial application uses the remaining slots in order. For example, `charge(current_customer(), _)` selects a customer once, while `fn(amount) { charge(current_customer(), amount) }` selects one on each call.

Preserve the result, completion layers, symbolic rows and invocation requirements of the original callable after substitution. Check captures, lifetimes, ownership and sharing at every step (§6.4). Partial application preserves any restriction on reuse and inherits restrictions from the stored arguments. Filling the last open slot calls the original function.

Implementation values have their own contract (§6.1.8). To save a configuration, write `let rng = seeded_random(42)` and later evaluate `roll() with rng`.

A closure that captures a one-shot continuation by ownership is itself usable at most once. A combinator that repeats a callback, such as `retry`, requires a reusable closure. Reusability makes another call legal. It gives no guarantee that repeating external actions is safe.

### 3.2 Pipelines

**Core.** Every chain reads from left to right. A bar passes a value. A dash passes a zero-argument closure. A right-pointing arrow selects the first argument by default and a left-pointing arrow selects the last.

```text
x |> f(a, b)    // f(x, a, b)
x <| f(a, b)    // f(a, b, x)
x -> f(a, b)    // f(fn() { x }, a, b)
x <- f(a, b)    // f(a, b, fn() { x })
```

These examples show argument positions. Both value pipes evaluate the input before the stage, even when it occupies the last slot (§3.2.1). Both closure pipes delay the input (§3.2.3). With a bare stage or an empty argument list there is only one slot, so either value pipe calls `f(x)` and either closure pipe calls `f(fn() { x })`.

```text
fn double(n: Int) -> Int { n * 2 }

let result = [1, 2, 3]
    |> List.map(double)
    |> List.map(add(1, _))
// [3, 5, 7]
```

For either value pipe, one explicit hole in the stage's immediate argument list overrides the default position. Both `10 |> subtract(3)` and `3 |> subtract(10, _)` compute `subtract(10, 3)`. A nested hole belongs to its own call (§3.1). Reject multiple immediate holes because a pipe supplies just one value. Outside a pipeline, ordinary arity rules still apply.

A pipeline stage accepts a named or inline callback like any other call.

```text
xs |> List.map(double)           // List.map(xs, double)
xs |> List.map(fn(x) { x * 2 })  // List.map(xs, fn(x) { x * 2 })
```

Library functions normally put data first and callbacks last. A wrapper such as `retry(attempts, body)` takes a reusable callback. Here the callback returns a result and retry observes failures before any propagation by the caller.

```text
let outcome = Http.Get(url)
    <- timeout(5.seconds)
    <- retry(3)
```

This calls `retry(3, fn() { timeout(5.seconds, fn() { Http.Get(url) }) })`. Each attempt gets a separate deadline. Reversing the stages puts one deadline around all attempts. A value pipe into a callback slot requires an actual callable value.

Choose the expansion syntactically. For an unparenthesized call stage with no immediate holes, `|>` prepends the input and `<|` appends it. Never retry a failed arity check by interpreting the call as a function factory. To invoke a returned unary function, write `x |> (make_stage())` or bind it to a name first. Check arity after filling the selected hole or inserting the input in its default position. Never use argument types to choose a position.

#### 3.2.1 Evaluation and typing

For either value pipe, evaluate the input once, then the callee and supplied arguments once in source order, then invoke the completed call. For example, `read() |> combine(suffix())` expands as follows using a fresh internal name.

```text
let input = read()
combine(input, suffix())
```

The temporary introduces no source bindings, generalization points, closures or control boundaries. If a step transfers control out of the pipeline, skip the remaining steps. If it suspends, preserve the live values and resume at the suspended step without repeating earlier work. Check each call with ordinary argument and result inference, including generic specialization, capture, ownership, lifetime and usage checks. Account for effects of the input, stage construction and invocation. The result is the call's full return value.

```text
let answer = id |> Directory.Find
let user = (id |> Directory.Find)!?
```

Each line performs one lookup. The first retains the result. The second propagates failure and absence in a compatible context.

#### 3.2.2 Parsing and propagation

In expression position, recognize each contiguous pipe spelling as one token. A line beginning with any of the four continues the preceding expression in the same block. In signatures and types, `->` retains its result-type meaning. Write `x < -y` for comparison with a negative operand. All four associate to the left at the same precedence. Each binds more loosely than arithmetic, comparisons, Boolean operators and `??`, and more tightly than assignment. Thus `total = a + b |> double` assigns `double(a + b)`. A single `|` in a row, pattern or type retains its existing meaning.

Calls, member selection and postfix operators bind more tightly than the four pipes. Write `(x |> f)!` to propagate the call's failure. In `x |> f!`, the `!` applies to `f` itself. Parenthesize a pipeline before applying `catch` to its result. The pipe never unwraps, propagates or catches a completion implicitly. Postfix `*` requires a symbolic full-row call (§5.8.2).

#### 3.2.3 Closure pipes

**Core.** Expand the chain before evaluating it. At each `->` or `<-`, enclose the accumulated left expression in an ordinary `fn() { ... }` and insert it first or last respectively. The body ends at the operator. No subsequent statement enters the closure.

The generated closure always has zero parameters. In `add(_, 10) -> consume(tag)`, the expansion is `consume(fn() { add(_, 10) }, tag)`. Calling the body returns a partial application (§3.1). Neither `_ + 1` nor `_.name` becomes legal. To pass a parameterized callback, use a value pipe, as in `add(_, 10) <| List.map(xs)`.

Closure stages accept no immediate holes. Nested partial applications keep their ordinary meaning. For another position use an explicit closure with a value pipe, as in `fn() { read() } |> f(a, _, b)`.

```telos
read() |> parse <- twice()
twice(fn() { parse(read()) })

read() <- twice() |> summarize
summarize(twice(fn() { read() }))
```

Each pair shows equivalent expressions. In the first pair, calling the body twice repeats both reading and parsing. In the second, the value pipe passes the result of `twice` to `summarize` once.

Evaluate the expanded call normally. The callee and configuration arguments are evaluated before the body can run. The callee decides whether and when to call the closure. Apply ordinary `fn()` rules for capture, control transfers, lifetime and reuse. No pipe implicitly unwraps a result or invokes a returned closure.

Closure pipes create ordinary callbacks. Use `with` to supply an implementation. For example, `fetch() <- retry(3) with client(config)` installs one client around the entire retry operation.

### 3.3 Operations and answers

A payload operation such as `Directory.Find(id)` dispatches when fully applied. Selecting `Directory.Find` alone yields a callable. A nullary operation such as `Counter.Next` dispatches on evaluation. Use `fn() { Counter.Next }` to defer it. Patterns and declarations never dispatch. Inspectable requests have a separate explicit construction form (§5.9).

```text
let answer = Directory.Find(id)
let user = Directory.Find(id)!?
Logger.Info(user.name)
```

Each lookup returns its declared result. Neither an ordinary call nor a pipe implicitly unwraps an answer. Postfix propagation and recovery follow §§7–8.

### 3.4 Supplying implementations with `with`

**Core.** `expression with implementation` is a primitive expression. A function’s `requires` row declares implicit implementation parameters. Inferred requirements have the same meaning. A `with` expression supplies a matching implementation to operations and calls in its left operand. This rule specifies dispatch directly. It introduces no ordinary function, callback, return target or implicit result conversion.

```text
fn pair() -> (Int, Int) requires Counter {
    (Counter.Next, Counter.Next)
}

fn four() { (pair(), pair()) }

let values = four() with counting_from(10)
```

`four` inherits one `Counter` parameter. The installation supplies that parameter when `four` is called. Each call to `pair` forwards the same instance. Each `Counter.Next` selects the `Next` clause on that instance, and its answer becomes the value of that operation. The result is `((10, 11), (12, 13))`. An unrelated requirement, such as `Logger`, would remain on the enclosing function unless separately satisfied.

#### 3.4.1 Syntax and grouping

```ebnf
handled_expression = pipeline { "with" implementation_operand [ "as" identifier ] }
implementation_operand = primary { selection | arguments }
```

The operand on the right must yield a fully configured `Impl` or a live capability reference. A name can supply a zero-configuration implementation directly. Empty configuration parentheses are also allowed. Parenthesize a compound implementation expression. The clause marker `with resume` in an operation pattern remains distinct (§7). An optional `as name` introduces a lexical reference to the selected instance only in the left operand. The name is out of scope in its own configuration and after the expression. A live reference is supplied directly, without configuration parentheses.

`with` binds below all four pipes and above assignment. A leading `with` on the next line continues the preceding expression in the same block. Chains group left. Parenthesize a handled expression before piping its result or applying a suffix to the installation’s outcome. An ordinary block can be the left operand.

```text
fetch() <- retry(3) with client(config)
(fetch() with client(config)) <- retry(3)

{
    let first = Counter.Next
    (first, Counter.Next)
} with counting_from(10)
```

The first form installs one client for the retry loop. The second installs a fresh client for each attempt. The block returns `(10, 11)`. A following statement is outside its scope.

#### 3.4.2 Evaluation, dispatch and exit

1. Evaluate the right operand once in the outer environment. For a configured implementation, check prerequisites there and initialize a fresh instance. Configuration, setup and forwarding cannot select the new instance as their own default. On acquisition failure skip the left operand and release completed acquisitions. For a live reference, check its lifetime and permissions, then select the existing instance without initialization.
2. Evaluate the left operand with that instance available for the supplied interface and its declared projections. Resolve each operation and each implicit parameter of a call by §5.6.1. Explicit receivers keep their identity. For a selected operation, use the route for its nominal identity, match the evaluated arguments against the selected clauses and return the operation answer or follow the clause’s control behavior (§7). A forwarded route retains its original destination.
3. Account for the requirements of configuration, setup, clauses, forwarding and cleanup. A fresh installation discharges the uses it supplies. Rebinding resolves the corresponding default to the existing identity and records use of that identity whenever the supplied capability is used. It cannot erase the dependency on its owner. Preserve all other requirements and the handler’s answer contract. A returned function keeps its own invocation requirements. The scope does not extend to later calls merely because the function value was produced inside it.
4. Restore the outer environment on exit. Rebinding ends only the temporary default selection. The original owner retains cleanup responsibility. For a fresh installation honor cleanup exactly once on completion, failure, transfer, cancellation or abandonment. A suspension retains the live scope until resumed or discarded. Lexical `return`, `break`, `continue` and propagation keep their existing targets. A source block retains its own cleanup rules.

`e with a with b` groups as `(e with a) with b`. Establish `b` first, then `a`. Thus `a` may depend on `b`. When both supply the same interface, `a` is nearest to `e`. Leave the scope of `a` before that of `b`. A rebound instance retains its original clause environment, forwarding destinations and control target. Resumption restores the caller’s environment (§6.1).

**Open implementation strategy.** Implicit parameters describe which implementation each operation uses. No calling convention, representation of handlers, lookup algorithm or control mechanism is prescribed. The models in §§10.7–10.9 must preserve the behavior above.

#### 3.4.3 Using two instances of one effect

**Core.** Identify implicit requirements by nominal effect type, including type arguments. Keep any distinction between two instances local to the code that needs it. For example, assume a database with infallible operations on owned rows.

```text
fn get_users() requires Database {
    Database.Query("SELECT * FROM users")
}

fn save_users(rows) requires Database {
    Database.Insert(rows)
}

fn migrate(source: Database, destination: Database) {
    let rows = get_users() with source
    save_users(rows) with destination
}

fn main() {
    migrate(old, new_db)
        with postgres(old_url) as old
        with postgres(new_url) as new_db
}
```

The two Postgres installations each own one connection. The read and write reuse those connections. Neither helper knows the role of its database. `migrate` takes two ordinary arguments and needs no additional implicit `Database`. Renaming either parameter or either local alias cannot affect dispatch. Two arguments can refer to the same instance. Separate installations here establish distinct identities.

`as` also leaves the selected instance available as the default. In the example, an unqualified database operation directly in `main`’s handled expression would select the nearer `old` installation. In `migrate`, an unqualified operation outside the two rebindings would introduce a separate implicit `Database` requirement. The compiler never chooses an explicit parameter by its name or position.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [2. Values, blocks, and types](02-values-blocks-types.md) · Next: [4. Scoped calls](04-scoped-calls.md)
<!-- spec-nav:end -->
