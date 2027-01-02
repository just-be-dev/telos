<!-- spec-nav:start -->
[Index](README.md) · Previous: [5. Effect declarations and requirements (5.6–5.10)](05b-generic-effects-and-rows.md) · Next: [6. Parameterized handlers (6.2–6.5)](06b-handler-lifetimes-and-machines.md)
<!-- spec-nav:end -->

## 6. Parameterized handlers

**Core.** A named `impl Name(parameters) for Effect` declares a configurable implementation. Its operation clauses define the responses to requests routed to an installed instance.

```ebnf
impl_decl = "impl" Constructor [ generics ] [ parameters ] "for" effect_interface [ requires ] impl_block
```

**Names.** The name of an implementation starts with a capital letter, like the name of an effect, a type or an error. A binding stays lower case, whatever its value is: `let rng = SeededRandom(42)`. Declared implementations, effects, errors and functions share one namespace in a module, so an implementation cannot have the name of its effect. In an expression, a declaration hides a constructor of the same name; `.Name` and `Type.Name` still select the constructor (§2.3.3).

**The older spelling.** Programs from before this rule write the name in lower case with underscores, `counting_from` for `CountingFrom`. Accept that spelling with the same meaning: `impl counting_from(start: Int) for Counter`, installed with `given counting_from(1)`. It is a name of its own, so `impl counter() for Counter` has no clash. Inside a module, a name is used as it is declared. Behind an import, either spelling finds the implementation: when a module exports no `CountingFrom`, `counters.CountingFrom` means its implementation `counting_from`, if it has just one such name, and the other way round. So modules can change their spelling one at a time. A formatter writes the capital name at the declaration and at every use, with an imported name as its own module will have it. It leaves a name alone where the capital one is taken, as in `impl counter() for Counter`, and where it cannot tell what an imported name declares.

**Without parameters.** Leave out the parentheses: `impl MockDirectory for Directory`, installed with `given MockDirectory`. Empty parentheses mean the same in both places, and a formatter removes them. The name alone is the configured implementation: each installation of it initializes fresh state, and it can be bound, passed and stored like any other. One with parameters keeps its parentheses, also where all of its arguments are written: `given SeededRandom(42)`. Its name alone is the installer that still takes them (§6.1.8), and `given SeededRandom` is rejected. `for` tells a named implementation from a canonical one: `impl Json for Codec<Bool>` declares `Json`, and `impl Codec<Bool>` is the canonical implementation of `Codec<Bool>` (§5.6).

Write operation clauses directly in the implementation body after initialization and any forwarding declarations. An operation pattern can be followed by a comma and a continuation binding (§7). No leading `|`, enclosing `match` or method declaration is used. The same syntax applies to named, canonical, anonymous, inline and parameterized implementations. At the top level of the body, the first complete clause head through `=>` begins the clause list. After that point, only clauses are allowed. A block on the right can contain ordinary statements and nested matches. In clause position the target interface supplies the constructor namespace. Qualify ambiguous names (§5.6.5).

```ebnf
impl_clause = operation_pattern [ "," continuation_binding ] "=>" ( expression | block )
continuation_binding = identifier | "_"
```

In `Find(id), k => k(lookup(id))`, only `id` matches a request argument. The binding after the closing parenthesis belongs to the clause. It does not change the operation's arity, dispatch, coverage or usefulness. Reject a continuation name already bound in the same pattern.

```telos
impl MockDirectory for Directory {
    Find(42) => Ok(Some(alice))
    Find(_) => Ok(None)
    Count => Ok(1)
}
```

Here `alice` is an available `User`. Run initialization once per installation. On each execution, dispatch by nominal operation identity, then match evaluated arguments against that operation's clauses in source order. Execute only the first matching body. Patterns bind local variables for that clause. Apply the usual pattern typing, usefulness and exhaustiveness checks (§2.3.4). Each explicitly handled operation must cover all its argument values. Reject unreachable clauses, including a repeated nullary case. Check ordinary bodies against the declared answer after substitution, preserving success insertion (§8). Explicit continuation clauses follow §7. Matching introduces no new resumption.

