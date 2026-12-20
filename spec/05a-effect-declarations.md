<!-- spec-nav:start -->
[Index](README.md) · Previous: [4. Scoped calls](04-scoped-calls.md) · Next: [5. Effect declarations and requirements (5.6–5.9)](05b-generic-effects-and-rows.md)
<!-- spec-nav:end -->

## 5. Effect declarations and requirements

**Core.** Declare an effect as a family of named requests with typed answers. Operation names are case-sensitive and may begin with an uppercase or lowercase letter. Separate operations with `|`. Use the same spelling in declarations, implementation clauses, calls and request patterns. A `|` before the first alternative is optional when that alternative is on the line of the `=`, so `effect Default<T> = Value -> T` and `effect Default<T> = | Value -> T` declare the same effect. The arrow declares the answer delivered on execution. A nullary case omits parentheses. A payload can use named, typed parameters or positional types such as `Set(Int)`. Parameter names document positions. Argument application and matching are positional. Interface inclusions use `| ..Reader` (§5.6.5).

Applying an operation evaluates its arguments and immediately dispatches. Dispatch selects an implementation under §5.6. An effect can describe an ordinary dependency or an operation that transfers control. Both use the same declaration form. A line-leading `|` at declaration depth starts the next case. A `|` inside the error argument of `Result` joins error alternatives.

```telos
effect Random =
    | Int(min: Int, max: Int) -> Int

effect Logger =
    | Info(message: String) -> Unit

fn roll() -> Int requires { Random, Logger } {
    let n = Random.Int(1, 6)
    Logger.Info("Rolled {n}")
    n
}
```

```ebnf
effect_decl      = "effect" Constructor [ effect_parameters ] "=" operation_cases
operation_cases  = [ "|" ] operation_item { "|" operation_item }
operation_item   = operation_case | ".." effect_interface
operation_case   = ( Constructor | identifier ) [ "(" operation_param { "," operation_param } ")" ] [ "->" type ]
operation_param  = [ identifier ":" ] type
```

`effect_parameters` are the type parameters of §5.6 and §5.6.6. Only the first `|` is optional, and only when the first alternative follows the `=` on the same line. An alternative that starts its own line begins with `|`, the first one included, so `effect E =` followed by `A -> Int` on the next line is rejected. Every later alternative needs its own `|`. Reject `effect E = A B`, `effect E = | | A`, `effect E = A | | B` and a trailing `|`. The leading `|` changes nothing else: payloads, answers and inclusions (§5.6.5) read the same either way, and later alternatives may follow on the same line or on their own lines. A declaration that declares no alternative is still rejected.

### Function signatures

**Core.** The result annotation and the `requires` clause are independently optional on every function with a body, including public functions, recursive functions and closures. Omitting `requires` asks the compiler to infer the outstanding requirements even when the result type is explicit. An explicit clause is a checked upper bound and the advertised contract. An explicit `requires {}` rules out outstanding implicit requirements. Other purity constraints still apply (§5.4). Each default requirement denotes an implicit implementation parameter for that interface. An implicit parameter is identified by its instantiated effect type. A requirement can bind a local name. Names do not participate in matching or appear as labels at the call site. `given source = postgres(url)` remains invalid. Explicit instance use is tracked separately by identity (§6.1.1).

```telos
fn draw() {
    Random.Int(1, 6)
}
fn draw_typed() -> Int {
    draw()
}
fn draw_checked() -> Int requires Random {
    draw()
}
fn draw_inferred_result() requires Random {
    draw()
}
fn double(n: Int) -> Int requires {} {
    n * 2
}
```

All four draw functions export the same contract. Adding a call to `Logger.Info` inside `draw` expands the inferred rows of `draw` and `draw_typed`. The two explicitly constrained bodies then fail checking unless they satisfy `Logger` locally or extend their contracts.

