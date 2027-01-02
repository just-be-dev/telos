<!-- spec-nav:start -->
[Index](README.md) · Previous: [1. A complete script](01-complete-script.md) · Next: [3. Direct calls and delayed work](03-direct-calls.md)
<!-- spec-nav:end -->

## 2. Values, blocks, and types

**Core.** The language is statically typed. Functions and handlers are first-class values. The compiler infers types and effect requirements from usage. A host boundary must have a checkable signature.

### 2.1 Expressions and bindings

**Core.** Every executable construct is an expression. Normal completion produces a value, including `Unit` (written `()`). An expression that cannot complete normally has type `Never`. Named functions, handlers, types and effects are declarations.

A block evaluates expressions in order and yields its final result. Intermediate expressions are subject to the unused-result check (§8.2). An empty block yields `()`. Braces in expression position enclose an immediately evaluated block. Use an explicit `fn` to delay execution (§3). Parentheses around a block only group.

`let` and `mut` take the remainder of the nearest enclosing block as their body. Their lexical scope ends at that block’s closing brace.

| Form before body `B` | Evaluation | Result |
| --- | --- | --- |
| `let p = e` | Evaluate `e` once, bind the names in `p` immutably, then evaluate `B`. | Result of `B` |
| `mut p = e` | Evaluate `e` once, allocate a fresh mutable location for each name in `p`, then evaluate `B`. Closures can share the location. | Result of `B` |

Use an **irrefutable pattern** wherever a single binding must succeed. This includes `let`, `mut`, the item of a `for` loop, parameters of functions, closures and implementations, and the completion pattern of an implementation. The pattern must cover every value of the input type (§2.3.4). For example, a single-constructor wrapper can be unpacked directly. A parameter `Some(x): Int?` would miss `None`, so use `match` for that case.

```telos
fn swap<A, B>((a, b): (A, B)) -> (B, A) {
    (b, a)
}

fn translate(point: (Int, Int), delta: { dx: Int, dy: Int }) {
    mut (x, y) = point
    let { dx, dy } = delta
    x += dx
    y += dy
    { x, y }
}
```

Each parameter consumes one argument. A type annotation on a binding or parameter applies to the entire pattern. Names must be distinct within a pattern and across a parameter list. Each `_` discards its component. A `mut` pattern must bind at least one name. An alias and its components have independent locations in a mutable binding.

A new binding is invisible in its own initializer. If the initializer transfers control, no binding or location is created and the body is skipped (§8.1). A final `let` or `mut` has an empty body and yields `()` on normal completion. Assignment updates a mutable location and yields `()`. Sections 5.1–5.3 define private state, automatic promotion and aggregate updates.

```telos
let result = {
    let start = 10
    {
        let first = Counter.Next
        first + (Counter.Next)
    } given CountingFrom(start)
}
```

The block yields `21`. The initializer for `start` runs before handler installation. The initializer for `first` runs inside the handled expression. If a combinator repeats its callback, each invocation re-evaluates bindings inside it. Bindings outside retain their values or locations.

### 2.2 Control flow

**Core.** Conditional construction has two spellings. Both evaluate the
`Bool` condition first, exactly once. Only a true condition evaluates the value.
For a value of type `T`, success produces `Some(value)` and a false condition
produces `None`. The type is `T?`, even when `T` is itself optional.

```telos
let badge = premium ? "Pro"
let same = "Pro" ?> premium
let label = editing ? "Save" ?? "Edit"
let same_label = "Save" ?> editing ?? "Edit"
```

`??` evaluates its fallback only on absence (§2.3.1). Directly paired
`condition ? value ?? fallback` and `value ?> condition ?? fallback` select
exactly one branch. A selected `None` is still a selected value. Each branch
inherits return position (§8.3.2) and can make a proper tail call (§3.1).
Outside return position, normally completing branches must agree on a type.
`Never` is compatible with any expected result type. Check requirements and
possible failures of every branch, including skipped ones.

Put whitespace on both sides of infix `?`, `?>` and `??`. The operator starts
on the same line as its left operand. Attach postfix `?` to the operand.
`n? > 0` propagates absence before comparison. `n ?> ready` constructs an option.
`T?`, `List<T?>` and `T??` in type position keep their usual meanings.

Ordinary binary operators bind more tightly than `?` and `?>`. As with pipes
(§3.2.2), the right-pointing `?>` binds more tightly and associates to the left,
and `?` associates to the right. So `a ? b ? c` is `a ? (b ? c)`, `a ?> b ?> c`
is `(a ?> b) ?> c`, and `a ? b ?> c` is `a ? (b ?> c)`. A formatter writes these
parentheses. A `??` after such a chain belongs to its outermost construction:
`a ? b ? c ?? d` gives `d` when `a` is false. Right-associative `??` binds next,
followed by pipelines and `given`. Use a block for assignments or multiple
statements.

```telos
fn log_if(enabled: Bool) -> Unit requires Console {
    Console.Print("started") ?> enabled
}
```

Discard the normal result of a non-final expression statement or a loop body.
At a known `Unit` return destination, including an expected callback return,
evaluate the expression and complete with `()`. Without a known destination,
infer the value type as usual. Discarding a `Result`, including one under
optional layers, requires an explicit `let _ = ...` (§8.2). Discarding never
catches a transfer or failure.

Write a pattern guard as `pattern ?> condition => value` in a `match` arm. As in a value-first conditional, put whitespace on both sides of
`?>`. A false guard continues with the next arm. Guards must be pure, infallible predicates and do not count
toward exhaustiveness.

**Core.** A subjectless `match` tests one or more `Bool` expressions in source order.
Write one arm per line and end with `_ => fallback`. Evaluate each reached condition
once. Evaluate only the body of the first true arm, or the fallback if all are false.
Conditions may perform effects. The purity restriction on
pattern guards does not apply. The arms follow the same typing and return-position
rules as paired conditional expressions.

```telos
fn clamp(n: Int) -> Int {
    match {
        n < 0 => 0
        n > 100 => 100
        _ => n
    }
}
```

A top-level `=>` inside the braces immediately after `match` identifies this form.
A block or record subject may still precede a separate set of pattern arms.

```telos
let n = loop {
    let candidate = read_number()
    candidate > 0 ? {
        break candidate
    }
}
```

A `loop` yields the value supplied by `break`. All reachable breaks targeting that loop must agree on a type. A bare `break` supplies `()`. A loop with no reachable break has type `Never`. Ordinary `for` and `while` loops yield `Unit` and only admit bare breaks. The transfer `break candidate` itself has type `Never` even though the enclosing loop produces a number.

**Core.** `return value` evaluates `value` first. Only if it completes normally does the return target the nearest enclosing source-level `fn`. A bare `return` supplies `()`. `break` and `continue` target the nearest enclosing loop within that function. `continue` advances to the next iteration. All three transfers have type `Never`. Reject a transfer with no target.

Each `fn` establishes a fresh return target and hides outer loop targets. Section 7.1 defines scope and cleanup rules. The surface syntax for panic remains open.

**Proposed.** `for p in e { body }` traverses the value of `e` through the prelude effect `Iterate`:

```telos
effect Iterate<Source -> Item, State> =
    | Start(source: Source) -> State
    | Next(source: Source, state: State) -> (Item, State)?
```

