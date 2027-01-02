<!-- spec-nav:start -->
[Index](README.md) · Previous: [5. Effect declarations and requirements (5.1–5.5)](05a-effect-declarations.md) · Next: [6. Parameterized handlers (6, 6.1)](06a-parameterized-handlers.md)
<!-- spec-nav:end -->

### 5.6 Generic effects and implementation selection

**Core.** Only an unnamed module-level implementation declaration registers a canonical implementation. A named declaration or an implementation expression defines an installer (§6). Both forms can coexist with a canonical implementation of the same effect. The effect declaration needs no resolution mode. A function expresses both kinds of dependency in its `requires` clause.

```telos
effect Display<T> =
    | Show(value: T) -> String

impl Display<Int> {
    Show(value) => intrinsic.int_to_string(value)
}

impl Hexadecimal for Display<Int> {
    Show(value) => intrinsic.int_to_hex(value)
}

fn render<T>(value: T) -> String requires Display<T> {
    Display.Show(value)
}

fn decimal(value: Int) -> String {
    render(value)
}

fn configurable(value: Int) -> String requires Display<Int> {
    render(value)
}
```

Assume the two pure intrinsics render `42` as `"42"` and `"0x2A"` respectively. With no installation, all three calls below use decimal formatting. Inside this block the result is `("0x2A", "42", "0x2A")`.

```telos
(render(42), decimal(42), configurable(42)) given Hexadecimal
```

The eager body of `decimal` resolves its own execution of the call to `render` using the canonical implementation. The declared requirement of `configurable` reserves a slot for its caller to fill. Both choices survive inlining.

#### 5.6.1 Resolving a request

**Qualified operations.** In `Display<Int>.Show`, the qualifier supplies the type arguments of the effect interface. Instantiate the selected operation with these arguments before checking its operands or its expected type. Unqualified `Display.Show` continues to infer the arguments. Both forms follow the same visibility, inclusion and implementation selection rules. An explicit key must be respected even when the surrounding function declares a single different instance.

```telos
fn example() requires {} {
    let show = Display<Int>.Show
    (show(42), show(42) given Hexadecimal, show(42))
}
```

With the declarations above, this returns `("42", "0x2A", "42")`. A parameterized operation selected as a function carries its requirement. The implementation is resolved at each call. A nullary operation executes at selection. The qualifier grants no authority. For a pure request constructor, select through the request type, as in `Effect<Display<Int>>.Show` (§5.9).

Supply all key arguments. Trailing determined arguments may be omitted (§5.6.6). The selected implementation fixes them. Check any written determined arguments against that implementation and reject disagreement without trying another implementation.

**Core.** Evidence is the implementation supplied for a requirement. Check ordinary argument and expected types first. Match the requested interface and all type arguments, including declared projections where permitted (§5.6.5). Resolve each operation or required slot of a call in the following order within its current function body.

| Order | Source | Rule |
| --- | --- | --- |
| 1 | Explicit receiver such as `fmt.Show(x)` | Use that identity exclusively. Reject an invalid reference. |
| 2 | Matching `given` in this body | Select the innermost eligible fresh installation or rebound view. |
| 3 | Declared incoming requirement | Forward the implementation supplied at invocation, including when a canonical match exists. |
| 4 | Unique matching canonical implementation | Select it and recursively resolve its prerequisites in the same environment. |
| 5 | Unresolved requirement | Include it in the inferred row or reject it if the declared row excludes it. |

Two closed error sets are the same type argument when they have the same members, wherever each was written and in whatever order.

An explicit identity requirement always follows its reference. Canonical resolution applies only to unqualified interface requirements. The host supplies any remaining entry requirements. No lookup inspects undeclared dependencies of callers.

At a call, resolve each required implicit implementation parameter in the calling context. Within the callee, use those supplied implementations for its incoming requirements. An operation already resolved to a canonical implementation in the callee stays fixed: no `given` around the call changes it. The main file can choose another implementation for the whole program (§5.6.3). Explicitly captured instances retain their original identity (§6.4). A nested function has its own inferred or declared parameters. Merely constructing a function or operation description does not invoke it.

**Stored callables.** A function value keeps the typed keys of its invocation requirements when returned, assigned to a cell, or stored in a record, collection or variant. When the destination declares a callable contract, match the producer's requirements by key, independent of slot order. A producer may use a subset of the declared requirements. Substitute type arguments in the keys along with the parameters and result. Storing the callable does not select an implementation for an incoming requirement.

```telos
type Action<A> = Local(fn() -> A requires Read<A>)
effect Read<T> = Get -> T
impl Number(n: Int) for Read<Int> {
    Get => n
}

fn main() requires {} {
    let action = Local(fn -> Int requires Read<Int> {
        Read.Get
    })
    match action {
        Local(f) => (f() given Number(1), f() given Number(2))
    }
}
```

The two calls return `(1, 2)`. An explicit receiver captured by the closure would still be subject to §6.3. A `Read<String>` implementation cannot answer either call.

**Core. Multiple requirements of one interface.** An implicit requirement's key consists of the nominal effect declaration and its key arguments (§5.6.6). A row may contain several keys of the same interface. This applies to written and inferred rows, callable parameters, row spreads and implementation prerequisites. Explicit identities remain separate (§6.1.1).

```telos
fn pair<A, B>(a: A, b: B) -> (String, String)
    requires { Display<A>, Display<B> } {
    (Display.Show(a), Display.Show(b))
}
```

Check the body once. Each operation selects its slot by key, independently of request order. In an inferred version of `pair`, the two argument types remain independent. Unifiability alone never establishes key equality. When ordinary type constraints leave several eligible keys and no unique selection, reject the request as ambiguous and ask for a type annotation.

Substitute the caller's types before merging equal keys. A call to `pair(1, "a")` needs both `Display<Int>` and `Display<String>`. A call to `pair(1, 2)` needs one `Display<Int>`. Supply that same evidence to both body slots, preserving the installation's identity and state. Unify the determined arguments of equal keys and reject a conflict. Repeating a requirement cannot request two independent installations of the same key.

The same rule gives traversal of a `std/iterate.zip` view its requirements `{ Iterate<A>, Iterate<B> }`. When the sources have the same type, each still receives its own `Start` call and traversal state.

#### 5.6.2 Conditional implementations

```telos
impl<T> Display<List<T>> requires Display<T> {
    Show(items) => {
        let parts = String.join(List.map(items, Display.Show), ", ")
        "[{parts}]"
    }
}
```