```ebnf
signature    = [ "->" type { ".." full_row_variable } ] [ "requires" requirements ]
type         = ( ordinary_type | result | "_" ) { "?" }
result       = "Result" "<" type "," errors ">"
errors       = error_term { "|" error_term } | "_"
error_term   = error_name | error_set | ".." error_set
error_set    = error_set_name | error_set_variable
requirements = "_" | requirement | "{" [ requirement { "," requirement } [ "," ] ] "}"
requirement  = effect_type | row_variable | ".." row_variable | identifier ":" effect_type
```

In `Result<User?, NotFound | Offline>`, failure carries either error and success can be absent. In `requires { Users, Logger }`, both capabilities are required. A result annotation constrains completion independently of requirements. Each `_` requests inference only in its own position. Preserve `Result<A, Never>` as a result layer. A plain `Never` has no normal completion.

#### Named requirements

Write `requires db: Database` for one binding. Group multiple requirements in braces, just as with `given`. Named and unnamed entries can coexist, as in `requires { db: Database, Logger, ..R }`. Each binding is immutable and local to the body. Reject duplicate names, collisions with parameters and a named entry that repeats a requirement key. Distinct instantiations such as `Reader<Int>` and `Reader<String>` have distinct keys.

A named requirement must select an effect interface. The name denotes the implementation supplied on entry and follows the lifetime rules for live receivers. A nested `given` can replace the default without changing the named receiver. Use an ordinary function parameter to pass a record of functions.

A generic effect can express a capability such as encoding and decoding. Both requirements below follow the same resolution rules (§5.6). A canonical implementation supplies the default codec. A scoped implementation can override it for one call.

```telos
effect Database = put(key: String, value: String) -> String
effect Codec<T> =
    | encode(value: T) -> String
    | decode(input: String) -> T?

impl Codec<Bool> {
    encode(value) => value ? "true" ?? "false"
    decode(input) => match input {
        "true" => Some(true)
        "false" => Some(false)
        _ => None
    }
}

impl digits() for Codec<Bool> {
    encode(value) => value ? "1" ?? "0"
    decode(input) => match input {
        "1" => Some(true)
        "0" => Some(false)
        _ => None
    }
}

impl preview() for Database {
    put(key, value) => "{key}={value}"
}

fn save<T>(key: String, value: T) -> String
    requires { db: Database, codec: Codec<T> } {
    db.put(key, codec.encode(value))
}

fn main() {
    (save("active", true), save("active", true) given digits()) given preview()
}
```

Here `main()` returns `("active=true", "active=1")`. Both calls use `preview()` for the database. The first resolves `Codec<Bool>` canonically and the second uses `digits()`.

#### Inference and interfaces

1. Infer requirements from direct operations, invoked callees after substitution, evaluated arguments, cleanup and all reachable branches. Combine them by union. Keep instance identities distinct. Forming a callback or partial application contributes only immediate evaluation and capture costs. Track explicit receiver uses by the corresponding argument or captured identity, independently of default slots.
2. Resolve evidence under §5.6. Subtract requirements handled in a `given` scope and include setup, clause, forwarding and cleanup dependencies. Installing an implementation around an already evaluated argument cannot handle that argument's effects.
3. Solve mutually recursive definitions together to the least consistent rows, respecting explicit bounds. Generalize permitted row variables at function boundaries. Report genuinely ambiguous constraints at their source. A recursive result type may independently need an annotation.
4. Record inferred rows in exported interfaces and check callers against those interfaces. A changed public row requires rechecking dependent callers. At a closed entry point reject any requirement left after host provisioning, showing a call path to each missing capability. Installers are legal in any scope. Supplying infrastructure in `main` is a convention.
5. **Proposed.** In a parameter type, an omitted callback requirement introduces a fresh inferred row. Reflect it in the enclosing contract if invoked. Signature-only external declarations need a known contract from a provider or interface. Never silently assume purity across an unknown boundary. Use `requires {}` for a callback that needs no implicit implementations. Check §5.4 separately when purity is required.