Let `S` be the type of `e`. The loop makes one request of `Iterate<S>` at the `for` keyword, outside `body`, and selects its evidence under §5.6.1 like any request's: a `given` around the loop in the same body, then a declared requirement, then the canonical implementation whose key matches `S` (§5.6.3, §5.6.6). The evidence determines the item and state types, so the type of `p` never depends on `body`. `p` must be an irrefutable pattern for the item type. Reject a loop whose source has a known type that no evidence traverses, and one whose source type is not known in a declaration that cannot pass the requirement to its callers.

Evaluate `e` once. Request `Start(source)` once. Before each iteration request `Next(source, state)` with the current state. On `None` the loop completes with `()` and makes no further request. On `Some((item, state))` keep the state, bind `p` to the item in a fresh scope and evaluate `body`. Request the next item only after `body` completes or continues. A loop left by `break`, `return` or any other transfer makes no further request. `Start` and every `Next` of one execution of the loop use the same evidence; an installation made inside `body` does not affect it. The loop's requirements are those of `e`, the unresolved prerequisites of the selected evidence, and those of `body`.

The prelude implements `Iterate` for `List<T>` (by index), `Range` (§2.3.7) and the views of §2.3.8, and for no other type; `String` has none. `std/iterate` implements it for its own views. An implementation may run a loop whose evidence is one of these standard implementations by any means with the same observable trace (§2.4).

The bundled module `std/iterate` (§11.5) provides generic consumers, ordinary functions over any source with `Iterate` evidence:

```telos nofmt (not parseable yet)
fn count<S>(source: S) -> Int requires Iterate<S>
fn any<S, T, R>(source: S, test: fn(T) -> Bool requires R) -> Bool requires { Iterate<S, T>, R }
fn all<S, T, R>(source: S, test: fn(T) -> Bool requires R) -> Bool requires { Iterate<S, T>, R }
fn find<S, T, R>(source: S, wanted: fn(T) -> Bool requires R) -> T? requires { Iterate<S, T>, R }
fn fold<S, T, A, R>(source: S, initial: A, step: fn(A, T) -> A requires R) -> A requires { Iterate<S, T>, R }
fn each<S, T, R>(source: S, visit: fn(T) -> Unit requires R) -> Unit requires { Iterate<S, T>, R }
fn is_empty<S>(source: S) -> Bool requires Iterate<S>
fn first<S, T>(source: S) -> T? requires Iterate<S, T>
fn last<S, T>(source: S) -> T? requires Iterate<S, T>
fn sum<S>(source: S) -> Int requires Iterate<S, Int>
fn product<S>(source: S) -> Int requires Iterate<S, Int>
fn minimum<S>(source: S) -> Int? requires Iterate<S, Int>
fn maximum<S>(source: S) -> Int? requires Iterate<S, Int>
```

`std/list` supplies two immediate consumers that produce lists. Both accept any source with the required evidence.

```telos nofmt (not parseable yet)
fn collect<S, T>(source: S) -> List<T> requires Iterate<S, T>
fn map<S, T, U, R>(source: S, transform: fn(T) -> U requires R) -> List<U> requires { Iterate<S, T>, R }
```

Each traverses its source once, in order, like a `for` loop in its body, and calls its callback once per item it visits. `any`, `all`, `first`, `is_empty` and `find` return at the first item that decides the answer and request no further item. The evidence is resolved at the call like any requirement's, so the source's type fixes the callback's item type. The callback's requirements are the call's. A consumer is visible only where its module is imported, as `iterate.count` or by a selective import.

```telos
type Countdown = Countdown(Int)

impl Iterate<Countdown, Int, Int> {
    Start(Countdown(n)) => n
    Next(_, n) => {
        match {
            n <= 0 => None
            _ => (n, n - 1)
        }
    }
}

fn first_small(limit: Int) -> Int? {
    for n in Countdown(5) {
        n <= limit ? {
            return Some(n)
        }
    }
    None
}
```

### 2.3 Data and evaluation order

**Core.** Calls evaluate the callee first, then arguments from left to right. Indexing `list[i]` evaluates the list, then the index (§5.3.1).

```telos
type User = { id: Int, name: String }

type Option<T> =
    | Some(T)
    | None

fn display(user: User?) -> String {
    match user {
        Some(u) => u.name
        None => "Guest"
    }
}
```

Records have named fields and structural types. A function that only reads `u.name` can accept extra fields. A row variable represents those fields in the inferred input type, for example `{ name: String, ..r }`. Tagged unions support exhaustive pattern matching. Absence is explicit through `Option<T>`. Opaque nominal types allow a host to expose values while retaining control of their representation.

The examples use `Int`, `Float`, `Bool`, `String`, `Unit`, `Never`, tuples and `List<T>`. §2.3.9 defines the integer types. `Float` widths and the full inference algorithm remain open. See §§11.5–11.6 for modules and dynamic loading. Numeric behavior must satisfy §2.4.

#### 2.3.1 Optional values

**Core.** `T?` is exactly `Option<T>`. The constructors remain `Some(value)` and `None`. An ordinary call preserves the option. Exhaustive matching works with either spelling. A missing value carries no error occurrence.

| Type | Expansion | Meaning |
| --- | --- | --- |
| `List<User?>` | `List<Option<User>>` | Individual entries may be absent. |
| `List<User>?` | `Option<List<User>>` | The entire list may be absent. |
| `User??` | `Option<Option<User>>` | `None` and `Some(None)` remain distinguishable. |
| `Result<User?, E>` | `Result<Option<User>, E>` | A successful lookup may find no user. |
| `Result<User, E>?` | `Option<Result<User, E>>` | The result itself may be absent. |

**Core.** Under §7.2, postfix `expr?` evaluates the operand once. It yields the payload of `Some` or exits with absence on `None`. Its target is the lexical return target of §2.2. A function returning `T?` returns `None`. A function returning `Result<T?, E>` returns `Ok(None)`. In a function or closure with an inferred return type, `?` requires an optional success position (§8.3.3). Reject propagation when the declared target cannot accept absence. This transfer runs intervening cleanup and bypasses failure recovery. An explicit nested `fn` has its own target.

```telos
fn city(user: User?) -> String? {
    let found = user?
    let address = found.address?
    address.city
}
```

**Core.** Assume `User.address` is optional and `address.city` is a string. The following expression supplies a local fallback even in a function returning a plain string.

```telos
fn city_label(user: User?) -> String {
    user?.address?.city ?? "Unknown"
}
```

- `value?.field` evaluates the receiver once. On absence it yields `None` locally. On presence it reads the field, passing through an optional field or wrapping a plain field in `Some`. Decide from the checked field type and preserve that decision through specialization. The expression `(value?).field` explicitly propagates absence to the enclosing function.
- `value ?? fallback` yields the present payload or evaluates the fallback once on absence. Check the fallback's possible effects and errors even when it may be skipped. The operator associates to the right and binds less tightly than postfix operators.
- In expressions, adjacent `?.` and `??` are distinct operators. Write `(nested?)?` to propagate two option layers. In types, each trailing `?` adds a layer.

#### 2.3.2 Record expansion and patterns

A bare field name in a record expression reads the same-named variable. For example, `{ x, y, color: "red" }` means `{ x: x, y: y, color: "red" }`. Shorthand fields follow the same evaluation, duplicate and spread rules as explicit fields. Write `{ x, }` for a one-field record. The expression `{ x }` remains a block yielding `x`. In pattern position `{ x }` binds the field directly. Computed labels still require an explicit value.