**Core.** The header declares what the implementation needs. Its methods receive those prerequisites. For `render([10, 11])`, the compiler first resolves `Display<List<Int>>`. The list implementation needs `Display<Int>`. With `given Hexadecimal` this yields `"[0xA, 0xB]"`. An installation for the entire list takes precedence before any element prerequisite is sought.

A canonical implementation has no constructor arguments, installation state, fresh identity, prompt or resumption of its own. Its methods are ordinary functions checked against the operation signatures and declared prerequisites. They may invoke dependencies that suspend or transfer control. Constructing evidence runs no user initialization code. Its dependencies retain their own lifetimes, effects and sharing restrictions.

A selected implementation replaces the original requirement with the union of its unresolved prerequisites. Keep any independent operation requirements. For example, given `impl Display<Money> requires Locale`, an inferred function formatting a concrete `Money` requires `Locale`. If it explicitly declares `String requires Display<Money>`, it forwards that requirement instead. Apply §5.4 to the residual row after resolution and handling. Automatic selection alone proves no purity property.

#### 5.6.3 Generic inference and coherence

**Core.** A generic body is checked once with rigid type parameters. Matching can instantiate an implementation's parameters. It cannot choose a type for the caller merely to obtain a match. Thus `Display<Int>` cannot solve `Display<T>` for arbitrary `T`, while the list implementation can reduce `Display<List<T>>` to `Display<T>`. A local installation for `Display<Int>` likewise cannot satisfy a request for arbitrary `T`.

An inferred function body with an unresolved `Display<T>` requirement exports it with the generic signature. At each call, substitute actual types into the exported requirements and resolve them at that call site. Never reopen choices inside the body. The inference holes of §5 permit inference in their respective positions. Only written requirements reserve specific incoming slots. A type annotation that makes an inferred request concrete can change the inferred row.

- Permit multiple named alternatives. Importing one never installs it.
- Require the canonical implementation's module to own the effect or the outer nominal type of its target. Expand transparent aliases before checking ownership and overlap. The main file is exempt, since nothing imports it.
- Let the main file (§11.5) replace the canonical implementation of an effect without type parameters by declaring its own. The replacement answers in every module of the program, as though the effect's module declared it. Two in the main file still overlap.
- Never replace the canonical implementation for a type, in the main file either. Modules rely on agreeing about it, for example on how a stored value is encoded. The main file may add one for a type that has none: for `Equal` and `Display`, an opaque type, or one with a part that has none, such as a function.
- Reject a replacement whose requirements exceed a row that an imported module declares around a request it answers. Report it at the replacement.
- Reject canonical heads that can match the same concrete request, even if their prerequisites differ. Import order and relative specificity give no priority. The one exception is an implementation for a declared union in the type's own module, whatever its arguments, as in `impl Equal<Money>` or `impl<T> Equal<Box<T>>`: it goes before one derived from the shape of the type (below). An implementation for only some of the arguments, such as `Equal<Box<Int>>`, still overlaps the derived one, since a generic caller could not tell which of the two it gets.
- Require structural decrease along recursive prerequisite paths, with the constructor payload rule below. Reject unguarded cycles and ambiguous matches. A missing prerequisite remains a residual requirement. Never backtrack to a different implementation or silently restore the original requirement.
- Preserve selected evidence and exported requirements across separate compilation. Check coherence when combining modules. A new implementation that changes inferred public behavior on recompilation is a potential breaking change.

**Recursive constructor payloads.** In a structural union implementation matching `{ [k](T), ..R }`, a written prerequisite of the form `child: F<T>` follows a constructor payload. Record this step before substituting the concrete payload for `T`. Consuming the first tag to obtain `R` decreases the number of alternatives. It does not count as following a payload.

Resolve the prerequisites of a selected implementation in the usual order. If a canonical request repeats a request still being resolved on the same path, the checker may reuse the earlier evidence when both conditions hold.

- The path between them follows at least one constructor payload.
- The interface and all type arguments agree, including determined arguments.

Finish checking every other prerequisite. A missing leaf instance remains a requirement, and a scoped installation still takes precedence. Reject recursive expansion that grows the arguments of the same union family on that path. A requirement written against the whole input alias earns no payload step, even when that alias and the payload specialize to the same type.

For example, for `type Tree<T> = Leaf(T) | Node(List<Tree<T>>)`, deriving `Display<Tree<Int>>` needs `Display<Int>` and `Display<List<Tree<Int>>>`. The list implementation uses the original tree evidence for its elements. This creates a finite set of implementations. The methods run only when called on a value. As with ordinary recursive functions, termination of the method bodies is the author's responsibility. An installed implementation still can't answer a request from inside its own clause (§6.5).

**Forwarding a stored callable’s requirements.** A canonical prerequisite may forward a row determined by a callable in the implementation key. The variable must represent the callable’s whole requirement row. A variable appearing only in a determined output or as the tail of a mixed row is insufficient. For example, `std/iterate` stores the entire function type in `Mapped<S, F>`.

```telos nofmt (elided bodies)
impl<S, A, B, St, R> Iterate<Mapped<S, fn(A) -> B requires R>, B, St>
    requires { Iterate<S, A, St>, ..R } { ... }
```

Match the callable’s argument and result types one way, binding only variables of the implementation. Instantiate the row separately at each selection. Resolve each typed requirement in the same scope as the other prerequisites, preserving its key. Forward any outstanding requirements through the caller’s row, including requirements learned when a generic caller is instantiated. The usual coherence, capture and termination rules still apply.

**Structural record implementations.** A label in a canonical key (§2.3.2) selects a field before the checker resolves prerequisites. Removing that field decreases the record size. Both the field type and the remaining record are smaller than the input. A closed empty record can have a separate base implementation.

```telos
effect Equal<T> = equal(a: T, b: T) -> Bool

impl Equal<Int> {
    equal(a, b) => a == b
}
impl Equal<String> {
    equal(a, b) => a == b
}
impl Equal<{}> {
    equal(a, b) => true
}

impl<k, T, R> Equal<{ [k]: T, ..R }>
    requires { field: Equal<T>, rest: Equal<R> } {
    equal(a, b) => {
        let { [k]: x, ..xs } = a
        let { [k]: y, ..ys } = b
        field.equal(x, y) && rest.equal(xs, ys)
    }
}
```

The ordinary overlap rule still applies. For example, the implementation above overlaps a canonical `Equal<{ id: Int }>`. Use a named installer and `given` for a scoped alternative. No compiler-provided effect or runtime label lookup is needed.