```telos
fn twice<A, E, R>(work: fn() -> Result<A, E> requires R)
    -> Result<(A, A), E> requires R {
    (work()!, work()!)
}
```

The callback must be reusable. The first failure skips the second call. Multiple calls do not duplicate a requirement. A function that returns a callback can have a different row from that callback. Parenthesize the returned callable type to separate the two clauses.

### 5.1 Local mutation

**Core.** Each evaluation of `mut x = initial` evaluates `initial` once in the surrounding environment, then introduces a fresh private state instance for the remainder of the block. Reading `x` requests its current value. Assigning `x = e` evaluates `e` once, replaces the stored value and yields `()`. Both reading and writing carry the same state requirement. A compound assignment such as `x += n` reads, adds and writes. It provides no atomicity guarantee.

```telos
fn sum(numbers: List<Int>) -> Int {
    mut total = 0
    for n in numbers {
        total += n
    }
    total
}
```

The following expansion describes the semantics. `private_state` is compiler notation for a primitive scoped installation. It binds a fresh identity without changing any default handler. In particular, declaring a variable inside a user-defined `State` handler cannot redirect an existing `State.Get` execution.

```telos
fn sum(numbers: List<Int>) -> Int {
    private_state(0, fn(cell) {
        for n in numbers {
            cell.set(cell.get() + n)
        }
        cell.get()
    })
}
```

The loop and final read require `cell`. The enclosing installation discharges that requirement because its location remains private. The result is an integer. Effects from the initializer or other operations still propagate. For example, changing the initializer to `Clock.Now` in a suitably typed binding leaves a `Clock` requirement.

A callback may access the location repeatedly within its lifetime. Each execution of a `mut` declaration creates a separate location, including executions in different loop iterations. A closure captures the location. A value read into a `let` binding captures the value at the time of the read.

### 5.2 Escaping state

**Core.** If the location must survive its declaring block, the compiler automatically promotes it to a persistent, garbage-collected cell. Use the same `mut` syntax in both cases. The effect `Heap` tracks persistent mutable state. It covers creation of a fresh persistent cell and all its reads and writes, including reads through apparently read-only callbacks. Ordinary allocation of immutable data carries no `Heap` requirement.

```telos
fn counter() -> (fn() -> Int requires Heap) requires Heap {
    mut count = 0
    let step = fn() -> Int requires Heap {
        count += 1
        count
    }
    step
}
```

The outer row records creation. The inner row records invocation. Each execution of `counter()` creates a fresh cell. Copying the resulting closure preserves its cell.

```telos
let a = counter()
let alias = a
let b = counter()
(a(), alias(), b()) // (1, 2, 1)
```

| Use of a binding | Effect at the enclosing boundary |
| --- | --- |
| Return the current integer value | Private state is discharged. |
| Capture a mutable location in a callback that finishes locally | Private state is discharged if no alias escapes. |
| Return a closure that only reads the location | Creation and subsequent reads require `Heap`. |
| Return a closure over an immutable snapshot | No state requirement from the snapshot. |
| Store a capturing closure in a longer-lived location | Promote the captured cell and account for the store separately. |

Promotion applies to compiler-created variable cells only. It cannot extend a database lifetime, make a continuation reusable or make a fiber-local capture shareable. Reject an escape that would retain a shorter-lived capability, including through an alias or a nested record. A scoped reference stored temporarily in a local variable remains subject to §6.3.

**Core.** Track reachable captures through results, stores, operation arguments and callback contracts. Require `Heap` when a mutable location may escape and confinement cannot be established. If a closed requirement row rules out promotion, report the capture site and the path by which it escapes. Check effects before optimization, so inlining and storage choices cannot change an exported signature. A VM may use registers, shared upvalues or heap cells for private state.

### 5.3 Records, collections and aliases

**Core.** Ordinary records and lists are immutable values. A mutable binding can be reassigned to an updated value. Separate bindings retain their previous values.