A call of a plain name can also stand without a field name, and its field has the name of the function: `{ quote(3), sign(2) }` means `{ quote: quote(3), sign: sign(2) }`. The call may have a trailing closure (§3.1.1), and `!`, `?` or `*` may follow it: `{ load(id)!, total(xs) |x| { x.price } }` has the fields `load` and `total`. The function may be a declaration, a local variable or a parameter, since only its spelling counts. Anything else needs a written name, such as the call of a member (`List.map(xs, f)`), a constructor or an operation, a call in parentheses, the result of a pipe and a call followed by a selection or an operator. As with a variable, the comma makes the record: `{ quote(3), }` has one field and `{ quote(3) }` is a block. Two calls of one function are two fields of one name, which is an error. Renaming a function renames the fields that take their name from it, so write the name where the field has to keep it.

```telos
fn price(seats: Int) -> Int {
    seats * 12
}
fn label(seats: Int) -> String {
    "{seats} seats"
}

fn order(seats: Int) -> { price: Int, label: String, paid: Bool } {
    { price(seats), label(seats), paid: false }
}
```

**Core.** In a record type, `..R` stands for additional fields. In a value, `..record` contributes the fields of an existing value. In a record pattern, `..rest` binds the fields left after the named fields have been extracted. A row variable is a type-level remainder. A pattern binding is an ordinary record value.

```telos
fn parse_age<R>(user: { age: String, ..R })
    -> Result<{ age: Int, ..R }, ParseError> {
    { ..user, age: parse_int(user.age)! }
}

fn without_name<R>(user: { name: String, ..R }) -> { ..R } {
    let { name, ..rest } = user
    rest
}
```

The checker infers that `R` excludes the explicit field in each input type. For a user with fields `age: String` and `id: Int`, the first function preserves `id` and changes only the type of `age` on success. The second function preserves the types and capture summaries of every field except `name`.

Evaluate record entries once in source order. A later explicit field can replace a spread field, including its type, in the new immutable record. Reject duplicate explicit fields and require distinct spreads to have provably disjoint field sets. A spread cannot overwrite an earlier explicit field. A pattern can bind one remainder. Account for ownership when copying or moving fields, preserve sharing restrictions and track the roots of each retained field under §6.4. Record expansion never duplicates an affine right.

**Polymorphic field labels.** In a direct function parameter or a canonical implementation key, `{ [k]: T, ..R }` selects the lexicographically first field of a closed, nonempty record. Compare identifier spellings in ascending byte order, independently of record construction order. Declare `k` alongside the type and row parameters. Its use in brackets determines that it is a label parameter. A lowercase generic parameter must bind a label.

```telos
fn split<k, T, R>(value: { [k]: T, ..R }) -> (String, T, { ..R }) {
    let { [k]: head, ..tail } = value
    (k, head, tail)
}

fn rebuild<k, T, R>(value: { [k]: T, ..R }) -> { [k]: T, ..R } {
    let { [k]: head, ..tail } = value
    { [k]: head, ..tail }
}
```

For `split({ name: "Justin", age: 32 })`, the result is `("age", 32, { name: "Justin" })`. The field type is `Int`, and the remaining row contains just `name: String`. The compiler uses that same selection for `value[k]`, record patterns and construction. The expression `k` yields the spelling as a `String`. A string value cannot supply a label.

One step binds one label per declaration. Repeated occurrences refer to the same label. Without a remainder, the pattern describes a single-field record. Reject an empty input, unresolved open row, undeclared label or conflicting binding. Select another field by decomposing the remainder in a subsequent step. Functions with label parameters require direct calls so the compiler can specialize them before execution. For structural implementation heads over records, tagged unions and effect interfaces see §5.6.3.

#### 2.3.3 Tagged unions and variant rows

**Core.** A constructor declaration introduces a nominal identity and a payload type. A transparent tagged union describes a set of those identities with their instantiated payloads. Expand `| ..U` to include the alternatives of `U` directly. The expansion preserves each identity and payload. It creates no extra case or wrapper. Extending a union defines a new set and leaves previously checked matches against the original set intact.

```telos
type MouseEvent =
    | Click(Position)
    | Move(Position)

type KeyboardEvent =
    | KeyDown(Key)
    | KeyUp(Key)

type InputEvent =
    | ..MouseEvent
    | ..KeyboardEvent

type EditorEvent =
    | ..InputEvent
    | Save
```

```ebnf
type_decl     = "type" Constructor [ type_parameters ] "=" ( union | type )
union         = [ "|" ] alternative { "|" alternative }
alternative   = Constructor [ "(" operation_param { "," operation_param } ")" ] | ".." type
```

Only the first `|` is optional, and only when the first alternative follows the `=` on the same line, as for operation cases (§5). An alternative that starts its own line begins with `|`, the first one included. A single name after the `=` is a type: `type T = A` is an alias of `A`, and `type T = | A` declares a constructor `A`. Keep the `|` in that one case. The `|` changes nothing else, so `type T = A | B` and `type T = | A | B` declare the same union, and so do `type T = A(Int)` and `type T = | A(Int)`.

A `Click(p)` can inhabit all three unions containing that constructor. Two declarations named `Open` in `DoorState` and `ConnectionState` remain distinct even with identical payloads. Use `DoorState.Open` when the short name is ambiguous. Repeated expansion of the same identity with the same payload contributes one case. Reject incompatible instantiations of one identity in the same row. Opaque types preserve their abstraction boundary.

**Qualified selection.** A named type may qualify a visible constructor. An applied effect interface may qualify an operation (§5.6.1). In expression position, a type path with type arguments must end in a member selection. Parse the angle brackets as type arguments only when a complete type path is followed by a dot. Ordinary comparisons keep their meaning. The path is resolved statically and has no runtime value.

```telos
type Event<T> = Received(T) | Closed
type Incoming = Event<String>
type Maybe<T> = Option<T>

let receive = Event<String>.Received
let event = receive("ready")
let closed = Incoming.Closed
let items = [1, 2] |> List.map(Maybe<Int>.Some)
```

**Constructor selection.** Resolve transparent aliases, substitute type arguments and expand included constructors before selection. Check visibility at every step (§11.5). Selecting a payload constructor produces a pure function with its declared argument list and instantiated result type. Selecting a nullary constructor produces the value itself. A type argument cannot change the identity of a constructor. Reject unknown members and incompatible payloads. An unconstrained type parameter alone supplies no constructor evidence.

The rule covers tagged unions, `Option<T>`, `Result<T, E>` and request types (§5.9). A structural implementation may also select a statically bound label with `U.[k]` or `Effect<F>.[k]` (§5.6.3). Record construction continues to supply fields and an optional remainder (§2.3.2).

**Contextual selection.** In an expression or pattern, `.Case` selects the visible constructor of the expected family. Resolve aliases, type arguments and included alternatives just as for qualified selection. Never search lexical bindings or available operations by case name. A direct call can supply the expected family through a declared requirement. For example, given `click<M>(message: M) requires View<M>` inside a function declaring `requires View<Msg>`, `click(.Save)` expects a `Msg`. This also applies to constructor callbacks and closure results, including the payload of an optional result. The family must be unambiguous before considering the case name. A local installation of that effect, a partial call or competing families prevent this inference. The hint does not select an implementation or bypass ordinary type checking. Without a known family, write the qualifier. Existing bare names retain their meaning.