```telos
impl SeededRandom(seed: Int) for Random {
    mut state = seed

    Int(min, max) => {
        state = next_random(state)
        scale(state, min, max)
    }
}

fn roll_pair() -> (Int, Int) requires Logger {
    (roll(), roll()) given SeededRandom(42)
}
```

The example assumes total helper functions `next_random` and `scale`. The generator algorithm is unspecified. `roll_pair` still requires `Logger`.

### 6.1 Installation and lookup

**Core.** An effect defines an interface and a default name for requesting its operations. Supplying an `Impl` creates a fresh installation. Supplying a live reference reuses the selected installation. Both establish a default for the visible interface and its projections in the handled expression (§3.4).

**Core.** In `expr given implementation as name`, the local name and the default refer to the same instance. With a live operand, this introduces another alias. Neither aliasing nor rebinding widens the instance’s lifetime.

```telos
fn sample() {
    {
        let a = Counter.Next
        let middle = (Counter.Next, first.Next, second.Next) given CountingFrom(50) as second
        (a, middle, Counter.Next)
    } given CountingFrom(10) as first
}
```

Under left-to-right evaluation, `sample()` yields `(10, (50, 11, 51), 12)`. The two calls through the inner default and `second` advance one counter. `first` continues to reach the outer counter. Leaving the block restores the outer default.

| Request | Selection |
| --- | --- |
| `Counter.Next` | Nearest matching binding in the body, then incoming or canonical evidence (§5.6) |
| `first.Next` | Installation identified by the captured reference |
| `let alias = first` followed by `alias.Next` | Same identity and state as `first` |

**Core.** A clause uses the environment immediately outside its selected installation (§12.5). During a clause, an unqualified default request for the handled interface uses the next outer installation when present, then follows §5.6 in the outer environment. Explicit requests retain their identities. Resumption restores the caller's environment. This lets a logger forward to an outer logger without accidental recursion.

#### 6.1.1 Requirements by identity

**Core.** Passing a capability explicitly preserves its identity. The checker records uses of explicit arguments by parameter position and uses of captures by their retained identity. Substitute actual identities at calls. The names in internal summaries are explanatory labels only. An exported summary cannot require a caller to supply a local name.

```telos
fn advance(c: Counter) -> Int {
    c.Next
}
```

Inside the nested block above, `advance(first)` uses `first` even when `second` is the default. Calling `advance` needs no implicit counter. Passing two aliases of one instance contributes one identity to the internal summary. A default request contributes `Counter` until resolved. Rebinding a default to `first` has the same identity effect as an explicit operation through `first`.

An explicit `requires` clause bounds outstanding implicit requirements. The checker always retains explicit uses, captures, ownership and lifetime constraints in the full contract, including when the source spells `requires {}`. Rebinding does not turn an effectful call into a pure one. A fresh owner discharges uses of its own identity and adds any outstanding prerequisites of setup, clauses and cleanup.

For example, the internal body requirements `{ Counter, first, second, Logger }` become `{ first, Logger }` when leaving the inner counter and `{ Logger }` when leaving the outer one. A handler that logs during initialization still requires a logger.

Standalone identity creation with `new` is deferred. Handler installation supplies fresh identities in this draft.

#### 6.1.2 Partial implementations and forwarding

**Core.** An implementation may supply operations by spreading existing evidence. Every declared operation must have a route after expansion. An omitted clause without a route is a compile-time error. Missing operations never implicitly delegate.

```telos
impl Audited(base: Storage) for Storage {
    ..base

    Write(key, value) => {
        Logger.Info("Writing {key}")
        base.Write(key, value)
    }
}

impl AuditWrites for Storage {
    ..Storage

    Write(key, value) => {
        Logger.Info("Writing {key}")
        Storage.Write(key, value)
    }
}
```