```telos
mut a = { x: 1 }
let b = a
a.x = 2
(a.x, b.x) // (2, 1)
```

**Core update syntax.** An assignment target is a *place*: a variable, optionally followed by field selectors `.name` and list indices `[index]` in any order, such as `a.x`, `items[i]` or `game.rows[r][c]`. A place with selectors updates the whole binding. `a.x = 2` abbreviates `a = { ..a, x: 2 }`. `items[i] = v` stores in `items` a list equal to the old one except at index `i` (§5.3.1). Every place, plain or selected, must be rooted at a `mut` binding in scope. Reject a root that is a `let` binding, a parameter, a pattern binding or a declaration. Reject a target that is not a place, such as `f()[0] = v` or `(xs)[0] = v`. Section 5.3.1 defines evaluation order, bounds checking and atomicity for every place with selectors, including field-only places. Implementations may share storage or reuse it when no alias can observe a change.

Explicit mutable collections and references have shared identity. An immutable record containing a reference preserves that reference when copied. Reading or modifying the referenced contents still carries the corresponding effects. A `let` binding alone provides no proof of deep immutability or safe sharing.

#### 5.3.1 Indexed lists

**Core.** `List<T>` is an immutable sequence indexed from zero. `List.filled` builds a list of one repeated value. Postfix `list[index]` reads an element. An indexed place `root[index] = value` replaces an element through a `mut` binding. `List.get` reads an element without failing. There is no separate array type, mutable list or reference type for this purpose.

```telos
fn grid_demo() -> (Int, Int, Int?) {
    let zeros = List.filled(3, 0) // [0, 0, 0]
    mut grid = List.filled(2, List.filled(3, 0))
    grid[0][1] = 7
    let row = grid[1]
    (grid[0][1], row[1], List.get(zeros, 3)) // (7, 0, None)
}
```

The prelude adds three functions to the `List` namespace of `List.each` and `List.map`. Like those, they are available while no binding or declaration named `List` hides the prelude name. They are ordinary function values that can be passed, partially applied and piped, as in `xs |> List.get(0)`. All three require nothing.

```telos nofmt (not parseable yet)
List.filled<T>(count: Int, value: T) -> List<T>
List.get<T>(list: List<T>, index: Int) -> T?
List.length<T>(list: List<T>) -> Int
```

**Length.** `List.length(list)` is the number of elements, `0` for `[]`. It never fails. The valid indices of `xs` are `0..List.length(xs) - 1`, which is empty for an empty list (§2.3.7).

**Construction.** `List.filled(count, value)` evaluates its arguments in order (§2.3). It returns a list of `count` elements, each equal to `value`. A zero count yields the empty list. A negative count is a defect at the call (see *Failure* below). The value has already been evaluated by then. A count too large to allocate is a host execution limit (§2.5), not an expected error. The element type is inferred from `value`, so `List.filled(8, List.filled(8, 0))` has type `List<List<Int>>`.

The elements are copies of one immutable value. Updating one element, including through a nested place, never changes another. `List.filled` adds no sharing of its own. A value that already carries shared identity, such as a closure capturing a `mut` location, keeps that identity in every element exactly as `let b = a` keeps it.

**Reading.** Postfix `e[i]` has type `T` when `e` has type `List<T>` and `i` has type `Int`. No other type is indexable, including `String`, tuples, records, `Option` and `Result`. The index receives no conversions. When the type of `e` is not yet known, indexing constrains it to `List<α>`, so `fn first<T>(xs: List<T>) -> T { xs[0] }` checks with rigid `T`.

Evaluate `e` once, then `i` once. If `0 <= i < length`, yield the element at `i`. Otherwise report a defect at the `[`. A negative index never counts from the end. Every index of an empty list is out of range. If evaluating `e` or `i` transfers control, no read happens. Reading performs no effect. It requires only what `e` and `i` require. Reading a `mut` root is a state read (§5.1).

`List.get(list, index)` evaluates its arguments in order. It yields `Some(element)` for an index in range and `None` for any other `Int`, including negative indices. It never reports a defect.