```telos
type Size = Small | Medium
type Weight = Medium | Bold
type Action = Resize(Size) | Reset

fn start() -> Action {
    .Resize(.Medium)
}
fn small(action: Action) -> Bool {
    match action {
        .Resize(size) => size == .Small
        .Reset => false
    }
}
```

The subject supplies a pattern's family. Expressions can use a declared return, annotated binding, assignment target, parameter, constructor payload, record field, list element or either side of equality or inequality. Paired branches inherit the expected result. A callable context selects a payload constructor by its result, including `xs |> List.map(.Received)` when the expected list element is `Event<Int>`. Two context-free operands such as `.Small == .Medium` are insufficient.

With an expected `Effect<F>`, a fully supplied operation such as `.Print("ready")` builds a description (§5.9). A `requires` clause alone never enables this spelling.

An open declaration can require known variants and preserve an unknown remainder. In `WithMouse<R>` below, `R` ranges over variant rows. In value type position, `R` denotes the union of the remaining alternatives. Instantiate it with a union such as `KeyboardEvent`. The exact remainder excludes the known constructors. The empty variant row denotes `Never`.

```telos nofmt (not parseable yet)
type WithMouse<R> =
    | ..MouseEvent
    | ..R

fn handle_mouse<R, E>(
    event: WithMouse<R>,
    next: fn(R) -> Unit requires E,
) -> Unit requires { Canvas, ..E } {
    match event {
        Click(p) => Canvas.Select(p)
        Move(p) => Canvas.MoveCursor(p)
        ..rest => next(rest)
    }
}

fn dispatch(event: EditorEvent) -> Unit requires { Canvas, Keyboard, Editor } {
    handle_mouse(event, fn(remaining) {
        match remaining {
            KeyDown(k) => Keyboard.Press(k)
            KeyUp(k) => Keyboard.Release(k)
            Save => Editor.Save
        }
    })
}
```

The illustrative capabilities above have infallible operations returning `Unit`. Infer the remainder from the actual input before any widening. For `EditorEvent` it contains precisely `KeyDown`, `KeyUp` and `Save`. On either mouse case, the callback is skipped. On another case, it receives the original value with its narrower type. Apply ordinary ownership and capture checks to both paths.

**Polymorphic constructor labels.** An unbound label in a match on a known tagged union can bind the constructor spelling and payload in one arm. For example, the following function produces `"Moved"` for `Moved(2, 3)`.

```telos
type Change = Created | Renamed(String) | Moved(Int, Int)

fn change_name(change: Change) -> String {
    match change {
        Created => "new"
        [k](payload) => k
    }
}
```

Expand `[k](payload)` once for each remaining constructor after union expansion. Each copy binds the exact spelling as a local `String` and checks the guard and body with that constructor's own payload type. Zero arguments give `()`, one gives the value itself, and several give a tuple in declaration order. In this example the two copies bind a `String` and an `(Int, Int)` respectively. A call such as `Display.display(payload)` resolves independently in each copy. All bodies must agree on a result type.

Use `[k]` to ignore the payload or add `as original` to retain the matched value. In a match on a list, `[k]` is a list of one item instead (§2.3.10). The lowercase names must be distinct and are in scope only in the guard and body. An earlier unguarded case with plain binders or wildcards removes that constructor. A guard or a partial payload pattern leaves it available. Apply the usual coverage and ownership checks to the expanded arms. The scrutinee runs once. The family must be statically known by the time the call specializes (§5.6.3). A string cannot construct a new tag. Operation descriptions use the same pattern (§5.9.1).

#### 2.3.4 Coverage and widening

**Core.** Every match must cover all possible values. A final `..rest` pattern binds the remaining alternatives. A wildcard discards them. A generic match must also account for any unknown tail unless the checker proves it empty. For the lengths of a list see §2.3.10. Remove a constructor from the remainder only after all its possible payloads have been covered. A guard alone cannot establish coverage. After matching only `Number(0)`, the remainder still admits `Number(Int)`. Preserve the capture summaries of the remaining payloads (§6.4).

Allow widening when every possible source constructor belongs to the expected union with the same instantiated payload. Check inclusion at function arguments, returns, explicitly typed bindings and compatible branch joins. For a join, take the union of the known alternatives when compatible. Widening preserves the tag, payload, ownership and lifetime. It cannot manufacture an unknown tail, establish variance through arbitrary containers or grant a narrower type without proof. Use a match to narrow.

Only the recognized `Option` and `Result` shapes have the completion behavior of §8.3. Adding a third constructor to an expanded option yields an ordinary variant union. Error sets remain a distinct kind (§8.1). Resolve canonical implementations against the checked type under §5.6. A larger union does not inherit an implementation for a subset. Equal structural unions share a coherence key. A transparent alias confers no additional implementation ownership. Open variant-row implementation heads are deferred.

#### 2.3.5 Recursive expansion and representation

```telos
type Arithmetic<A> =
    | Number(Int)
    | Add(A, A)

type Expr =
    | ..Arithmetic<Expr>

type ExtendedExpr =
    | ..Arithmetic<ExtendedExpr>
    | Negate(ExtendedExpr)
```

**Core.** Recursive expansion must be regular and guarded by a constructor. The example explicitly instantiates the children of `Add` with the desired recursive type. Spreading `..Expr` instead would preserve the original `Expr` children. Reject cycles made solely of spreads or aliases and instantiations that require infinite expansion.

Use stable logical constructor identities across modules and durable schemas. A linker may assign compact runtime tags. Reuse the original identity in expansions and remainder matches on both backends. Keep transient ordinals out of durable encodings unless a pinned schema maps them back to stable identities. Preserve specialized representations for closed types only where conversions and observations remain correct.

#### 2.3.6 Alias patterns

**Proposed.** `pattern as name` matches `pattern` and also binds `name` to the whole value that `pattern` matched. It is a pattern in every position that accepts patterns, including single bindings (§2.1), `match` arms, constructor and tuple components, and the arguments of `impl` clauses. It adds no match form and changes no existing one. A pattern without `as` keeps its present syntax and meaning.

```ebnf
pattern       = alternatives
alternatives  = aliased { "|" aliased }
aliased       = base_pattern [ "as" identifier ]
base_pattern  = existing_pattern | "(" pattern ")"
```

**Precedence.** `as` binds tighter than `|` and looser than constructor application, so `as` names the nearest alternative or component to its left. `Click(p) | Move(p) as e` means `Click(p) | (Move(p) as e)`. The alternatives then bind different names, which is an error (see **Alternatives** below). Write one of the following instead.

```telos nofmt (not parseable yet)
Click(p) as e | Move(p) as e      // alias each alternative
(Click(p) | Move(p)) as e          // parenthesize the whole or-pattern
```

Parentheses only group. `(P)` matches as `P`. Inside a constructor, `Some(A | B as e)` aliases only `B`, and `Some((A | B) as e)` aliases the payload. `as` is not an operator on expressions. The only other `as` is the instance name after a `given` operand (§3.4.1), which occurs in expression position and never inside a pattern. A pattern cannot contain `given`, so the two never meet.