**Structural row patterns.** A canonical implementation can select one member of a closed family in its key. The member syntax determines the kind of row. These patterns introduce no anonymous union or interface type.

| Head pattern | Selected member | Type of the payload | Empty case |
|---|---|---|---|
| `{ [k]: T, ..R }` | Record field | `T` is the field type | `{}` |
| `{ [k](T), ..R }` | Constructor | `T` is the normalized payload (§2.3.3) | `Never` |
| `{ [k](P) -> A, ..R }` | Operation | `P` is the argument record and `A` is the answer | `{}` |

In an interface position, such as the argument of `Effect<F>` or the parameter of `Protocol<F>` constrained by an operation row, `{}` denotes the empty interface. In a value type position it denotes the empty record. The empty tagged union is always written `Never`.

**Results.** The constructor pattern also ranges over `Result<A, E>`, as over a union with the constructors `Err` and `Ok`. The payload of `Ok` is `A`. The payload of `Err` is a failure of `E`, whose members are the errors of `E`, each under its own spelling and with its normalized payload. So the two outcomes stay apart at every step, and an error is always reached through `Err`. When `E` is `Never` the only member is `Ok`. A result keeps its error set as a distinct kind (§8.1), so this makes no error an ordinary value: a failure is itself a result, one that never holds `Ok`. `U.[k](payload)` captures the error it constructs, as `Err` does. An unbound label in a match has the same cases (§2.3.3), and one over the payload of `Err` has the errors.

```telos
error Missing(id: Int)

effect Shape<T> = shape -> String
impl Shape<Int> {
    shape => "Int"
}
impl Shape<Never> {
    shape => ""
}
impl<k, T, R> Shape<{ [k](T), ..R }> requires { payload: Shape<T>, rest: Shape<R> } {
    shape => "{k}({payload.shape}) {rest.shape}"
}
```

`Shape<Result<Int, Missing>>` gives `"Err(Missing(Int) ) Ok(Int) "`. A failure and the remaining type of a step are parts of a result. Neither is a result the program can write, so an installation for `Result<Int, Missing>` never answers for part of a larger result. Reject a result with two errors of the same spelling, since only the label tells them apart. An implementation written for a result with the same errors overlaps the derived one. A program whose own declaration hides `Ok` or `Err` gets no derived one.

Select the first spelling in ascending byte order after expanding spreads or inclusions and substituting type arguments. Bind `k` to that spelling and preserve the member's nominal identity. A pattern without a tail matches a singleton. An empty family has no such member. An optional `as U` after the closing brace binds the whole matched type for this step. The alias is fresh and is omitted from the generic parameter list. The remaining binders must be declared.

In the prerequisites of a structural implementation, `R` denotes the entire remaining type. For a record, `Codec<R>` and `Codec<{ ..R }>` select the same prerequisite. Each recursive step consumes one member. An implementation can therefore enumerate a family without receiving a value of that type.

```telos
effect Names<T> = names -> String
impl Names<Never> {
    names => ""
}
impl<k, T, R> Names<{ [k](T), ..R }> requires rest: Names<R> {
    names => "{k},{rest.names}"
}
```

Inside the implementation, a match using the already bound `[k]` tests only that member. A final `..other` after its unguarded arm binds the exact remaining alternatives. Omit this arm during specialization when no alternatives remain. An unbound label in an ordinary match retains the expansion behavior of §2.3.3.

```telos
effect Copy<T> = copy(value: T) -> T
impl Copy<Never> {
    copy(value) => value
}
impl<k, T, R> Copy<{ [k](T), ..R } as U> requires rest: Copy<R> {
    copy(value) => match value {
        [k](payload) => U.[k](payload)
        ..other => rest.copy(other)
    }
}
```

A qualified computed constructor `U.[k]` or `Effect<F>.[k]` is a unary function. It consumes exactly one normalized payload, evaluated once. The short union form `[k](payload)` remains available. Recover the declared arity even for a nullary constructor or a unary constructor whose argument is a tuple. A runtime string never supplies a constructor identity.

For operations the bound argument record uses the declared parameter names. Positional parameters use `arg0`, `arg1` and so on by position. A nullary operation takes an empty record. In `Effect<F>.[k](args)`, evaluate the record once and project its fields in declaration order. A suffix of an interface retains the original request identity and execution requirement. Its packed requests may flow back to the parent. The reverse conversion requires a match. The empty interface has no operations.

```telos
effect Rebuild<F> = rebuild(value: Effect<F>) -> Effect<F>
impl Rebuild<{}> {
    rebuild(value) => value
}
impl<k, P, A, R> Rebuild<{ [k](P) -> A, ..R } as F>
    requires rest: Rebuild<R> {
    rebuild(value) => match value {
        [k](args) => Effect<F>.[k](args)
        ..other => rest.rebuild(other)
    }
}
```

Specialization respects module visibility and opaque declarations. A module can request a structural implementation for a type, error or effect that is private to it, whether the module is run itself or imported. Another module cannot, even when it holds such a value: only the private declaration's own module decides what is compared, shown or encoded. It can offer that as a function. Constructing a description grants no dispatch authority (§5.9). Structural heads obey the usual overlap and termination checks. The prototype specializes canonical heads with one type argument and limits expansion to 256 members per family and approximately 4,096 generated declarations per program.

**Conditional requirements over members.** A label arm can range over the members of a type parameter. Check its body with a fresh rigid payload type. For a packed request, an alias also introduces a fresh rigid answer type. Neither type may escape the arm. An unguarded label or catch-all must cover the remaining members.

```telos
effect Codec<T> = encode(value: T) -> String

fn perform_encoded<F>(request: Effect<F>) -> String {
    match request {
        [k] as selected => Codec.encode(Effect.perform(selected))
    }
}

fn forward<G>(request: Effect<G>) -> String {
    perform_encoded(request)
}
```

Performing the selected request requires `F`. Encoding its answer requires `Codec<A>` for every answer type `A` in the interface, including inherited operations. Forwarding renames the family to `G` and preserves the condition. For an interface with two operations answering `Int` and one answering `String`, a caller supplies the interface, one `Codec<Int>` and one `Codec<String>`. Check all operations even if the argument expression constructs a particular request. Inspecting the arguments alone needs no permission to perform the request.

At the first direct call with a known family, substitute the member types. Merge equal keys and resolve the resulting instances using the usual priority, including scoped installations before canonical implementations. Export any residual requirements. A written bound must suffice for the generic body. Writing only `requires F` on `perform_encoded` would leave the answer codecs uncovered.