**Syntax.** `[index]` is a postfix operator like a call's `(`. It applies only when the `[` is on the same line as the end of its operand. A `[` that starts a line begins a list literal. Line breaks are allowed between the brackets. The brackets hold exactly one expression. Reject `grid[r, c]` and suggest `grid[r][c]`. Postfix operators apply left to right, so `load()![0].name`, `handlers[i](x)`, `rows[r][c]`, `xs[i]!` and `xs[i]?` each act on the result to their left. Prefix `-` binds less tightly: `-xs[0]` is `-(xs[0])`.

There is no optional indexing. Reject `?` immediately followed by `[`, because `xs?[i]` would read like `xs?.f` (§2.3.1) yet propagate absence. Write `(xs?)[i]` to propagate, or use `List.get` or a `match`.

```ebnf
assignment = place "=" expression
place      = identifier { selector }
selector   = "." identifier | "[" expression "]"
```

**Writing.** In `root s1 … sn = value`, each selector applies to the type selected so far. A field selector requires a record with that field. An index selector requires a `List<T>` and an `Int` index. The right side must have the type of the place. Assignment applies no completion conversions (§8.3.2). An update cannot change the type of a field or element. Evaluate the place in three phases:

1. Evaluate the index expressions of the selectors from left to right, each once. Field selectors evaluate nothing.
2. Evaluate `value` once.
3. Commit. Read the current value of `root`. Follow the selectors from the outside in, and check each index against the length of the list it selects. Build the updated value and store it in `root`. The assignment yields `()`.

If phase 1 or 2 transfers control, no commit happens. If an index is out of range at commit, report a defect at that selector's `[` and leave `root` unchanged.

**Atomicity.** The commit evaluates nothing, performs no effect and cannot suspend. No computation can observe `root` between its read and its store. A failed commit stores nothing, so no partly updated list or record is ever visible, even to cleanup that runs while a defect unwinds (§7.1). Atomicity covers one assignment. Earlier statements are not undone, as for writes through captured cells in a machine clause (§6.5).

Because the commit reads `root` after the operands, a write to the same location made while evaluating them is not lost. Bounds are checked against the list actually being updated. In the following example `mark` appends to `order` and returns its argument.

```telos
fn order_demo() -> (String, List<List<Int>>) {
    mut order = ""
    mut grid = List.filled(2, List.filled(2, 0))
    let mark = fn(label: String, n: Int) -> Int {
        order = "{order}{label}"
        n
    }
    grid[mark("r", 1)][mark("c", 0)] = mark("v", 5)
    (order, grid) // ("rcv", [[0, 0], [5, 0]])
}
```

**Value semantics.** An update replaces the value stored in one location. Every other binding, element, field and captured snapshot keeps the old value. A `for` loop evaluated its list once and is unaffected by later updates to the same binding.

```telos
let original = [1, 2, 3]
mut copy = original
copy[0] = 99
(original[0], copy[0]) // (1, 99)

mut grid = List.filled(8, List.filled(8, 0))
grid[0][0] = 1
(grid[0][0], grid[1][0]) // (1, 0)
```

A functional update needs no new API. A parameter is immutable, so copy it into a `mut` binding.

```telos
fn replaced<T>(xs: List<T>, i: Int, v: T) -> List<T> {
    mut out = xs
    out[i] = v
    out
}
```

**Failure.** An index out of range, in a read or at a commit, and a negative count are defects. They signal a program error, as a zero divisor does. They are not expected errors (§8.1). They add nothing to error sets or result types, and `catch` cannot recover them. A defect runs the applicable cleanup and ends the run with a runtime failure at its location. It is deterministic, so replay reproduces it (§2.4, §10.1). Indexing adds no journal records. A program that cannot rule out a bad index uses `List.get`. An implementation must not clamp or wrap an index, return a default element or expose a host exception. A checker need not prove indices in range. It must not reject a program because a constant index is out of range, so all implementations report the same runtime defect.