**Binding.** The alias has the same scope and mutability as the pattern's other bindings. It is bound once the whole pattern has matched, before any guard runs. Matching evaluates nothing, so the alias never repeats work. Its type is the type of the matched position, narrowed to the alternatives the subpattern admits (§2.3.4). After `Authenticated(account) as s`, `s` has the type of the `Authenticated` case, and it widens to the full union where one is expected. An affine or one-shot value (§6.4) cannot be owned twice: reject the pattern when the alias and an inner binder or a second alias would both own it or part of it. Reusable values may be bound both ways.

**Alternatives.** Every alternative of an or-pattern must bind the same set of names with the same types, now including aliases. An alias in one alternative alone is therefore an error. An alias on a wildcard `_ as x` and on a binder `y as x` is accepted and binds `x` to the same value.

**Duplicates.** Within one match arm, or one `impl` clause taken as a whole, a name may be bound at most once per alternative. Reject `(P as x, Q as x)`, `Some(x) as x` and an alias that repeats a binder. Names in different alternatives are the same binding. A name may shadow an outer binding in the ordinary way. `..rest` is itself a binder and cannot take an alias. The operation pattern of an `impl` clause as a whole cannot take `as` either. Only its argument patterns can.

**Coverage.** Aliases do not change what a pattern matches. Usefulness, exhaustiveness, remainder narrowing and the unreachable-clause check (§2.3.4) treat `P as x` exactly as `P`.

```telos nofmt (not parseable yet)
match event {
    Click(p) as e => log(e, p)
    (Move(_) | KeyDown(_)) as e => log(e)
    ..rest => next(rest)
}
```

#### 2.3.7 Integer ranges

**Proposed.** `a..b` is the inclusive range of the integers from `a` to `b`. Its type is `Range`. Both bounds have type `Int`. Evaluate `a`, then `b`, each exactly once, and yield a `Range` holding the two bounds. The integers in between are never materialized, so `0..1000000000` costs the same as `0..1`. When `a > b` the range is empty. Bounds are exact like every `Int` (§2.3.9), so a range may start or end beyond any machine width.

**Precedence.** `..` binds looser than `+`, `-`, `*`, `/` and `%` and tighter than the comparisons, `==`, `!=`, `&&` and `||`. It does not associate: `a..b..c` is a syntax error. `0..n - 1` is `0..(n - 1)`, and `0..n - 1 == r` is `(0..(n - 1)) == r`. A prefix minus binds tighter still, so `-3..-1` runs from `-3` to `-1`.

**Iteration.** `for x in a..b` binds `x` to each `Int` from `a` to `b` in ascending order, one per iteration, and runs no iteration when the range is empty. The range is evaluated once before the first iteration. Advancing the loop computes the next integer from the previous one. It holds no list. `break` and `continue` behave as in a list loop (§2.2). `for` accepts any source with `Iterate` evidence (§2.2) and rejects any other operand.

**Values.** A range is an ordinary immutable value. It can be bound, passed, returned and stored. Two ranges are equal under `==` when their bounds are equal, so `1..0 == 2..0` is `false` although both are empty. A range renders as `a..b` and crosses the host boundary as its two bounds (§10.1).

**Patterns.** `lo..hi` is a pattern for any integer type (§2.3.9). It matches every integer `n` with `lo <= n <= hi`. Its bounds have the type of the matched value, or `Int` when that type is not known. Reject a bound that does not fit. Its bounds are integer literals, each optionally negated. Expressions, names and `Float` literals are rejected. Reject a range pattern whose `lo` exceeds `hi`: it matches nothing. An integer literal pattern `n` behaves as `n..n`. Range patterns compose with or-patterns, aliases, tuples and constructors like any other pattern.

```telos
fn describe(n: Int) -> String {
    match n {
        n ?> n < 0 => "negative"
        0 => "zero"
        1..9 => "digit"
        10..99 | 100..999 => "small"
        _ => "large"
    }
}
```

**Coverage.** `Int` has no finite set of cases, so a `match` on an `Int` still needs a final wildcard or binder (§2.3.4). A fixed-width type has finitely many: unguarded arms that together match its whole range are exhaustive. For both, the unreachable-arm check compares integer patterns as sets. An arm is unreachable when the integers it matches are covered by earlier unguarded arms, even when no single earlier arm covers them. After `1..5` and `6..9`, a later `3..7` is unreachable.

#### 2.3.8 Traversal views

**Proposed.** Three prelude functions return views: values that `for` traverses and that hold only their source's bounds or text. No view materializes its items, so `Range.by(0..1000000000000, 7)` costs the same as `Range.by(0..1, 7)`. A view loop follows the rules of §2.3.7: the operand is evaluated once, before the first iteration, each item is computed from the previous one, and `break`, `continue`, `return` and requests inside the body behave as in a list loop.

```telos nofmt (not parseable yet)
Range.by(range: Range, step: Int) -> Stepped
fn reversed<S>(source: S) -> Reversed<S> requires Reverse<S>
String.scalars(text: String) -> Scalars
```

`reversed` is an ordinary prelude function over the prelude effect `Reverse`, which has the operations and determined parameters of `Iterate` and traverses a source from its end:

```telos nofmt (not parseable yet)
effect Reverse<Source -> Item, State> =
    | Start(source: Source) -> State
    | Next(source: Source, state: State) -> (Item, State)?

impl<S, T, St> Iterate<Reversed<S>, T, St> requires Reverse<S, T, St>
```

The prelude implements `Reverse` for `List<T>`, `Range` and `Stepped`, and for no other type. A program may implement `Reverse` for a type it owns; `reversed` of that type then traverses through its implementation. `Reversed<S>` is opaque: only `reversed` builds one.

`Range.by` and `String.scalars` are available while no binding or declaration named `Range` or `String` hides the prelude name, and `reversed` while no binding or declaration named `reversed` does. Each is an ordinary function value; `reversed` is generic like any other.

**Steps.** `Range.by(a..b, step)` yields `a`, `a + step`, `a + 2 * step` and so on while the item is at most `b`, so the last item is `b` only when `step` divides `b - a`. It is empty when `a > b`. Arguments are evaluated in order (§2.3). A step of zero or less is a defect at the call, before any loop runs, like a negative `List.filled` count (§5.3.1). There is no descending step: write `reversed(Range.by(r, n))`.

**Library views.** The `std/iterate` constructors `enumerate`, `take`, `drop`, `zip`, `map` and `filter` store their arguments without requesting `Iterate`. The last two retain the whole callback type, including its requirement row (§5.6.3). Constructing a view evaluates the argument expressions as usual. Each traversal resolves the source and callback requirements in the consuming scope and starts fresh. A `map` callback runs once per item requested from the source. A `filter` predicate runs once per candidate examined, including discarded candidates. Traversing again repeats these effects. Even a traversal that requests zero items must provide the requirements, though it invokes neither callback. Capturing an explicit scoped instance still restricts the view’s lifetime (§6.3). Check that the source item type agrees with the stored callback when resolving the view’s implementation. A missing implementation is an error at the traversal site.