```telos
effect Show<T> = show(value: T) -> String

fn display<T>(value: T) -> String {
    match value {
        [k](payload) => Show.show(payload)
    }
}

impl<k, T, R> Show<{ [k](T), ..R }> {
    show(value) => match value {
        [tag](payload) => Show.show(payload)
    }
}
```

The function constrains its input to a tagged union and requires `Show` for each payload (§2.3.3). The implementation demonstrates the same traversal inside a structural head. The fresh label `[tag]` ranges over the whole current family. The bound label `[k]` would select just the first constructor. A nullary constructor contributes `Show<Unit>` and a constructor with several fields contributes one instance for their tuple.

For a structural variant or operation implementation with an inferred header, infer prerequisites from the requests remaining after local installations. Resolve them where the implementation is selected. Apply the same key, coverage and structural decrease checks. The constructor payload exception requires a written payload prerequisite. A recursive request for the entire unchanged input fails the decrease check. A written header fixes the contract as usual.

**Forwarding through callable rows.** Generalize the family variable and the requirements of the label arm with the function type. A requirement row can depend on several families. At a call, substitute the argument types into the whole row. Preserve unresolved dependencies on the enclosing parameters. Equal keys merge after substitution, including when two distinct family parameters receive the same type.

```telos
fn display_pair<A, B>(a: A, b: B) {
    (display(a), display(b))
}

fn display_all<T>(values: List<T>) {
    values |> List.map(display)
}

fn apply(f, value) {
    f(value)
}
```

The two inputs of `display_pair` determine separate sets of payload requirements. A nested match can use both payloads in a single instance. In `display_all`, the element type determines the family of `display`. Its requirements flow through the callback row of `List.map` (§5.8). The same rule applies to `apply(display, event)`, even though the argument determining the family follows the callback. A partial application can learn its remaining family from its use. Check the requirements when the resulting function runs.

For conditional requirements over an open family, the prototype follows direct calls, immutable local bindings, and callbacks with a declared or forwarded row. When an intervening handler or fork could change how a forwarded key is resolved, the prototype requires a declared callback instance. An escaping function with unresolved evidence and a host entry point with an open family still need a concrete wrapper. Specialization is bounded to 64 passes and 4,096 generated functions. It uses ordinary match arms and evidence slots at runtime.

#### 5.6.4 Retaining an implementation

**Core.** A collection whose invariants depend on a strategy must use consistent evidence throughout its lifetime. For example, a hash map can retain a single implementation of `HashKey<K>` providing both equality and hashing. Looking up a key under another installation must still use the original strategy. Equal keys must hash alike and behavior must remain stable while keys are stored.

Apply §6.4 transitively to stored evidence, including prerequisites of canonical implementations. Reject a map escaping the lifetime of a retained scoped instance. Recheck reusability and sharing when required. A pure lookup API must establish pure, reusable behavior and account for any retained authority. Merely storing a handler establishes none of these guarantees. Stability and the equality/hash law remain semantic obligations.

#### 5.6.5 Interface expansion and projection

**Core.** An effect can include another declared interface with `..Name`. Inclusion is transitive. Expand after substituting interface type arguments. Keep the identity of each original operation, its complete signature and its control and retention contract. Only declared inclusions establish projections. Equal method names and types alone establish no relationship.

```telos
effect Reader =
    | Read(key: String) -> String?

effect Writer =
    | Write(key: String, value: String) -> Unit

effect Storage =
    | ..Reader
    | ..Writer
    | Delete(key: String) -> Unit

fn get_name() -> String? requires Reader {
    Reader.Read("name")
}

fn inspect(reader: Reader) -> String? {
    reader.Read("name")
}
```

A single `Storage` installation supplies views of `Reader` and `Writer`. A function with `A requires { Reader, Writer }` may receive independent capabilities. The checker cannot assemble a `Storage` identity from those requirements. This remains true even if an interface adds no operations of its own.

A projection restricts the available operations while preserving the selected instance's identity, scope, state and control destinations. Passing a store to `inspect` permits only `Reader` operations through that parameter. It grants no way to recover the larger interface. Keep capture, ownership and sharing checks on the reachable evidence (§6.4). A projection never creates a fresh installation or extends a lifetime. A user record whose functions share an interface's operation names is ordinary data. It neither supplies evidence nor grants capability authority.

Deduplicate a diamond when both paths contribute the same nominal operation with the same instantiated contract. Reject incompatible contracts for the same identity and cyclic interface expansion. Distinct operations sharing a short name remain separate. Qualify ambiguous clauses with the declaring interface, for example `FileReader.Read(key) => { ... }`. Use the corresponding projected receiver or qualified interface request at a call site.

**Resolution.** Select the requested interface first, then look up the operation on that view. Apply §5.6.1 in order.

- Each `given` offers the visible interfaces of its operand and their declared projections. Within one provision apply the exact-key and unique-projection rules of §3.4.4. Rebinding a projected reference never recovers the wider interface. The nearest eligible binding wins. Installing a narrower default leaves requests through a larger interface and all explicit references unchanged.
- Among incoming requirements, prefer an exact interface. Otherwise require a unique eligible projection after accounting for proven aliases. Diagnose ambiguity between independent sources. Do not choose by order or fall back to a canonical implementation.
- Search canonical implementations only by the exact requested head. A canonical `Storage` implementation does not register a second canonical `Reader`. Once supplied, its evidence can be projected just like other evidence. Apply §5.6.3 to any explicit reuse of canonical evidence.

#### 5.6.6 Determined parameters

**Core.** An effect declaration may separate its type parameters with `->`. The parameters before the arrow are its _key_; those after are _determined_. Both sides are non-empty. An effect without an arrow has only key parameters.

```telos
effect Iterate<Source -> Item, State> =
    | Start(source: Source) -> State
    | Next(source: Source, state: State) -> (Item, State)?

type Countdown = Countdown(Int)

impl Iterate<Countdown, Int, Int> {
    Start(Countdown(n)) => n
    Next(_, n) => match {
        n <= 0 => None
        _ => Some((n, n - 1))
    }
}

fn count<S>(source: S) -> Int requires Iterate<S> {
    mut n = 0
    mut state = Iterate.Start(source)
    mut going = true
    while going {
        match Iterate.Next(source, state) {
            None => {
                going = false
            }
            Some((_, next)) => {
                n += 1
                state = next
            }
        }
    }
    n
}
```