**Compatibility.** Each form is new syntax or a new prelude member. A `[` directly after a complete operand on the same line was a syntax error, so no valid program changes meaning. A `[` after an operator, as in `a * [1]`, still begins a list literal. A `[` that starts a line still begins a list literal, so the following lines stay two statements:

```telos
let xs = load()
[1, 2]
```

Multi-line list literals are unaffected. A program that declares its own `List` keeps its meaning.

**Proposed diagnostics.**

| Situation | Phase and location | Message names |
| --- | --- | --- |
| Indexing a non-list | Check, at the `[` | The operand type and `List<T>` |
| Non-`Int` index or count | Check, at the index or argument | The actual type |
| Assigning through a `let` root, parameter or declaration | Check, at the statement | The root, with a suggestion to declare it with `mut` |
| Element or field type mismatch in an assignment | Check, at the statement | The place, for example `grid[_][_]`, and both types |
| A target that is not a place, `grid[r, c]` or `xs?[i]` | Syntax, at the offending token | The accepted form |
| Index out of range | Runtime defect, at the `[` | The index and the list length |
| Negative count in `List.filled` | Runtime defect, at the call's `(` | The count |

**Deferred.** Compound assignment to a place such as `xs[i] += 1` or `a.x += 1` (compound assignment applies to variables only, §5.1), optional indexing, indexing from the end, slices and ranges, `List.length` and other collection functions, indexing strings, and user-defined indexing.

### 5.4 Observational purity

**Core.** Purity describes evaluation. Within the trusted execution model, a closed, empty residual requirement projection (§5.7) certifies purity at a function boundary. A result annotation alone says nothing about the inferred requirements. Check the full residual projection including explicit instance uses. An empty list of implicit parameters alone cannot certify purity. An open or unresolved requirement projection provides no such guarantee. Instantiating a polymorphic row with `{}` can establish it. There is no separate `pure` keyword.

For the same inputs, including the closure environment, a pure invocation cannot observe ambient mutable state, expose fresh allocation identity to ordinary code, make external changes or depend on external time or scheduling. It may use isolated local mutation, allocate immutable data and return an effectful closure. Check the returned closure's own effects when it runs. Purity guarantees neither termination nor freedom from defects.

```telos
error DivisionByZero

fn divide(a: Int, b: Int) -> Result<Int, DivisionByZero> {
    b == 0 ? {
        DivisionByZero
    }
    a / b
}
```

`divide(6, 0)` produces `Err(DivisionByZero)`. Its expected failure does not require an ambient capability. `divide(6, 0)!` also transfers control on that path. The compiler must preserve that transfer, including which expressions are skipped and which cleanup actions run.

| Property | What it guarantees |
| --- | --- |
| Pure | Evaluation satisfies the observation rules above. |
| Infallible | The expected error set is empty. A function requiring `Clock` can be infallible. |
| Total | Every valid input terminates with a normal outcome. A returned `Err` is a normal result value. |
| Deterministic | The same inputs and ordered external observations produce the same behavior (§2.4). |

**Error observations.** Ordinary result comparison, when supported, uses the variant, nominal error type and comparable payload fields. Distinct declarations remain distinguishable even with identical fields. Diagnostic occurrence identity, origin, trace and diagnostic causes are outside this comparison. Observing them requires an explicit diagnostic capability (§8.5). Equal semantic results may therefore carry different diagnostics. Optimizations must preserve what authorized diagnostic observers can see, including fresh occurrences and the identity of forwarded errors.

A handler removes the requests it implements. Its implementation must account for every remaining observation. In particular, private state can be discharged only if the behavior exposed by the computation remains pure. The scheduler follows §9.3. External timing and completion order are inputs to effectful operations.