**Reversal.** `reversed(xs)` with `xs: List<T>` yields the items of `xs` from the last index down to 0, and reads the list as it was when `reversed` was called. `reversed(a..b)` yields `b` down to `a`, and is empty when `a > b`. `reversed(Range.by(a..b, step))` yields the items of `Range.by(a..b, step)` in the opposite order, starting from the last item, not from `b`: `reversed(Range.by(1..8, 3))` yields `7, 4, 1`. A `Reversed` view cannot be reversed again (there is no `Reverse<Reversed<S>>`), and `reversed` of a value with no `Reverse` evidence is rejected like any unresolved requirement (§5.6). Range items are exact `Int`s (§2.4), so every range view works past any machine width.

**Scalars.** `String.scalars(text)` yields the Unicode scalar values of `text` in order, each as a `String` of one scalar; there is no character type. It does not yield bytes or grapheme clusters: `String.scalars("héllo")` yields five items, the string of an `e` followed by U+0301 COMBINING ACUTE ACCENT, one grapheme cluster, yields two, and `String.scalars("")` none.

**No default traversal for `String`.** `for ch in text` with `text: String` is a type error, because a string has no single obvious traversal. The diagnostic names `String.scalars(text)`.

**Values.** A view is an immutable value; a list is a value (§5.3.1), so a later assignment to the variable a view was built from does not change the view. It can be bound, passed, returned, stored and traversed more than once. Its type is one of `Stepped`, `Reversed<S>` and `Scalars`. Views are not comparable with `==`: compare their sources. A view renders as the call that built it, such as `reversed(Range.by(1..8, 3))`, `reversed([1, 2])` or `String.scalars("ab")`. It crosses the host boundary as that opaque rendering and cannot be passed back (§10.1).

```telos
fn dark_columns(row: Int) -> String {
    mut out = ""
    for col in reversed(Range.by(row % 2..7, 2)) {
        out = "{out}{col} "
    }
    out // dark_columns(1) is "7 5 3 1 "
}

fn count_scalars(text: String) -> Int {
    mut n = 0
    for ch in String.scalars(text) {
        n = n + 1
    }
    n // count_scalars("héllo") is 5
}
```

#### 2.3.9 Integer types

**Core.** `Int` is the default integer type and has no size limit. Its arithmetic is exact and never overflows. An implementation may compute with the fastest integers of its platform while values fit and switch to a larger representation when they do not. That choice can affect speed and memory use only. No program can observe it, and every target must give the same results (§2.4). `BigInt` is an alias of `Int`: one type with two names.

**Proposed.** Eight fixed-width types are available where the width matters.

| Signed | Values | Unsigned | Values |
| --- | --- | --- | --- |
| `Int8` | -128 to 127 | `UInt8` | 0 to 255 |
| `Int16` | -2^15 to 2^15 - 1 | `UInt16` | 0 to 2^16 - 1 |
| `Int32` | -2^31 to 2^31 - 1 | `UInt32` | 0 to 2^32 - 1 |
| `Int64` | -2^63 to 2^63 - 1 | `UInt64` | 0 to 2^64 - 1 |

These types are distinct from each other and from `Int`, also where every value of one fits the other. There is no implicit conversion. Two different integer types in one arithmetic operation, comparison or equality test are a type error. Canonical implementations are chosen per type (§5.6), so `Int` and `Int64` may have different ones, while `Int` and `BigInt` share one.

```telos
fn fnv1a(bytes: List<UInt8>) -> UInt32 {
    mut hash: UInt32 = 2166136261
    for byte in bytes {
        let mixed = UInt32.bit_xor(hash, UInt32.from(byte))
        hash = UInt32.wrapping_mul(mixed, 16777619)
    }
    hash
}
```

**Literals.** An integer literal has no suffix. Determine its type by the first rule that applies:

1. If its expected type is an integer type, the literal has that type. Annotations, parameters, fields, element types and return types supply expected types. Under a completion of §8.3, the payload type does.
2. As an operand of an arithmetic operator, a comparison or an equality test, it has the type of the other operand when that operand has an integer type of its own.
3. Otherwise it is an `Int`.

An expected integer type of an arithmetic expression is also the expected type of its operands. An operand built only from literals has no type of its own under rule 2. In a call, check such arguments after the others, so that `pick(1, x)` can take the type of `x`. This affects checking only. Evaluation order is unchanged. `let n = 5` makes `n` an `Int` at once, and no later use changes that. An integer literal is never a `Float`.

A minus sign directly before a literal belongs to it, so `-128` is an `Int8` literal. Reject a literal whose value does not fit its type.

**Arithmetic.** `+`, `-`, `*`, `/`, `%` and prefix `-` on a fixed-width type compute the exact mathematical result, as for `Int`. If the type cannot hold that result, report an integer-overflow defect at the operator. A result never wraps or saturates, in any build or on any target. `/` truncates toward zero and `%` takes the sign of the dividend. A zero divisor is a defect at the operator. For `Int8`, `-128 / -1` overflows and `-128 % -1` is `0`. Reject prefix `-` on an unsigned operand other than a literal.

An overflow is a program error, like an index out of range (§5.3.1). It adds nothing to error sets or result types, and no `match` (§8.4) can recover it.

**Functions.** Each fixed-width type `T` has the following pure functions, called through its name, as in `UInt8.wrapping_add(a, b)`. `T.min_value` and `T.max_value` are its limits.

| Functions | Result |
| --- | --- |
| `wrapping_add`, `wrapping_sub`, `wrapping_mul` | The exact result modulo 2^width, as the value of `T` with those low bits |
| `checked_add`, `checked_sub`, `checked_mul`, `checked_div` | `T?`: `None` when the exact result does not fit or the divisor is zero |
| `bit_and`, `bit_or`, `bit_xor`, `bit_not` | Bitwise, on the two's complement form for signed types |
| `shift_left(x, count)` | Shift left, discarding the high bits. It never overflows |
| `shift_right(x, count)` | Shift right, filling with the sign bit for signed types and with zeros for unsigned types |

`count` is an `Int`. A count outside `0..width - 1` is a defect at the call. `Int` has none of these functions.

**Conversions.** Every conversion is written. The source must have a known integer type.

| Call | Result |
| --- | --- |
| `T.from(x)` | The same integer as a `T`. Reject the call unless `T` holds every value of the type of `x` |
| `T.checked_from(x)` | `T?`: `None` when the value does not fit |
| `T.wrapping_from(x)` | The value of `T` with the low bits of `x` |

`Int.from` accepts every integer type and is the only one of the three that `Int` provides. `Int64.from(n)` is rejected for an `n: Int`, which may be too large. A literal argument of a conversion is an `Int`: write `let b: UInt8 = 5` rather than `UInt8.from(5)`. §2.3.13 has those between `Int` and `Float`.

```telos
fn port(n: Int) -> UInt16? {
    UInt16.checked_from(n)
}

fn class(status: UInt8) -> String {
    match status {
        0 => "ok"
        1..127 => "error"
        128..255 => "signal"
    }
}
```

**Elsewhere.** List indexes, `List.length`, `List.filled` counts and the bounds and items of a `Range` are `Int`. A fixed-width integer renders in decimal, like an `Int`. Integer patterns are described in §2.3.7 and the host boundary in §10.

#### 2.3.10 List spread and patterns

**Core.** In a list literal, `..list` contributes the items of an existing list. In a list pattern, `..` stands for the items that no other part names, and `..rest` binds them as a list. The notation is that of records (§2.3.2).