Wherever §5.6.1 to §5.6.5 match, compare or order the type arguments of an interface, use the key arguments only. This covers matching a `given`, matching a declared requirement, matching a canonical head, overlap and structural decrease. Canonical heads overlap when their keys can match the same request, whatever their determined arguments. Ownership is decided by the first key argument.

After evidence is selected for a request, unify the determined arguments of the request with those of the evidence (_improvement_). If they differ, reject the request with a type error at the request. Never select other evidence because of a difference in determined arguments, and never make a key more specific to obtain a match: §5.6.3's rule that the checker cannot choose a type for the caller is unchanged for keys. When the evidence for a request is already certain where it is made, the improved types flow into the rest of the body, so `Iterate.Next(Countdown(3), state)` answers `(Int, Int)?`.

In an implementation head, each type variable in a determined argument must occur in a key argument, or be a determined argument of a declared prerequisite whose key arguments satisfy this rule (_coverage_). Reject other heads. `impl<T> Iterate<List<T>, T, Int>` and `impl<S, T, St> Iterate<Reversed<S>, T, St> requires Backward<S, T, St>` are accepted; `impl<T> Iterate<Countdown, T, Int>` is rejected. An implementation head writes every type argument.

In a requirement, a prerequisite or a callable type, trailing determined arguments may be omitted. An omitted argument denotes a distinct type fixed by the evidence. Within a declaration that declares the requirement it is abstract: `count` above cannot use an item as an `Int`, and a caller cannot choose it. A requirement may name a determined argument, as in `requires Iterate<S, Int>`; selection still uses the key, and a call whose evidence determines another item type is rejected by improvement. Requirements of one declaration with equal keys denote one requirement; their determined arguments are unified. Diagnostics print a requirement with the determined arguments its signature omitted left out, so `count` reads `requires Iterate<S>`.

The dependency holds per evidence value, not globally. A named implementation or a `given` may determine other types for a key than the canonical implementation does, because the evidence in force at each site is statically known. Among canonical implementations a key has at most one implementation, so it has at most one set of determined arguments. Write a second traversal of a type as a named implementation or over a wrapper type.

Determined arguments add no run-time representation: evidence is selected and passed exactly as for key-only effects.

#### 5.6.7 Effect parameters

**Core.** A generic parameter can stand for one effect. Infer its kind from
the declaration signature. In the following example `F` stands for an effect
and `A` stands for its operation's answer type.

```telos
fn execute<F, A>(request: Effect<F, A>) -> A requires F {
    Effect.perform(request)
}

type Job<F> = Request(Effect<F, String>)
effect Model<F> = Generate -> Job<F>

fn agent<F>() -> String requires { Model<F>, F } {
    match Model.Generate {
        Request(request) => execute(request)
    }
}
```

1. The first argument of `Effect` (§5.9) is an effect position. Propagate this
   constraint through the arguments of declared types and effects to a fixed
   point, independent of declaration order. Here the field of `Request`
   constrains the parameter of `Job`, which constrains the parameter of
   `Model` and in turn the parameter of `agent`.
2. An effect argument is an effect parameter or a declared effect with all
   of its arguments supplied. A composed effect (§5.6.5) counts as one.
   Given `Workspace`, `Coding` and `Reader<T>`, the requirements
   `Model<Workspace>`, `Model<Coding>` and `Model<Reader<String>>` are
   well formed. Reject `Model<String>` and `Model<Reader>`. An argument
   selects an interface identity. It carries no live installation.
3. In `requires F`, an effect parameter introduces exactly one implicit
   requirement. Without an effect constraint a bare requirement parameter
   retains its requirement-row meaning (§5.8). Reject using a parameter
   both as an effect and as a value type or a spread row. Report the
   incompatible use at its source.
4. Check the generic body once with its parameters rigid, except as in §5.6.8. At a call, share
   the substitution between the signature and the requirements. A typed
   argument or a uniquely matching requirement such as `Model<Coding>`
   can determine `F`. Listing `F` first has the same meaning. Reject
   an undetermined or ambiguous selection.
5. Forward the chosen evidence under the formal parameter. On specialization,
   resolve the concrete requirement by §5.6.1 with the full key (§5.6.6).
   Two parameters may select distinct keys of the same declaration. A
   nearer installation for a different key must never intercept a forwarded
   request. A missing concrete requirement follows the usual rules for
   inferred and bounded rows.

#### 5.6.8 Implementations for an effect parameter

**Core.** A named implementation can answer whichever effect one of its type parameters stands for. Its only operation clause has the label `[k]` in place of an operation. It answers every operation of the effect.

```telos
impl Logged<F> for F requires { Log, F } {
    [k](args) => {
        Log.say(k)
        Effect.perform(Effect<F>.[k](args))
    }
}

impl Remote<F>(name: String) for F requires Wire {
    [k](args), resume => match receive(send(name, Effect<F>.[k](args))) {
        Ok(answer) => resume(answer)
        Err(why) => Err(why)
    }
    return(value) => Ok(value)
}

fn total() -> Result<Int, Unreachable> requires Wire {
    (Visits.Record("home") + Visits.Count) given Remote<Visits>("visits")
}
```

```ebnf
any_effect_impl = "impl" Constructor generics [ parameters ] "for" type_parameter [ requires ] impl_block
every_operation = "[" identifier "]" [ "(" ( identifier | "_" ) ")" ] [ "," continuation_binding ]
effect_choice   = Constructor "<" effect_interface ">" [ arguments ]
```

1. The target is a bare type parameter of the implementation. The parameter is an effect parameter (§5.6.7) and can appear in the parameters, the `requires` row and the body.
2. In the clause, `k` is the spelling of the requested operation. `args` is its argument record, as in a structural operation head (§5.6.3): declared parameter names, `arg0`, `arg1` and so on by position, and an empty record for a nullary operation. Omitting the parentheses ignores the arguments. A label arm in an ordinary match binds bare arguments instead (§2.3.3), because it has no head that names the record type.
3. `Effect<F>.[k](args)` constructs the same request again. As everywhere in a clause, performing it reaches the next outer implementation (§6.1), and `requires F` declares that one.
4. The continuation takes the operation's own answer. A clause without one returns that answer. Setup, `return`, state and lifetime follow §6 and §7 without change.
5. Each use names the effect: `Remote<Visits>`. The brackets hold exactly one effect with all of its arguments, declared or composed (§5.6.5). Infer any other type parameters from the arguments of the call. The effect is never inferred from the handled expression, since that would let a change in the body select another effect. A name without brackets is an error that asks for the effect.
6. Reject a second clause, a clause for a named operation, and a spread. The label clause leaves nothing for them to answer.
7. Check the clause once for each effect a use names, with `k`, the argument record and the answer replaced by those of each operation in turn. Report an operation that does not fit, such as one whose argument has no `Codec`, with that effect. The module that names the effect asks for what the clause needs, so its own private types work here (§5.6.3). An implementation that no use names gets no such check. This differs from §5.6.7, where a body is checked once with a rigid parameter, for the same reason as a structural implementation: the prerequisites of each member depend on its types.
8. A use inside a declaration with a type parameter cannot name that parameter, because its operations are not known there. The exception is the body of an implementation that is itself named with the effect, which is checked at a declared one (rule 9). An effect parameter of a function could be allowed later by checking the function for each effect its callers name, as for a function over members (§2.3.3).