| Computation | Requirement after handling |
| --- | --- |
| `sum` above | `-> Int` |
| `main` in §1 | `-> ((Int, Int), (Int, Int))` because the counter is local and deterministic |
| A deterministic seeded generator returning two owned integers | `-> (Int, Int)` when its helpers are pure |
| A logger that forwards to `Console.Print` | `Console` until further handled |
| A native console that writes to the terminal | An external I/O requirement at the host boundary |
| A closure reading a persistent mutable cell | `Heap` on invocation |

`Heap` represents a trusted runtime operation. A script cannot declare persistent mutation pure by installing an empty handler. Host operations that read time, mutate persistent state or perform I/O must expose the corresponding observable effects (§10). The host can satisfy these requirements to run a program. Doing so does not change the script's inferred signature.

### 5.5 Derived constraints

**Core.** Check each property at its point of use from existing effect rows, capture summaries (§6.4), multiplicity, lifetime relationships and relevant host contracts. These checks introduce no new source keywords. The compiler cannot assume that an unknown implementation permits sharing or recovery.

| Question | Required evidence |
| --- | --- |
| Is the closure capture-free? | Its tracked capability set is empty. Ordinary lexical data can still be present. |
| Can a value move to a child? | All retained roots remain valid for the destination and permit transfer. Moving an affine value consumes the source owner's right. Fiber-local control targets cannot move. |
| Can children share a value? | Its representation permits shared access and its reachable roots support sharing throughout the destination lifetimes. |
| Can children invoke a closure repeatedly? | Check reusability, actual arguments, captured roots, resolved defaults and the return path. A one-time transfer does not establish permission to duplicate. |
| Can a host run it in isolation? | The host grants every dependency used or conveyed across its boundary, including explicit arguments, retained capabilities and invocation-time evidence. Check returned capabilities against export policy. |

For example, `fn() { db }` can be pure while retaining a restricted database capability. A host granting no access to that database must reject importing this closure. Conversely, `Clock.Now` can be capture-free while requiring a clock at execution. Static summaries assist authorization. The host enforces its permissions and native binding contracts.

Sharing permission does not imply that overlapping operations commute. Neither purity nor sharing licenses parallel reordering that changes the observable trace (§2.4).

#### 5.5.1 Caching, snapshots and remote execution

**Design constraints.** Automatic memoization is deferred. An explicit library combinator remains a candidate. A cross-scope cache would require pure evaluation, reusable inputs and outputs, no escaping borrows and a stable key. It must preserve occurrence diagnostics, control transfers, scheduling and logical metering. A cache must not turn an affine result into a reusable one.

```telos
fn adder(n: Int) {
    fn(x: Int) {
        x + n
    }
}

let a = adder(1)
let b = adder(2)
```

Both closures have empty tracked capture sets. They share code and differ in immutable environment. A cache keyed only by code and explicit arguments would conflate `a(10)` and `b(10)`. A remote executor likewise needs the ordinary captured data. Use separate caches per closure or include all behavior-relevant immutable environment data with code version and arguments. Skip caching when equality or encoding is unknown.

Replay eligibility follows from deterministic reconstruction and the host's operation recovery contracts (§10.2). A direct snapshot separately requires encodable live values, compatible code, recoverable pending operations and preservation of owned scopes and cleanup (§10.5). An intermediate value reconstructed by replay need not have a snapshot codec. Remote execution additionally requires portable code and environment data, safe transfer and authorization at the destination. None of these follows from purity alone.

**Experiment.** The companion `capture_model.py` checks supplied summaries. In a bounded grid of 36 profiles, three binary judgments realize all eight combinations: empty residual effects, empty tracked closure captures and safe repeated invocation in a child. The grid varies the closure environment, a default requirement, its supplied implementation and the argument. This tests independence in the model. The model assumes supplied summaries and does not infer them from source. Its snapshot and cache checks are conservative probes, not production permissions.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [4. Scoped calls](04-scoped-calls.md) · Next: [5. Effect declarations and requirements (5.6–5.9)](05b-generic-effects-and-rows.md)
<!-- spec-nav:end -->