```telos
fn sum(xs: List<Int>) -> Int {
    match xs {
        [] => 0
        [only] => only
        [first, .., last] => first + last
    }
}

fn append<T>(xs: List<T>, x: T) -> List<T> {
    [..xs, x]
}

fn around(xs: List<String>) -> List<String> {
    ["(", ..xs, ")"]
}
```

```ebnf
list         = "[" [ list_item { "," list_item } [ "," ] ] "]"
list_item    = expression | ".." expression
list_pattern = "[" [ part { "," part } [ "," ] ] "]"
part         = pattern | ".." [ identifier ]
```

**Spread.** A list literal takes any number of spreads, in any place. Evaluate its parts from left to right, each once. The result has the items of each spread list and the other items in the order written. The operand of `..` must be a `List<T>` with the item type of the literal. No other type spreads, including `Range`, `Option` and the views of §2.3.8. An operand whose type isn't known yet is a `List<α>`. The parts are read when they are evaluated: a later part that assigns to a variable never changes what an earlier `..variable` contributed. `[..xs]` equals `xs`.

**Lengths.** Write at most one `..` in a list pattern. Without it, the pattern matches lists of exactly as many items as it has parts, and `[]` matches the empty list. With it, the pattern matches every list that has at least as many items as the other parts. The parts before `..` match the first items, and the parts after it match the last. `..rest` binds the items between as a `List<T>`, which may be empty. `..` alone binds nothing. The other parts can be any patterns (§2.3.4), and a name is bound at most once (§2.3.6). `..rest` is a binder, so it cannot take `as`. A list pattern reads the list and evaluates nothing.

Binding `..rest` makes a new list. A function that takes a list apart one item at a time by calling itself with `rest` therefore does work that grows with the square of the length. Use `for`, or an index, for long lists.

**Coverage.** Lists have no finite set of lengths, so arms are exhaustive when they cover each length up to the longest that any of them looks at, and every longer list. `[]` and `[_, ..]` together cover all lists, as do `[]`, `[_]` and `[_, .., _]`. A match without `[]` or a wildcard reports `[]` as missing. The unreachable-arm check compares lengths in the same way: after `[]` and `[_, ..]`, no arm is reachable. An arm with items that can fail covers only the lists that those items match. A single binding (§2.1) needs a pattern that takes every list, so `let [first, ..rest] = xs` is rejected: use `match` or `List.get`.

**Labels.** A whole arm of the form `[k]`, with one lowercase name, is also the constructor label of §2.3.3. It is a list pattern when the value matched is a list, or when another arm of the same match is a list pattern. Otherwise it is a label. Inside another pattern, `[k]` is always a list pattern. `[k](payload)` is always a label.

**Growing.** `xs = [..xs, x]` assigns a new value, like any assignment. An implementation should reuse the storage of the old value where nothing else can refer to it, so that adding items one by one takes work proportional to their number. This is never observable: another binding, field, closure or list that holds the old value keeps it. If a part transfers control or reports a defect, `xs` is unchanged. The same holds for a place, as in `state.items = [..state.items, x]` (§5.3.1).

#### 2.3.11 Operators and implementations

**Core.** `a == b` and `a != b` compare two values of one type, and `"{value}"` shows one in text. For the language's own types they mean what this section says, and no implementation is asked. For a type with an implementation of its own they ask it.

```telos
import std/equal {Equal}
import std/display {Display}

type Money = Money(cents: Int, note: String)

// The note is for people, so it takes no part in comparing.
impl Equal<Money> {
    equal(Money(a, _), Money(b, _)) => a == b
}

impl Display<Money> {
    display(Money(cents, _)) => {
        let dollars = cents / 100
        "${dollars}"
    }
}

fn index_of<T>(xs: List<T>, x: T) -> Int? requires Equal<T> {
    mut i = 0
    for y in xs {
        x == y ? {
            return i
        }
        i += 1
    }
    None
}

fn main() {
    let lunch = Money(1200, "lunch")
    ("Paid {lunch}", index_of([lunch], Money(1200, "refund"))) // ("Paid $12", Some(0))
}
```

**Equality.** `Int`, fixed-width integers, `Float`, `String`, `Bool`, `Unit` and `Range` compare by value. Options, lists, tuples, records, results, errors and unions compare part by part: the same case, length or fields, and equal contents. Functions, live references, handles and views have no equality, and neither does a value that holds one, unless a type around it has an `Equal` of its own. Reject the comparison.

`==` asks `Equal.equal`, of `std/equal`, when the compared type is one of these.

- A type parameter of the declaration. `Equal<T>` is then a requirement like any other (§5.6.1): written in `requires`, or inferred where a function has no clause.
- A union with a canonical `Equal` of its own.
- A type with one of these inside it. `[lunch] == [other]` compares two lists of `Money` by asking about each item.

`a != b` is the opposite answer to the same request. The operands are evaluated first, from left to right. Which one a comparison is depends only on its type. Where nothing asks, there is no request and no requirement.

**One meaning.** Two parts of a program that compare the same values must agree, or a list sorted or searched under one rule would be read under another. So a type has one `Equal`.

- Reject an implementation of `Equal` that has a name, or that is an expression, and so also `given` with one. Wrap the value in a type of its own to compare it in another way.
- An `Equal` requires at most `Equal`, of its parts. Comparing two values then asks the host for nothing, fails with no error and never waits, so a guard (§2.3.3) may compare any values, and a journal records no comparison.
- Reject `equal(a, b) => a == b` for a type of its own, which would ask itself without end.
- The module that declares a type implements `Equal` for it. The main file (§11.5) may add one for another module's type that has none, and every module then uses it, the type's own too. It never replaces one, whether that is written in the type's module or follows from the shape of the type (§5.6.3). Reject it at the main file's implementation, and say which module has the other. `Display` has the same rule.

**Text.** `"{value}"` writes an integer in decimal, a `Float` in its shortest form that reads back as the same number, a `Bool` as `true` or `false` and a `String` as it is. Every other type asks `Display.display`, of `std/display`, and so does a type parameter. Unlike an `Equal`, a `Display` may require effects, such as the reader's locale, and a scoped one may be given or declared. A number, string or `Bool` in text asks the `Display` for its type that is given or declared in the same body, if there is one. The values of one text are evaluated and shown from left to right.

**Without an import.** An operator finds `Equal` and `Display` whether or not the module imports them. Import one to name it: in an implementation, or in a `requires` clause.

**What is missing.** Reject an operator that asks for a type without an implementation, such as a function in text. No host provides either effect. If inference leaves part of the type open, reject the operator and ask for an annotation. Do not choose an implementation that a later caller could contradict.

**Patterns.** A pattern tests shapes and literals, and never asks an implementation: `Money(100, _)` matches by its first field whatever `Equal<Money>` says.

**Order.** `<`, `<=`, `>` and `>=` order integers, `Float` and `String`. Strings order by the Unicode scalar values of their text, from the start: a string comes before every longer one that begins with it. This is the order of their UTF-8 bytes, and it is the same on every target, also where strings are stored as UTF-16. It is not an alphabetical order for people, which depends on a language. No other type has an order.

#### 2.3.12 Functions of `String`

**Proposed.** Six prelude functions measure, search, cut, join and make text without a traversal:

```telos nofmt (signatures only)
String.length(text: String) -> Int
String.find(text: String, part: String) -> Int?
String.slice(text: String, start: Int, end: Int) -> String
String.split(text: String, separator: String) -> List<String>
String.join(parts: List<String>, separator: String) -> String
String.from_scalar(n: Int) -> String?
```