- `..base` takes routes from the explicit capability. `..Storage` resolves a default in the environment immediately outside this installation. Resolve the spread before exposing the new default. An unsatisfied outer dependency remains a requirement. The implementation cannot satisfy its own dependency.
- Match routes by nominal operation identity and compatible instantiated contract. An explicit clause group replaces the entire inherited route for its operation. Reject incomplete coverage and unreachable patterns. Conflicting inherited routes require an exhaustive explicit group. Never add operations outside the declared target interface.
- A named implementation creates a fresh identity even when it forwards every operation. Projecting this identity keeps it distinct from its base. The destination of an unchanged operation still belongs to the original provider. An overriding clause executes at the new installation and can explicitly call the base.
- Forward an unchanged operation directly to its selected destination. No synthetic intercepting clause or extra resumption is introduced. Preserve intervening frames, prompts, cleanup, clause environments, caller restoration and the original answer contract (§7). Discarding the selected continuation must also unwind intervening scopes exactly once.
- Retain the lifetime, ownership, sharing and authority dependencies of forwarded routes. Keep outstanding setup, clause and cleanup requirements such as `Logger`. For a canonical implementation a spread may reuse an exact, statically selected canonical implementation only when its prerequisites are accounted for and coherence and termination hold. A canonical spread cannot capture an installed default.

Assume `MemoryStorage` implements §5.6.5 and `CachedReader` provides a distinct reader.

```telos
(({
    let a = Reader.Read("name")
    let b = Storage.Read("name")
    let c = inspect(store)
    Storage.Write("name", "Alice")
} given CachedReader as cache)
        given Audited(raw) as store)
    given MemoryStorage as raw
```

The first read selects `cache`. The other two select the audited interface and follow its read route to `raw`. The write logs once and explicitly writes to `raw`. A later default installation cannot redirect any route already selected by a spread.

#### 6.1.3 First-class operations

**Core.** Selecting a payload operation through an interface yields a function whose requirement is resolved at invocation. Selecting it through an explicit receiver binds that receiver now. Fully applying either form dispatches immediately. Check lifetime and ownership at selection and invocation. Neither callable captures a resumption.

```telos
fn read_default() {
    Storage.Read
}

fn compare_views() {
    {
        let bound = store.Read
        let current = read_default()
        (bound("name"), current("name")) given MemoryStorage as other
    } given MemoryStorage as store
}
```

Assume no canonical `Storage` implementation. The two stores have distinct identities. The first execution uses `store` and the second uses `other`.

| Selection | Callable contract in this example | What is retained |
| --- | --- | --- |
| `store.Read` | `fn(String) -> String?` | The explicit receiver and its route dependencies |
| `Storage.Read` | `fn(String) -> String? requires Storage` | A requirement resolved at invocation |
| `Storage.Read("name")` | `String?` | The answer |
| `Effect<Storage>.Read("name")` | `Effect<Storage, String?>` | The operation identity and key |

Selecting through `store` fixes the receiver immediately. Neither `store.Read` nor a closure retaining it can escape the receiver's lifetime. An owned answer can escape. A selection through the interface uses §5.6.1 at invocation. An extracted operation cannot expose another operation outside the selected interface.

#### 6.1.4 Implementation contracts

**Core.** An `Impl` contract records configuration parameters, supplied interfaces and projections, prerequisites, capture and reuse constraints, and the relationship between the handled expression’s outcome and the installation’s answer. The expression governed by `given` is a syntactic operand. It occupies no parameter in the implementation’s configuration.

Forming a configured value evaluates the configuration arguments once in source order. Setup occurs only on installation. Check retained dependencies including forwarded bases even when the expression never performs an operation. A handler can change or abandon the expression’s answer under §7. The dispatch and exit rules of §3.4 apply equally to named, anonymous and computed implementations.

**Freshness and reuse.** Reinstalling a reusable configuration creates independent installation state. Captures outside that state follow ordinary lifetime, ownership and sharing rules. An implementation that owns a one-shot resource may be installable only once.

**Returning a view.** A helper can return a capability already owned by its caller or a projection of it. The result retains its original identity and lifetime. Creating a fresh installation inside the helper gives no right to export that installation. A bound method retains its visible receiver as well as its operation route, even when the route leads to a longer-lived base. No return implicitly transfers ownership of resource cleanup.

```telos
fn as_reader(store: Storage) -> Reader {
    store
}

fn invalid_reader() {
    as_reader(store) given MemoryStorage as store
}
```

The first definition preserves the input dependency. Reject the second because its result would outlive `store`. Apply the same check to error payloads, nested values, retained callbacks and writes into longer-lived cells.