9. An implementation of another effect can have an effect parameter too. If its body names the parameter in such a use, as in `Stepping<F>(first)`, each use of it names the effect in the same way: `Actor<Room>([], step)`. It is checked for each effect that a use names, as in rule 7, and supplies what its own head says. Without an effect it is an error that asks for one.

```telos
impl Actor<F, S, R>(first: S, step: fn<A>(S, Effect<F, A>) -> (S, A) requires R) for Receiver requires { R, Kept<S> } {
    Receive(letter) => answer_to(Protocol<F>.request(letter.operation, letter.arguments)) given Stepping<F>(first, step)
}
```

A canonical implementation cannot take this form. `impl<F> F` would answer every request in the program that nothing else answers, and would overlap every other canonical implementation.

`name<` followed by a type name, `>` and `(` starts an effect choice. Every other use of `<` after a value stays a comparison.

### 5.7 Unified computation rows

**Core.** The checker uses one row system for completion modes and capability requirements. A computation contract pairs a successful payload type with a row. Its **completion projection** determines the outer value structure of §8.3. Its **requirement projection** determines the capabilities needed to execute it. Source signatures retain the notation of §5. The following labels are internal compiler notation.

| Source return signature | Payload | Completion projection | Requirement projection |
| --- | --- | --- | --- |
| `-> Int` | `Int` | `{}` | Inferred |
| `-> Result<Int, Never>` | `Int` | `{ Fail<Never> }` | Inferred |
| `-> Int??` | `Int?` | `{ Absent }` | Inferred |
| `-> Result<User?, DbError> requires Database` | `User` | `{ Absent, Fail<DbError> }` | `{ Database }` |
| `-> Result<User, DbError>? requires Database` | `Result<User, DbError>` | `{ Absent }` | `{ Database }` |

`Absent` and `Fail<E>` specify supported outcomes. Only the compiler introduces or consumes these labels. They cannot be implemented, installed, supplied by a host or written as capabilities in a requirement row. A non-resumable operation of a user-defined effect remains a capability request. Resumability alone cannot classify a row entry.

#### 5.7.1 Contracts, transfers and values

Keep three facts distinct.

1. **Declared contract.** Preserve the advertised outcome shape and requirements even if a particular body never exercises them. In particular, `Fail<Never>` records a result layer with no possible failure payload. It is distinct from an omitted failure label.
2. **Body behavior.** Track performed operations and transfers with their actual destinations. Calls contribute their invocation requirements along with those of callee and argument evaluation. A returned `None` or `Err` is data until a construct consumes it. A bare declared error or bound occurrence contributes a failure transfer, not a normal payload (§8.1). Propagation checks the outer layer and targets the appropriate boundary (§7.2). Keep a forwarded value distinct from a raised failure.
3. **Materialized outcome.** On ordinary completion, apply §8.3 to the payload and the declared completion projection. Preserve this value contract even when an optimized backend uses several destinations.

For a function `find(id) -> Result<User?, DbError> requires Database`, all three expressions below request `Database`. Assume no local implementation discharges it yet.

| Expression | Value on the continuing path | Transfers introduced by propagation |
| --- | --- | --- |
| `find(id)` | `Result<Option<User>, DbError>` | None |
| `find(id)!` | `Option<User>` | Failure to the active failure boundary |
| `find(id)!?` | `User` | Failure to that boundary or absence to the lexical return target |

In §7.2 the callback captures failures as errors and returns absence as a successful optional result. Group transfers by destination before union or discharge. Check the lifetime and fiber owner of each target. Local returns, loop exits, cancellation and panic do not become public completion labels.

#### 5.7.2 Row operations and polymorphism

Apply these rules when combining compatible row contributions at the same boundary. Union describes possible outcomes and requirements. It neither sequences operations nor authorizes reordering.

- Keep one `Absent` if either contribution includes it. If either includes a failure layer, keep one `Fail` with the union of the contributed nominal error sets, even when that union is empty.
- Merge implicit capability requests by nominal interface and equal key arguments (§5.6.6). Repeat after substitution and row expansion. Unify determined arguments only for equal keys. Keep distinct explicit identities and default slots separate until identity or selection proves them equal (§6.1.1).
- Resolve capability entries under §5.6. Replace a selected canonical implementation's requirement with its unresolved prerequisites. Preserve unrelated entries. Apply the ordinary scope rules to any control transfers introduced by executing code.
- Bound row variables by their allowed categories. The solver supports requirement-only, completion-only and full rows. Preserve these bounds on open tails and through substitution. Retain unresolved unions as constraints when a decomposition is undetermined. When `R` is a row parameter, `A requires R` ranges over requirements only. See §5.6.7 for a single effect parameter.
- Fix the distinction between abstract payload data and recognized completion layers when checking a generic definition. Preserve it through specialization and separate compilation. For example, a callback checked as returning opaque `B` in an ordinary map still contributes a single element of type `B` when instantiated at `Int?`.

At a checked boundary, purity requires a closed, empty residual requirement projection (§5.4). Completion labels alone cannot make a function impure. Capture, multiplicity and lifetime checks remain independent. Export the contract and necessary summaries. Backends receive evidence and control destinations without a runtime row solver.

### 5.8 Row expansion and generic propagation

**Core.** `..` expands a compatible row at the point where it appears. Infer its category from its position and check it consistently across the declaration. Declare generic variables explicitly in annotated signatures. An inferred signature generalizes eligible variables. In the table, the same letter illustrates different declarations.

| Position | Expansion | Combination |
| --- | --- | --- |
| Record type | `{ name: String, ..R }` | Additional disjoint fields (§2.3.2) |
| Variant declaration | `\| ..R` | Remaining nominal constructors (§2.3.3) |
| Error set | `Result<A, Timeout \| ..R>` | Union of nominal error alternatives |
| Requirement row | `A requires { Logger, ..R }` | Union of capability requirements |
| Return signature | `-> B ..R` | Preserve the full computation contract around payload `B` |