A length or a position counts Unicode scalar values, the items of `String.scalars(text)` (§2.3.8), from 0. No function counts bytes, UTF-16 units or grapheme clusters, so every target gives the same numbers (§2.4). Nothing is normalized: `find` compares scalar by scalar, as `==` does.

**Length.** `String.length(text)` is the number of scalars, `0` for `""`.

**Find.** `String.find(text, part)` is the position of the first `part` in `text`, or `None`. `""` is at position 0 of every string.

**Slice.** `String.slice(text, start, end)` is the scalars from position `start` up to `end`, which is not included. It never fails: a position before the first scalar or after the last one is taken as that end of the string, and an `end` that is not after `start` gives `""`.

**Split and join.** `String.split(text, separator)` is the pieces between one separator and the next, so one more than there are separators. The separators are found from the left and do not overlap. An empty separator separates nothing and gives `[text]`. `String.join(parts, separator)` is the parts with `separator` between each two, and `""` for no parts. Joining what `split` gave with the same separator gives the text again. A split that would exceed the run's limit on list items is the `list-limit` defect at the call, as for `List.filled` (§5.3.1).

**From a scalar.** `String.from_scalar(n)` is the text of the one scalar value numbered `n`: `String.from_scalar(233)` is `Some("é")`. It is `None` for a number that no scalar value has, which is one below 0, above 1,114,111 (0x10FFFF) or from 55,296 to 57,343 (0xD800 to 0xDFFF, the halves of UTF-16 pairs).

The functions are available while no binding or declaration named `String` hides the prelude name, and each is an ordinary function value.

```telos
fn fields(line: String) -> List<(String, String)> {
    mut found: List<(String, String)> = []
    for field in String.split(line, "; ") {
        match String.find(field, "=") {
            Some(at) => {
                let name = String.slice(field, 0, at)
                let value = String.slice(field, at + 1, String.length(field))
                found = [..found, (name, value)]
            }
            None => {}
        }
    }
    found // fields("name=Ada; theme=dark") is [("name", "Ada"), ("theme", "dark")]
}
```

#### 2.3.13 Functions of `Float`

**Proposed.** Three prelude functions go between `Int` and `Float` and take a square root:

```telos nofmt (signatures only)
Float.from(n: Int) -> Float
Float.floor(x: Float) -> Int
Float.sqrt(x: Float) -> Float
```

Each has one right answer, so every target gives the same one to the last bit (§2.4). A sine or a logarithm is different: the mathematical libraries of two targets may round one in two ways. So the prelude has none, and a library writes them in Telos, on the operators and on these three.

**From.** `Float.from(n)` is the `Float` nearest to `n`, and of two that are as near, the one whose last bit is 0. An `n` too large for any `Float` is the `float-overflow` defect at the call. Integers up to 2^53 stay as they are. A fixed-width integer goes through `Int`: `Float.from(Int.from(b))`.

**Floor.** `Float.floor(x)` is the largest integer that is not above `x`, so `Float.floor(-1.5)` is `-2`. It is exact for every `Float`, because an `Int` has no largest value.

**Square root.** `Float.sqrt(x)` is the `Float` nearest to the square root of `x`. A negative `x` is the `negative-root` defect at the call, for a `Float` is always a number.

The functions are available while no binding or declaration named `Float` hides the prelude name, and each is an ordinary function value.

### 2.4 Deterministic execution

**Core.** Given the same program and dependency versions, language semantics, initial values and ordered sequence of host inputs at the same logical delivery points, execution must produce the same observable trace. The trace includes the order and arguments of external requests, script-visible state changes, scope cleanup and the eventual result, failure or suspension. Compare fresh identities by their creation and alias relationships. Physical addresses, elapsed time, allocation counts and collector activity are outside the trace.

The guarantee applies to every run, including a host that keeps no history. It is conditional on the inputs. A fresh clock reading or a different order of network replies can change a result. The host supplies observations through explicit effects and runtime events. Recording and replaying them is optional (§10.1).

| Source of variation | Language rule |
| --- | --- |
| Evaluation | Evaluate the callee, arguments, list indices, tuple elements and record initializers in source order. An assignment to a place evaluates its indices, then its value, then commits (§5.3.1). Evaluate only the selected conditional branch. |
| Collections | Lists iterate by index. Other iterable collections must define a stable traversal order independent of hash seeds, addresses and internal resizing. |
| Numbers | `Int` is exact, and fixed-width integers report every overflow (§2.3.9). How a target represents them is not observable. The active semantics version fixes rounding, overflow, exceptional values and observable conversions. A target must implement those rules or reject incompatible execution. |
| Identity | Preserve equality and alias relationships. Physical layout, address-derived hashes and recycled handle numbers cannot affect script behavior. |
| Scheduling | Given the same ordered host inputs, choose the same logical task transitions (§9.3). |
| External observations | Time, entropy, environment, native I/O, model output and process statistics require explicit host capabilities. |

Determinism and purity answer different questions. A counter backed by an explicit state effect can be deterministic and still require that effect. A script that sends a report can issue the same request on every replay. The durable host is responsible for preventing duplicate dispatch.

### 2.5 Garbage collection and observable lifetimes

**Core.** Garbage collection manages storage. The language defines resource lifetime through scopes and control transfers. A host may collect at different times, compact objects or run collection incrementally. Given the same host inputs and sufficient resources, those choices must preserve the trace in §2.4.

```telos
fn read_header(path) {
    File.open(path, fn(file) {
        let header = file.ReadLine!
        validate(header)!
        header
    })!
}
```

Even if the last read makes `file` unreachable from the remaining user code, the scope retains its cleanup obligation. Close the file on scope exit, including failure or cancellation. A collector may reclaim dead storage earlier only if it preserves that obligation and all observable behavior.

- **Cleanup.** The collector cannot run script finalizers, issue effects, select a cancellation winner, resume a continuation or determine when a resource is released. A host may reclaim private backing storage silently. Observable cleanup belongs to the scope owner.
- **Suspension.** Retain live values reachable from running and suspended fibers, pending one-shot continuations, closures, handler environments, cleanup records and registered host roots. Ownership transfer updates the live roots. Dropping a continuation is an explicit control operation (§7). Losing the last ordinary script reference does not cancel a pending task.
- **Observability.** Ordinary scripts have no reachability queries, weak-reference reads, finalization callbacks or raw addresses. A host that exposes memory telemetry must do so as an external observation. Such a reading can vary across runs and must be supplied from history during replay.
- **Budgets.** Physical memory exhaustion is a host execution limit. It cannot silently become a catchable expected error at a collector-dependent expression. A host that wants script-visible, repeatable budget decisions must use specified logical accounting or inject a host event at a defined delivery point.

**Proposed implementation.** Start with a precise tracing collector that can reclaim cycles involving closures, cells and handler environments. Use rooted handles for native references and release them explicitly. A host may request a collection slice between VM calls. Collector work consumes no logical scheduler turns. The choice of tracing algorithm, pause targets and native handle API remains open.


<!-- spec-nav:start -->
[Index](README.md) · Previous: [1. A complete script](01-complete-script.md) · Next: [3. Direct calls and delayed work](03-direct-calls.md)
<!-- spec-nav:end -->