The language requires static escape checking. Inferring generic function types (§5.10) and transferring resource scopes are deferred.

#### 6.1.5 Implementation expressions

**Core.** In expression position, `impl Effect { ... }` creates a zero-configuration implementation value. Named declarations and the longer expression form (§6.1.7) can bind parameters. All forms retain the same checked contract (§6.1.4).

```telos
fn make_counter(start: Int) {
    impl Counter {
        mut n = start
        Next => {
            n += 1
            n
        }
    }
}

fn sample_counts() {
    let install = make_counter(10)
    let first = (Counter.Next, Counter.Next) given install
    (first, Counter.Next) given install
}
```

The result is `((11, 12), 11)`. Calling `make_counter` evaluates the factory and captures `start`. Each `given install` evaluates the inner initializer once and creates a fresh identity. A `mut` declared outside the expression belongs to the enclosing execution. Capturing it can share state across invocations and triggers the ordinary escape and fiber checks (§5.2). Construction itself performs no clause, acquisition or installation. Evaluating surrounding expressions can still have effects.

A factory may return an installer when its captures permit escape. Acquire resources around the installation (§6.2). Returning an installer retaining a file after its scope ends would violate §6.3. Resolve an outer-default spread such as `..Logger` at installation, before exposing the new default. An explicit spread such as `..base` retains the lexical capability.

```telos
fn make_logger(debug: Bool) {
    match {
        debug => impl Logger {
            Info(message) => Console.Print(message)
        }
        _ => impl Logger {
            Info(message) => ()
        }
    }
}
```

Only the selected branch is evaluated. To join installer values, check that they supply the same interface and compatible installation and answer contracts. Account for the possible installation requirements and retained roots of either branch. Assume an infallible console operation. Installing the result above can require `Console` even though selecting the installer does not. Never infer reusability from a branch when the other can consume an affine capture.

#### 6.1.6 Inline installation

**Core.** At module declaration position, `impl Logger { ... }` declares a canonical implementation under §5.6. The initializer in a module-level `let install = impl Logger { ... }` remains an expression. It creates no canonical entry. The value can also be the name of an implementation, or one with its arguments (§11.5). A local implementation expression has no effect on resolution until invoked.

#### 6.1.7 Parameterized implementation expressions

**Core.** An installer expression can bind ordinary parameters and explicit generic parameters. Omit the declaration name and retain `for` before the supplied interface. These productions apply in expression position.

```ebnf
impl_expr    = inline_impl | "impl" [ generics ] parameters "for" effect_interface impl_block
inline_impl  = "impl" effect_interface impl_block
impl_block   = "{" implementation_body "}"
```

```telos
let counter = impl(start: Int) for Counter {
    mut n = start
    Next => {
        n += 1
        n
    }
}

fn sample_pair() {
    (c.Next, Counter.Next) given counter(10) as c
}
```

The result is `(11, 12)`. Both calls use the same installation. In expression position `impl() for Logger { ... }` and `impl Logger { ... }` are equivalent. Prefer the shorter spelling. A named declaration and the corresponding expression bound to an immutable name share installation semantics. Only module-level canonical declarations participate in automatic resolution (§5.6).

Constructing the expression captures lexical dependencies. Evaluate configuration arguments once from left to right. Each installation runs its own initialization and establishes a fresh identity. Parameters are visible to setup and clauses. Outer captures preserve their original identity and lifetime. An installer retaining an affine capture may be usable only once. Joining installers also requires compatible explicit parameter lists.

```telos
fn make_logger_for(environment: String) {
    impl(prefix: String) for Logger {
        Info(message) => {
            Console.Print("[{environment}] {prefix}{message}")
        }
    }
}

let log = make_logger_for("production")
Logger.Info("ready") given log("API: ")
```

The factory captures the environment once. Each configuration binds its own prefix.

```telos
effect Source<T> =
    | Get -> T

let fixed_source = impl<T>(value: T) for Source<T> {
    Get => value
}
```