Solve an input remainder by matching the known portion and preserving the remainder. For an exact decomposition the remainder excludes the matched entries. In a constructed error or requirement row, repeated entries merge under §5.7.2. A default slot and an explicit identity remain distinct as in §6.1.1. Never infer an arbitrary partition between unknown spreads. Keep symbolic constraints when possible and request an annotation if the public contract or evidence selection remains ambiguous.

#### 5.8.1 Full computation rows

```telos nofmt (not parseable yet)
fn map<A, B, R>(items: List<A>, f: fn(A) -> B requires R) -> List<B> requires R

fn traverse<A, B, R>(items: List<A>, f: fn(A) -> B ..R)
    -> List<B> ..R {
    mut results = []
    for item in items {
        let value = f(item)*
        results = [..results, value]
    }
    results
}
```

For a concrete callback matched against `fn(A) -> B ..R`, use the maximal outer decomposition of §8.3.1. Bind the successful payload to `B` and both projections to `R`. Preserve opaque parameters and symbolic rows. In `fn(A) -> B requires R`, `B` denotes the entire answer and `R` covers only requirements.

`List.map` calls the callback once per item in order and collects whole answers. For a callback returning `Result<User?, Offline>` and requiring `Http`, the result is `List<Result<User?, Offline>>`. The map call requires `Http`. With a pure callback the inferred row is empty. `traverse` propagates the designated completion layers and stops at the first failure or absence, returning `Result<List<User>?, Offline>`. Both combinators perform their loops at the call site. To build a list of delayed calls, write `List.map(ids, fn(id) { fn { lookup(id) } })`.

A full spread preserves the payload to its left as data. Thus `B? ..R` retains the optional payload even if `R` supplies another absence layer. Check forwarding and insertion against this symbolic contract before specialization. An explicit `requires` clause extends the inherited requirements by union. Repeated full spreads such as `-> C ..R1 ..R2` combine already constrained rows. Row order does not determine execution order.

```telos
fn logged<A, R>(work: fn() -> A ..R, message: String)
    -> A ..R requires Logger {
    Logger.Info(message)
    work()*
}
```

#### 5.8.2 Generic propagation

Postfix `*` on an execution checked against a full-row variable evaluates it once. Consume exactly its designated completion projection, preserving the payload. For an ordinary shape this yields the value unchanged. For absence, failure or both, use the transfers of `?`, `!` or `!?` respectively (§7.2). Each transfer keeps its own target. Check the destination for every shape admitted by the row. Requirements flow as usual. The operator cannot handle an ambient capability.

Restrict this form to executions with a symbolic full-row contract. For concrete calls use explicit propagation. A stored value alone does not establish the split between payload and completion. Never rediscover that split from a specialized payload.

**Proposed parsing rule.** Prefer multiplication when a right operand can begin in the same expression. Write `(work()*) - 1` to subtract from the propagated result, since `(work())*-1` multiplies by negative one. Parenthesize ambiguous continuations across line breaks pending the final expression grammar.

### 5.9 Typed operation descriptions

**Core.** An ordinary operation call performs the operation. Selective waiting, mocks and command queues can also need an inspectable description of exactly one pending request. The built-in type `Effect<F, A>` represents such a request, where `F` names a fully applied effect interface or an effect parameter (§5.6.7) and `A` is the operation’s complete answer type. It records the nominal operation and evaluated arguments, with no implementation or continuation attached. It is not an arbitrary deferred computation; use a closure for that.

**Core.** Select a request constructor through its type (§2.3.3). For an operation `Name` of `F` with argument types `P1, …, Pn` and complete answer `A`, the selection `Effect<F>.Name` has type `fn(P1, …, Pn) -> Effect<F, A> requires {}` when the operation has a payload. A nullary selection directly produces an `Effect<F, A>`. Constructing a request never dispatches. The ordinary operation `F.Name` retains its direct-call semantics (§3). An expected result type cannot switch between the two.

The qualifier `Effect<F>` selects from the whole interface. The result retains its answer index until packed (§5.9.3). A qualifier `Effect<F, B>` selects only operations whose full answer is compatible with `B`. Apply the same rules through transparent aliases. Supply all interface type arguments, even if a handler is in scope. Reject instance receivers, unknown operations and holes in a direct request construction. A constructor can be passed as a value without applying it.

```telos
effect Database = Get(key: String) -> String | Count -> Int
type Lookup = Effect<Database, String>

fn prepare(keys: List<String>) -> List<Lookup> requires {} {
    keys |> List.map(Lookup.Get)
}
```

Here `Lookup.Count` is a type error. `Effect<Database>.Count` constructs an indexed request with answer `Int`. `Effect.perform(request)` dispatches using the current evidence for the stored interface. No implicit conversions connect answers, requests and closures.

```telos
effect Directory =
    | Find(id: Int) -> Result<User?, DbError>
    | Count -> Result<Int, DbError>

fn lookup(id: Int) {
    Directory.Find(id)
}

let request = Effect<Directory>.Find(next_id())
let answer = Effect.perform(request)
let answers = List.map(ids, Directory.Find)
```

The first binding evaluates `next_id()` once. Only the second binding dispatches that request. The last line performs one lookup per ID and retains each complete result. A closure can instead recompute the ID on every invocation.

#### 5.9.1 Derivation and matching

1. Expand the interface using §5.6.5. Substitute its type arguments and retain each declaration's nominal identity, argument types, result contract, visibility and control and retention rules. Derive one operation pattern per distinct visible operation after diamond deduplication. Require qualification for ambiguous names.
2. Evaluate supplied arguments once at each application in source order (§3.1). Their evaluation contributes its ordinary effects. Packing already evaluated arguments is pure. Carry all reachable captures, borrows and ownership obligations into the value (§6.4). Reuse requires reusable contents.
3. Resolve the requested interface at execution using §5.6.1. For example, `Effect<Storage>.Read("name")` retains the `Storage` requirement and the original `Reader.Read` identity. It cannot be executed with only a `Reader`. Dispatch through the selected route with the same control and cleanup behavior as a direct call.
4. In pattern position, a payload case `F.Name(patterns)` or a nullary case `F.Name` tests the operation identity and matches stored arguments in declaration order without invoking the operation. A successful match establishes a branch-local equality between the abstract index and the operation's answer. Check the branch under that equality. Reject impossible cases and require coverage of all possible operations. Where inaccessible cases remain possible, require a fallback. Ordinary code cannot forge an index or expose private arguments.