Infer `T` from the explicit argument and context at each valid instantiation. `fixed_source(42)` can supply `Source<Int>`. Since `Get` may return the same value repeatedly, the checker must establish that doing so is safe. Apply the same generalization and capture restrictions as for functions. Type variables shared with mutable state cannot be independently generalized. Generic type arguments and the handled expression’s outcome are checked separately. The checked installer contract retains the parameter list, generic bounds and the facts in §6.1.4 even when source annotations are omitted.

#### 6.1.8 First-class installer types

**Core.** Use `impl` to define operation clauses, `given` to compose or supply implementations (§3.4), and `Impl<…>` in type position. Configuration binds the explicit parameters. Only installation establishes a scope.

```telos
fn simulate(random: Impl<Int, Random>, seed: Int) -> Int {
    Random.Int(1, 6) given random(seed)
}

let result = simulate(SeededRandom, 42)
```

**Proposed signature details.** List explicit argument types in call order, followed by the supplied interface. Use `Result` for installation failures and an inner `requires` for installation prerequisites. A factory has its own invocation requirements.

| Type | Contract |
| --- | --- |
| `Impl<{ Counter, Random }>` | A provision supplying both interfaces (§3.4.4). |
| `Impl<Logger>` | Install a logger without explicit arguments. |
| `Impl<String, Int, Logger>` | Accept two arguments. A single tuple argument would use `Impl<(String, Int), Logger>`. |
| `Impl<String, Result<Logger, FileError> requires File>` | Accept a path. Installation requires file access and can fail. |
| `fn() -> Impl<Logger requires Console> requires Config` | The factory requires configuration. Installing the returned logger requires the console. |

**Proposed.** A braced provision row lists the exposed keys. An inner `requires`
bounds remaining installation prerequisites after composition. Retain per-entry
contracts for spreading, including dependencies, capture restrictions, failures and
ordering. The exposed row alone cannot determine which requirements reappear after
replacement. Reject a spread if the necessary contracts are unavailable. Preserve
the ordinary lifetime and reuse restrictions of surviving captures. Initially allow
only fully configured, answer-preserving installers in lists. Use nested scopes for
live references and answer-changing handlers.

The ordinary contract accepts arbitrary compatible expression answers and preserves their successful payloads. Discharge only the requests actually supplied, retain the expression’s remaining requirements and combine any additional failures with its designated completion row. Preserve nested payload data. Check captures, reusability and the installation contract independently. An implementation restricted to a particular answer type cannot satisfy the unrestricted form.

#### 6.1.9 Operations of an implementation

**Core.** A module-level `let` that holds a configured implementation (§11.5) has the operations of its effect as members. Selecting one installs the implementation for that one request.

```telos
effect Counter =
    | Next -> Int
    | Skip(by: Int) -> Int

impl CountingFrom(start: Int) for Counter {
    mut current = start
    Next => current
    Skip(by) => {
        current += by
        current
    }
}

let ten = CountingFrom(10)

fn sample_operations() {
    let skips = [ten.Skip, fn(by: Int) { by }]
    (ten.Next, ten.Skip(2), ten.Skip(2), skips[0](5))
}
```

The result is `(10, 12, 12, 15)`.

1. `ten.Skip` means `fn(by) { Counter.Skip(by) given ten }`, and `ten.Next` means `Counter.Next given ten`. So each call installs the implementation anew (§6.1.4), unlike an operation selected through a live reference (§6.1.3), which keeps the one it has.
2. The function requires what the implementation does. Its prerequisites are resolved as at that `given` (§5.6.1).
3. This holds for another name of such a `let`, for `let plain = impl Counter { ... }`, and for the operations of an included interface (§5.6.5). It doesn't for an implementation that still takes arguments, nor for a local value.
4. A host can call the operations of each `pub let` in the main file (§11.5). `pub let ten` gives it the entries `ten.Next` and `ten.Skip`. Report a prerequisite with a known key that no implementation answers, if its effect has canonical implementations.

<!-- spec-nav:start -->
[Index](README.md) · Previous: [5. Effect declarations and requirements (5.6–5.10)](05b-generic-effects-and-rows.md) · Next: [6. Parameterized handlers (6.2–6.5)](06b-handler-lifetimes-and-machines.md)
<!-- spec-nav:end -->