```telos
fn empty_answer<A>(request: Effect<Directory, A>) -> A {
    match request {
        Directory.Find(_) => Ok(None)
        Directory.Count => Ok(0)
    }
}
```

The second branch must return a `Result<Int, DbError>`. The refinement ends at the branch boundary. Neither a runtime string comparison nor an unchecked cast establishes this equality. This restricted form of indexed matching introduces no general indexed union declaration syntax.

**Polymorphic operation labels.** For a packed request with an open interface, see §5.6.3. On `Effect<F>` or `Effect<F, A>` with a known interface, expand a label arm (§2.3.3) over the operations of the expanded interface. Exclude operations incompatible with a fixed answer type. Preserve the ordinary operation pattern's identity and branch-local answer refinement. The label is the operation spelling without its interface qualifier. The payload contains only the evaluated arguments.

```telos
fn operation_name(request: Effect<Storage>) -> String requires {} {
    match request {
        [k] => k
    }
}
```

Inspecting `Effect<Storage>.Write("x", "y")` this way returns `"Write"` without dispatch. In `[k](args) as request`, the same branch binds `args` to `("x", "y")` and `request` to the typed request with answer `Unit`. Calling `Effect.perform(request)` still requires the interface. Matching grants no permission to perform it.

#### 5.9.2 Scope, representation and persistence

**Core.** Initially derive unbound requests. An argument may itself contain a live capability. It retains its original lifetime even when the request's interface is unbound. Inspection grants no execution authority. The host must check permissions when executing, importing or exporting a description.

Immediate request execution may lower directly to the operation. An explicit description can use a tag and argument payload with shared signature metadata. Preserve references for GC while a request is live. Elide construction only when argument evaluation, dispatch, metering and ownership are preserved. No per-call description allocation is required.

Inspectability implies neither equality nor portability. Matching arguments requires equality evidence or an explicit predicate. Persistence requires approved codecs for arguments and outcomes, stable versioned identities, compatible captures and the host's replay policy (§10.1–§10.3). Validate decoded values against the selected signature. Never serialize a live settlement right as an operation. Redact sensitive payloads in diagnostic traces.

**Open.** How should an instance-bound description expose the chosen generative identity and enforce its lifetime? How should a generic interceptor forward a request to an outer implementation while preserving continuation ownership and cleanup? Defer both features and public syntax for generalized algebraic data types and existentials. Keep control over continuation resumption in `impl` clauses and the runtime.


#### 5.9.3 Packed requests

`Effect<F>` holds one `Effect<F, A>` with its complete answer type `A`
hidden. Each value may hide a different type. The interface `F`, including
its generic arguments and included operation identities, stays fixed.

```telos
let requests: List<Effect<Workspace>> = [
    Effect<Workspace>.Read("notes"),
    Effect<Workspace>.Write("hello")
]
```

1. A checked `Effect<F, A>` can flow to `Effect<F>`. Packing evaluates no
   expressions, performs no operation and preserves every lifetime and
   ownership obligation. The representation can stay unchanged. An
   explicitly annotated list binding checks each element against the
   packed item type. Ordinary list inference still expects a common item type.
2. Packing is one-way. A result annotation cannot choose an answer for a
   packed value. Reject direct `Effect.perform` on it and reject conversion
   to another interface or another instance key.
3. In a match on a packed request, a direct operation pattern with an alias,
   such as `Workspace.Read(_) as read`, binds the original request at type
   `Effect<Workspace, String>` if the declared answer is `String`. Use the
   operation signature after generic substitution. The scrutinee keeps its
   packed type. Apply the usual coverage and alternative-binding rules.
4. Consume a packed request by matching on a concrete interface. An arm can
   pass the alias to a function generic in both `F` and `A`, together with
   any evidence specific to `A` such as an encoder of type `fn(A) -> String`.
   A packed value supplies no codec. All arms must agree on the result under
   the usual match rules. No fresh abstract answer type enters the outer scope.
5. Performing the alias requires the original interface under the current
   implementation. Matching an included operation keeps the enclosing
   interface requirement, even when a narrower implementation is in scope.

### 5.10 Generic function types

**Core.** The type `fn<A, ...>(...) -> ...` is a function for every choice of its own type parameters. Whoever calls it chooses them at each call. A parameter of such a type can answer with an `Int` at one call and a `String` at the next. It can be written wherever a type can: a parameter, a result, a field, a `let`, a type argument.

```telos
effect Shape = Name -> String | Sides -> Int

fn both(answer: fn<A>(Effect<Shape, A>) -> A) {
    (answer(Effect<Shape>.Name), answer(Effect<Shape>.Sides))
}

fn square<A>(request: Effect<Shape, A>) -> A {
    match request {
        Shape.Name => "square"
        Shape.Sides => 4
    }
}

fn main() {
    both(square)
}
```

Here `main()` is `("square", 4)`. With `answer: fn(Effect<Shape, A>) -> A` instead, `A` would be one type for the whole of `both`, and the second call would be rejected.

1. These types are written and never inferred. A parameter without an annotation has one type, so `fn twice(f) { (f(1), f("x")) }` is rejected.
2. The type parameters are in scope inside the function type only. Each needs a name that no type parameter around it has. Two such types are the same when they differ only in these names.
3. The name of a function, a closure and a member fit such a type when they work for every choice. Check them with the parameters rigid. A closure is rejected when something outside it would have to know the choice, as when it assigns a parameter to an outer cell. Matching a request refines its answer as in §5.9.1, so a value from outside can be the answer of one operation.
4. The result of any other expression doesn't become generic. A call may have made a cell or another value that its types share. It fits only if its type is generic already.
5. Such a value is used at any type that its parameters allow, without an annotation at the use. An immutable `let` keeps its type. A mutable one has a generic function type only if it says so.
6. The callable's requirements (§5.8) are one row for every choice. Reject a requirement that depends on the type's own parameters, such as `fn<A>(A) -> String requires Show<A>`. **Open.** Passing evidence at each call could allow it.
7. A host can't pass or receive one, like any function. It adds no work at run time, and a compiled program has no trace of it.

<!-- spec-nav:start -->
[Index](README.md) · Previous: [5. Effect declarations and requirements (5.1–5.5)](05a-effect-declarations.md) · Next: [6. Parameterized handlers (6, 6.1)](06a-parameterized-handlers.md)
<!-- spec-nav:end -->
