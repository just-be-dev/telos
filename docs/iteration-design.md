# User-defined iteration: design exploration

Status: **exploration, nothing here is implemented or specified.** No spec
text, checker, runtime or example was changed. Base: `ad2c0dc` (indexed
lists and the `List<List<Piece?>>` checkers board are implemented and
verified there, and are treated as existing features below).

The question: can `for item in source { ... }` work for user-defined types
by delegating item production to a generic effect with canonical
implementations (§5.6), instead of adding traits or hardcoding more
iterable types?

Conventions in this document:

- A `telos` code block is accepted by the checker at `ad2c0dc` and, where a
  result is quoted, was run with `telos run`.
- A `text` code block is proposed syntax or draft spec wording. Each one says
  which new feature it needs (N1–N7, listed in [B](#b-existing-capabilities-and-gaps)).
- "Verified" means I ran it at `ad2c0dc`. Experiments are listed in the
  [appendix](#appendix-experiments).

## A. Executive summary

**Recommendation.** Keep `for` as language-owned control flow and define
where its items come from by one standard generic effect with explicit
traversal state:

```telos
// N1 (determined parameters) + N2 (for over Iterate)
pub effect Iterate<Source -> Item, State> =
    | Start(source: Source) -> State
    | Next(source: Source, state: State) -> (Item, State)?
```

`Source -> Item, State` is the one new type-system feature: the arguments
left of the arrow select the implementation, and the selected implementation
fixes the ones to the right. Everything else (canonical implementations,
ownership, coherence, conditional implementations, prerequisite rows, scoped
`given`, evidence passing to generic functions) is §5.6 as it stands.
Built-in lists keep their current runtime path as an intrinsic lowering of
the standard implementation.

**Strongest argument for.** The protocol is what the runtime already does.
`LoopPhase::Iter { list, next }` in `machine.rs` is `(source, state)` with
`State = u32`. Generalizing it adds no producer frames, no continuation
capture, no iterator object and no cleanup obligation to a loop. `break` and
`return` stay trivial because the loop simply stops asking. Selection reuses
the five-step order of §5.6.1 unchanged, and that order already gives the
locality the brief asks for: an enclosing `given` in an undeclared caller
cannot change a traversal (verified).

**Strongest argument against.** It does not work with the language as it is.
With three ordinary type parameters, a `Start` request can never be resolved
in non-generic code, conflicting defaults are accepted, the loop variable's
type depends on how the body uses it, and `Start` and `Next` can resolve to
different implementations (all four verified). So the design depends on a new
general mechanism, and a pull protocol makes recursive producers (trees) and
resource-backed streams more awkward to write than a `Yield` effect, which
already works today.

**Does the central hypothesis hold?** Partly. The three questions separately:

| Question                                                                                                                | Answer                                                                                                                                                                                                                                                                                                                                                             |
| ----------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1. Can user-defined iteration be expressed naturally through generic effects and canonical implementations?             | **Yes for selection, no for typing.** Ownership, coherence, conditional implementations, prerequisite rows and scoped substitution all fit without change. The element and state types do not: nothing in §5.6 lets `Source` determine them.                                                                                                                       |
| 2. Does iteration reveal a missing general-purpose mechanism (determined type parameters, hidden implementation state)? | **Yes for determined parameters, no for hidden state.** Determined parameters are needed by every design below except closed built-ins, including the yield and callback designs. Hidden state needs no existential types: a determined parameter that requirements may omit is enough.                                                                            |
| 3. Can algebraic effects provide generator-like traversal without a generator feature?                                  | **Yes for push, no for pull.** A producer that requests `Yield.Emit` and a handler that runs the body work today, including early exit, cleanup and effectful bodies (verified). A generator cannot become a value that is stepped from outside, because a continuation cannot leave its clause (§7, verified). So effects give internal iteration only: no `zip`. |

**Now versus later.**

| Now                                                                                                                     | Deferred                                                                               |
| ----------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| Determined parameters on generic effects (N1)                                                                           | Effectful lazy adapters (needs row variables as prerequisites, N6)                     |
| `for` over `Iterate`, intrinsic for `List` (N2)                                                                         | `for` over push producers (Go-style range-over-function)                               |
| Iterating inclusive ranges `a..b` (N3, separate work) and `String.scalars` (N4)                                         | A `Finish` operation or any loop-owned cleanup                                         |
| Generic consumers: `count`, `any`, `all`, `find`, `fold`, `collect`                                                     | Fallible-traversal protocol (`TryIterate`), `Map`/`Set`, known-length or random-access |
| Pure views and adapters: `enumerate`, `zip`, `take`, `reversed` over ranges and lists                                   | Associated types as a named feature                                                    |
| Three checker fixes that this work exposed and that are independent of iteration ([G, phase 0](#g-implementation-plan)) |                                                                                        |

## B. Existing capabilities and gaps

### How `for` works today

Checked against `ad2c0dc`, whose Rust implementation the paths name (it is gone, last at `3b878ff`). `for` is provisional under audit decision P6
("`for x in` over `List` only", `docs/implementation.md`).

| Stage       | Where                                                                                     | What happens                                                                                                                                                                                              |
| ----------- | ----------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Syntax      | `telos-syntax/src/parser.rs:2136` (`control`), `ast.rs` `LoopKind::For { binder, items }` | `for NAME in EXPR BLOCK`. The binder is one identifier or `_`, not a pattern.                                                                                                                             |
| Types       | `telos-check/src/checker/expr.rs:367` (`loop_`)                                           | Checks `items`, creates a fresh `item`, requires `items : List<item>` (`"for: expected List<'a>, found String"`), binds the name immutably. `for` and `while` have type `()`; only `loop` breaks a value. |
| Captures    | `telos-check/src/capture/walk.rs:1056`                                                    | The item is an opaque value "via an item" of the list. The body is walked twice so a use in one iteration conflicts with the next.                                                                        |
| Elaboration | `telos-check/src/lift.rs:603`, `telos-runtime/src/fallible.rs:300`                        | Scope and fallibility bookkeeping; no rewriting of the loop.                                                                                                                                              |
| Lowering    | `telos-runtime/src/lower.rs:538`                                                          | `LoopNode::For { binder, items }`.                                                                                                                                                                        |
| Execution   | `telos-runtime/src/machine.rs:652`, `:697` (`iterate`), `:1194`                           | Pushes `Frame::Loop` in phase `Items`, evaluates the list once, then phase `Iter { list, next }`: take item `next`, bind it in a fresh scope, run the body, repeat. A non-list is a defect.               |
| Transfers   | `machine.rs` `transfer`                                                                   | `break` gives `()` at the nearest `Frame::Loop` in its body; `continue` resumes that frame; `return`, `exit` and propagation unwind through it.                                                           |
| GC          | `machine.rs:1605`                                                                         | A suspended loop frame keeps the list and the index alive.                                                                                                                                                |

So the runtime already runs a `(source, state)` pull loop with the state
held in the loop frame. Suspension inside a body works today because the
frame is ordinary machine state.

### Capability table

| Capability                                                                      | Status                                                                                                                  | Reference                                   |
| ------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- | ------------------------------------------- |
| `for x in list`, `break`, `continue`, `return` from a body                      | Implemented (provisional P6)                                                                                            | §2.2; files above                           |
| `List<T>` literals, `List.each`, `List.map`, `List.filled`, `List.get`, `xs[i]` | Implemented                                                                                                             | §5.3.1; `builtins.rs:68`                    |
| Generic effects, canonical `impl`, conditional `impl ... requires`              | Implemented                                                                                                             | §5.6; `checker/canonical.rs`                |
| Resolution order (receiver, `given`, declared, canonical, residual)             | Implemented                                                                                                             | §5.6.1; `canonical.rs:694` (`resolve_site`) |
| Overlap rejection, structural decrease                                          | Implemented                                                                                                             | §5.6.3; `canonical.rs:201`, `:264`          |
| Prerequisite rows flow into the caller's row                                    | Implemented (verified: `pure_claim requires FileSystem outside its declared requirements`)                              | §5.6.2                                      |
| Canonical choice inside a body is fixed against outer `given`                   | Implemented (verified)                                                                                                  | §5.6.1                                      |
| A canonical implementation has no state and no resumption                       | **Specified, not enforced** (verified: `mut` and `, k` are accepted)                                                    | §5.6.2                                      |
| Ownership of canonical implementations, modules, `pub`, `opaque`                | **Specified, not implemented** (no `import` in the parser)                                                              | §5.6.3, §11.5                               |
| Push producers with `Yield<T>` and a handler; early exit; `bracket` cleanup     | Works today (verified)                                                                                                  | §6, §7, P4                                  |
| Continuations cannot leave their clause                                         | Implemented (verified `error[affine]`)                                                                                  | §7                                          |
| Row-polymorphic callbacks (`fn(T) -> Unit requires R`)                          | Implemented (verified)                                                                                                  | §5.7, §5.8                                  |
| Operation-level requirements, open operation rows                               | Deferred by the spec                                                                                                    | §13 decision 16                             |
| Collection traversal rules, further collection functions                        | Open in the spec                                                                                                        | §13 decisions 8 and 20; §2.4 "Collections"  |
| **N1** Determined parameters on generic effects                                 | **Newly required**                                                                                                      | new §5.6.6                                  |
| **N2** `for` over `Iterate` evidence                                            | **Newly required**                                                                                                      | §2.2                                        |
| **N3** Inclusive `Int` ranges `a..b`                                            | Decided by the user; implementation underway separately, not in `ad2c0dc`, where `..` is only the spread and rest token | `lexer.rs` `DotDot`                         |
| **N4** Library: `Range`, `String.scalars`, consumers, adapters                  | Newly required (library)                                                                                                | §11                                         |
| **N5** Modules, ownership and `opaque` for traversal state types                | Specified (§11.5), implementation pending                                                                               | —                                           |
| **N6** Row variables as canonical prerequisites                                 | Proposed but unresolved; needed only for effectful lazy adapters                                                        | §5.6.2, §5.8                                |
| **N7** Irrefutable patterns as `for` binders (`for (i, x) in ...`)              | Newly required (small)                                                                                                  | §2.3                                        |

### What breaks with `Iterate<Source, State, Item>` as written

All verified with ordinary three-parameter generic effects. Sources are in
the appendix.

1. **`Start` can never be resolved in non-generic code.** `Start(source) -> State`
   does not mention `Item`, so the request is `Iterate<Countdown, 's, 'i>` with
   `'i` unconstrained. Matching is one-way (`canonical.rs:1084`: only the
   head's variables bind), so `impl Iterate<Countdown, Int, Int>` does not
   match. The requirement silently stays in the row; `telos check` says
   `verified`; `telos run` fails with
   `error[host-call]: main requires Iterate, which the host does not provide`.
   Annotating every local does not help, because no annotation can mention
   `Item` at the `Start` site.
2. **The loop variable's type depends on its uses.** With only `Next`, the
   request resolves if the body happens to use the item as an `Int`
   (`total * 10 + item`) and stays unresolved if it only counts
   (`Some((_, next)) => total + 1`). This is exactly what the brief says must
   not happen.
3. **Conflicting defaults are accepted.** `impl Iterate<Countdown, Int, Int>`
   and `impl Iterate<Countdown, Int, String>` coexist: the heads do not
   overlap as full requests.
4. **`Start` and `Next` are separate sites.** `Iterate.Start(source) given upward`
   followed by a bare `Iterate.Next(source, state)` type-checks and runs
   `Start` from one implementation and `Next` from another (result `1`
   instead of `321` or `123`). Nothing in §5.6.4 applies, because nothing is
   retained.
5. **Generic consumers cannot be called.**
   `fn count<S, St, I>(source: S) -> Int requires Iterate<S, St, I>` checks,
   but `count(Countdown(5))` leaves `St` and `I` unsolved at the call and
   becomes a host requirement.
6. **Cost.** A resolved `Iterate.Next` through a canonical implementation
   costs about 4.5 times a built-in `for` step ([measurements](#d11-performance)).

Items 1, 2, 3 and 5 have one cause: nothing says that `Source` determines
`State` and `Item`. The same failure appears in the yield design
(`Traverse<Source, Item>` with `Each(source: Source) -> Unit` is unresolvable
for the same reason, verified), so this is not specific to the pull protocol.

Two properties the brief worried about already hold:

- **Scoped substitution is always visible.** A `given` changes a traversal
  only in the same function body (step 2) or through a requirement the
  function declares (step 3). `run(Countdown(3)) given Evens` does not affect
  a `run` that resolved its traversal canonically. Verified: both calls
  return the canonical order.
- **Effects of a traversal are tracked.** `impl Iterate<Directory, ...> requires FileSystem`
  puts `FileSystem` in the row of every function that iterates a `Directory`
  and a `requires {}` caller is rejected. Verified.

## C. Competing designs

Two independent choices are mixed in the list the brief gives: how the
implementation for a source type is **found** (1–4), and what the **protocol**
between loop and source is (5–10).

### Finding the implementation

**1. Closed built-in iteration.** The checker knows `List`, `Range`, `String`.
Cheapest and fastest; fixes most of checkers on its own (ranges and string
scalars remove every workaround except `DarkSquares`). It cannot express
`Countdown`, views, or generic consumers, and each new collection is a
compiler change.

**2. A dedicated trait or interface system.** Rust's `IntoIterator`/`Iterator`
and Swift's `Sequence`/`IteratorProtocol` are this. It solves typing with
associated types. For Telos it would be a second mechanism next to generic
effects with the same job (type-directed selection, coherence, conditional
instances), which §5.6 already does, and it would need its own answers for
effects, scoped substitution and separate compilation. Rejected: it violates
"a small number of orthogonal concepts" without adding anything determined
parameters do not.

**3. Generic effects with ordinary selection.** The brief's starting point.
Fails as shown above.

**4. Generic effects with a restricted selection key.** Ordinary §5.6 plus
determined parameters: only the key arguments select, the rest are outputs.
This is the smallest change that repairs items 1, 2, 3 and 5. Recommended.

### The protocol

**5. Explicit traversal state** (`Start`/`Next`, state is a value). No
allocation beyond the step result, no identity, no lifetime. Suspension,
cancellation and replay need nothing new because the state is in the loop
frame. Supports `zip` and every adapter. Costs: recursive structures need an
explicit stack as state; no place for cleanup; the state type must be hidden
somehow.

**6. Iterator objects** (`Next` on a mutable object). Telos has no mutable
objects. Confined mutable cells cannot escape (§5.2), so a pure traversal cannot expose mutable cursors through implicit state. Rejected.

**7. Pure sequences** (`type Seq<T> = Seq(fn() -> (T, Seq<T>)?)`, OCaml's
`Seq`). Expressible today (verified). State is hidden in the closure, values
are reusable, adapters are ordinary functions. Costs: a closure, a tuple and
an option per element (about 4.4 times a built-in step, 8.8 with one `map`),
and the element type still has to be found from the source, so it needs N1
anyway for `for x in board`. Good as a library type later; not the loop
protocol.

**8. Scoped callbacks** (`List.each(xs, f)`). Exist today. The body is a
closure, so `break`, `continue` and `return` do not mean what they mean in a
loop (§4: "only the explicit callback establishes a fresh return target").
Keep as library functions.

**9. Yield-based traversal.** The producer requests `Yield.Emit(v)`; the loop
body is the handler clause; `break` is "do not resume". Works today, and a
canonical `impl Traverse<Tree> requires Yield<Int>` routes its `Yield`
prerequisite to the `given` in the consumer's body by the existing rule
(verified). Producers are pleasant to write, state is hidden in the
producer's frames, and `bracket` releases on abandonment (verified:
`open`, `close`, then the answer). Costs: the producer's frames are live
during every body, so `break` unwinds foreign code; two traversals cannot be
interleaved, so no `zip`; and it needs N1 too.

**10. A fresh installation per traversal.** `Countdown(n)` is an installer for
`Iterator<Int>` with `mut current` inside; the loop installs it `as it` and
asks `it.Next`. Works today, including two independent positions over the
same source (verified, with `as a` / `as b`). State is hidden by an existing
mechanism and resource-backed handlers (§6.2) give cleanup. Costs: the source
type must map to an installer, which needs first-class installer types
(§6.1.8, decision 17 still open) and N1; every source needs two
declarations; adapters are installers that install installers.

### Tradeoff matrix

`++` strong, `+` good, `0` neutral or mixed, `-` weak, `--` blocking.
Columns: consumer simplicity, implementer simplicity, type inference, generic
algorithms, composability, control flow, effect safety, lifetime safety,
resource management, runtime cost, implementation complexity, fit with Telos.

| Design                                 | Cons. | Impl. | Infer. | Generic | Compose | Control | Effects | Lifetime | Resource | Cost | Complexity | Fit |
| -------------------------------------- | ----- | ----- | ------ | ------- | ------- | ------- | ------- | -------- | -------- | ---- | ---------- | --- |
| 1. Closed built-in                     | ++    | --    | ++     | --      | --      | ++      | ++      | ++       | 0        | ++   | ++         | 0   |
| 2. Trait system                        | ++    | +     | ++     | ++      | ++      | ++      | 0       | +        | 0        | +    | --         | --  |
| 3. Generic effects, ordinary selection | --    | +     | --     | --      | -       | +       | +       | +        | 0        | -    | ++         | +   |
| 4. Generic effects, determined params  | ++    | +     | ++     | ++      | ++      | ++      | ++      | ++       | 0        | +    | 0          | ++  |
| 5. Explicit state (with 4)             | ++    | 0     | ++     | ++      | ++      | ++      | ++      | ++       | -        | +    | +          | ++  |
| 6. Iterator objects                    | +     | +     | +      | +       | +       | +       | --      | -        | 0        | 0    | -          | --  |
| 7. Pure sequences                      | +     | +     | +      | ++      | ++      | ++      | +       | +        | --       | -    | +          | +   |
| 8. Scoped callbacks                    | 0     | ++    | ++     | +       | 0       | --      | +       | ++       | ++       | +    | ++         | +   |
| 9. Yield                               | ++    | ++    | +      | +       | -       | 0       | +       | +        | ++       | 0    | 0          | ++  |
| 10. Installation per traversal         | ++    | -     | +      | +       | -       | ++      | +       | ++       | ++       | 0    | -          | +   |

The real choice is between 5 and 9. A pull source can always be pushed
(loop and `Emit`), but a push producer can never be pulled in Telos. So pull
is the protocol that loses nothing for consumers, and push stays available
as an ordinary library effect for the producers that want it.

### Comparable languages

Every row was checked against the linked primary source (fetched for this
revision); the middle column paraphrases the cited section. The last column
is my interpretation, not something the source says. Two pages could not be
fetched because they are rendered by JavaScript (Apple's `Sequence` page and
`fs2.io`); for those I read the same text in the project's own repository,
linked instead.

| Language            | Mechanism, with source                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | Relevance to Telos                                                                                                                                                                                                                                  |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Rust                | [`IntoIterator`](https://doc.rust-lang.org/std/iter/trait.IntoIterator.html) declares `type Item`, `type IntoIter: Iterator<Item = Self::Item>` and `fn into_iter(self)`; [`Iterator`](https://doc.rust-lang.org/std/iter/trait.Iterator.html) requires `fn next(&mut self) -> Option<Self::Item>`. The Reference, [Loop expressions, "Iterator loops"](https://doc.rust-lang.org/reference/expressions/loop-expr.html#iterator-loops), gives the expansion: `IntoIterator::into_iter(iter_expr)` once, then `Iterator::next(&mut iter)` in a `loop` until `None`.                                                                                                                                                                                                                                                                                                                                  | `Start`/`Next` is the same split, with the mutable iterator replaced by a state value passed back in. The two associated types are what determined parameters replace.                                                                              |
| Swift               | `Sequence` requires `makeIterator()`; `IteratorProtocol` requires `next()` returning an optional element. The ["Repeated Access" section of the `Sequence` documentation](https://github.com/swiftlang/swift/blob/main/stdlib/public/core/Sequence.swift) says the protocol "makes no requirement on conforming types regarding whether they will be destructively consumed by iteration", and that conformance to `Collection` establishes nondestructive iteration. (Rendered at [developer.apple.com](https://developer.apple.com/documentation/swift/sequence).)                                                                                                                                                                                                                                                                                                                                | Same split. Swift expresses "reusable" as a second protocol; this design leaves it to the traversal's row (see [Iterable values](#iterable-values-traversals-consumable-sources)).                                                                  |
| Haskell (GHC)       | [Functional dependencies, §6.8.7](https://downloads.haskell.org/ghc/latest/docs/users_guide/exts/functional_dependencies.html): `class D a b \| a -> b` means "the `a` parameter uniquely determines the `b` parameter"; implemented "as described by Mark Jones in [Jones2000]"; `instance D Bool Int` and `instance D Bool Char` cannot coexist. The Coverage Condition is in [§6.8.8, instance termination rules](https://downloads.haskell.org/ghc/latest/docs/users_guide/exts/instances.html#instance-termination-rules). [Associated type families, §6.4.10.4](https://downloads.haskell.org/ghc/latest/docs/users_guide/exts/type_families.html#associated-data-and-type-families): `class Collects ce where type Elem ce`. [`Foldable`](https://hackage.haskell.org/package/base/docs/Data-Foldable.html): "data structures that can be reduced to a summary value one element at a time". | N1 is a functional dependency restricted to one shape, "keys determine the rest". D.3 rule 3 is GHC's Coverage Condition plus an allowance for prerequisites. Example 19 is the `D Bool` conflict. `Foldable` is internal iteration, like design 9. |
| OCaml               | [`Seq`](https://ocaml.org/manual/5.2/api/Seq.html): `type 'a t = unit -> 'a node`, `node = Nil \| Cons of 'a * 'a t`; the page notes the type does not reveal whether a sequence is persistent or ephemeral. [Effect handlers, "Control inversion"](https://ocaml.org/manual/5.2/effects.html): `invert : iter:(('a -> unit) -> unit) -> 'a Seq.t`, whose handler answers `Seq.Cons (v, continue k)`. Same chapter, "Linear continuations": a continuation must be resumed "exactly once"; a second resume raises `Continuation_already_resumed`.                                                                                                                                                                                                                                                                                                                                                   | `Seq` is design 7. `invert` puts the continuation inside the returned sequence, which is exactly what §7 rejects (experiment y-escape). OCaml continuations are also one-shot; the difference is that they may outlive the handler clause.          |
| Koka                | [The Koka book, "Effect handlers"](https://koka-lang.github.io/koka/doc/book.html#why-handlers): `effect yield { ctl yield(i : int) : bool }`; `traverse` continues only `if yield(x)`; the handler answers `resume(i<=2)`. The book's `finally` section describes an operation that "does not resume" as exception-like, with finalizers run.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Design 9. In the book's example the consumer stops by resuming with `false` and the producer cooperates; the Telos experiment (10b) stops by not resuming at all, which Koka also allows.                                                           |
| Go                  | [Spec, "For statements with range clause"](https://go.dev/ref/spec#For_range): a range expression may be a function `func(yield func(V) bool)` (Go 1.23). [Blog, "Range Over Function Types"](https://go.dev/blog/range-functions): the iterator calls `yield` per value; "if the yield function returns false, no more values are needed"; pull iterators "are not supported directly by the for/range statement". [`iter.Pull`](https://pkg.go.dev/iter#Pull) converts a push-style sequence into `next` and `stop` functions, and callers that stop early "must call stop". The blog's `EqSeq` uses two `iter.Pull` calls to walk two sequences in parallel.                                                                                                                                                                                                                                     | Design 9 as loop syntax. Parallel traversal needed push-to-pull conversion with an explicit `stop`; Telos cannot write that conversion, which is why open decision 5 keeps pull as the loop protocol.                                               |
| C#                  | [Language reference, "The `foreach` statement"](https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/statements/iteration-statements#the-foreach-statement): any type with a public parameterless `GetEnumerator` (which "can be an extension method") whose result has `Current` and `bool MoveNext()`. The [specification, §13.9.5, `foreach` expansion](https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/language-specification/statements#1395-the-foreach-statement) wraps the loop in `try { ... } finally { ... // Dispose e }`.                                                                                                                                                                                                                                                                                                                             | Selection by member shape rather than by declared, coherent evidence; not compatible with §5.6.3. The `finally` is loop-owned cleanup, which open decision 8 declines.                                                                              |
| Kotlin              | [Conditions and loops, "Iterators"](https://kotlinlang.org/docs/control-flow.html#iterators): `for` works with anything providing "a member or extension function called `iterator()`" whose result has `next()` and `hasNext()`; "ranges and arrays are compiled into index-based loops".                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | `hasNext` plus `next` is two questions per element; `(Item, State)?` is one. Compiling ranges to index loops is the intrinsic lowering of D.9.                                                                                                      |
| Python              | [PEP 234](https://peps.python.org/pep-0234/): `__iter__()` returns an iterator; `next()` returns a value or raises `StopIteration`; "any other exception should be considered to signify an error and should be propagated normally".                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | End and failure are kept apart, as with `None` against a `Result` item (example 23).                                                                                                                                                                |
| JavaScript          | [MDN, "Iteration protocols"](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Iteration_protocols): `next()` returns an `IteratorResult`; optional `return(value)` tells the iterator "the caller is done" so it "can perform any necessary cleanup"; it is called when a `break` or `return` leaves a `for...of` before `done`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | `return()` is the `Finish` operation of open decision 8.                                                                                                                                                                                            |
| Scala 3             | [Given instances](https://docs.scala-lang.org/scala3/reference/contextual/givens.html) (named, anonymous and conditional, e.g. `given [T: Ord] => Ord[List[T]]`); [using clauses](https://docs.scala-lang.org/scala3/reference/contextual/using-clauses.html) declare context parameters that are passed on as inferred arguments; [Changes in implicit resolution, rule 2](https://docs.scala-lang.org/scala3/reference/changed-features/implicit-resolution.html): "nesting is now taken into account", so the more deeply nested candidate wins.                                                                                                                                                                                                                                                                                                                                                 | The closest relative of §5.6: one lookup over local and global evidence, inner before outer, and a function receives evidence only through a declared `using` parameter, as in steps 2 and 3 of §5.6.1.                                             |
| Streaming libraries | [FS2 guide, "Building streams"](https://github.com/typelevel/fs2/blob/main/site/guide.md): "A `Stream[F,O]` represents a discrete stream of `O` values which may request evaluation of `F` effects". Haskell [`streaming`, §2](https://hackage.haskell.org/package/streaming): the "effectful list or sequence" is `Stream (Of a) m r`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Both put the effect in the stream's type. That is approach 2 of the [laziness](#laziness-and-effect-lifetimes) section, and what N6 would be needed for.                                                                                            |

Corrections made in this revision, after reading the sources:

- **Scala.** An earlier draft said Scala lets local givens "shadow silently
  across calls". That was wrong: a given reaches a callee only through its
  `using` clause. The row now says the two systems agree on this.
- **Koka.** The book's yield example stops by resuming with `false`, not by
  declining to resume. Both are possible in Koka; the row now says which one
  the book shows.
- **Haskell.** The Coverage Condition is stated in §6.8.8 (instances), not on
  the functional-dependencies page.
- **Go.** The `iter` documentation does not describe `Pull` in terms of
  coroutines; that word is removed.
- **C#.** Added that the specified expansion disposes the enumerator in a
  `finally`.
- **Kotlin.** Dropped the claim about the `operator` modifier, which the
  cited page does not state.

## D. Recommended design

### D.1 Surface syntax

`for` keeps its form. The binder may be an irrefutable pattern (N7):

```text
for_expr = "for" pattern "in" expression block
```

Range expressions (N3) use the notation the user has since chosen: `a..b`
is the inclusive `Int` range from `a` to `b`, in expressions, `for` loops and
patterns. It is being implemented separately and is **not** in the `ad2c0dc`
baseline, where `..` is only the spread and rest token. This document takes
the notation as given and adds only what iteration needs: a range expression
is a value of the library type `Range`. Two further points are settled for
that separate work and used here: a range whose first bound exceeds its
last, such as `8..1`, is **empty** (a range never counts down by itself; a
descending traversal is `reversed(1..8)`), and there is no exclusive form,
so the indices of a list are `0..List.length(xs) - 1`, which is the empty
`0..-1` for an empty list. Precedence and the pattern form belong to that
work.

### D.2 The traversal interface

```telos
// std/iterate (N1)
pub effect Iterate<Source -> Item, State> =
    | Start(source: Source) -> State
    | Next(source: Source, state: State) -> (Item, State)?
```

- `Start` computes the initial position. It must not produce the first item.
- `Next` answers `None` when the traversal is over, otherwise the item and
  the next position. `Next` receives the source each time, so a list's state
  can be an index and a range's state can be an `Int`.
- `Item` comes before `State` so that the parameter consumers name is the
  one they can reach by omitting the last (D.4).
- There is no `Finish`, no length, no reverse. Those are separate effects if
  they are ever needed (D.11).

`(Item, State)?` keeps "an item that is `None`" apart from "no more items":
for `List<Int?>` the answers are `Some((None, 2))` and `None`. Type-directed
completion (§8.3.2) wraps a clause tail `(x, i + 1)` in `Some` and never
flattens, because the payload is a tuple. Verified with the three-parameter
stand-in: `[Some(1), None, Some(2)]` visits three items.

### D.3 Determined parameters

A general extension of §5.6, not an iteration rule. For
`effect E<K1, ..., Kn -> D1, ..., Dm>`:

1. **Selection key.** Every rule of §5.6.1–§5.6.3 that compares type
   arguments compares the key arguments only: matching a `given`, matching a
   declared requirement, matching a canonical head, overlap, ownership
   ("the outer nominal type of its target" is the outer type of the first
   key) and structural decrease.
2. **Improvement.** After evidence is selected by key, unify the request's
   determined arguments with the evidence's. A mismatch is a type error at
   the request, not a failed match: no other candidate is tried.
3. **Coverage.** In an implementation head, every type variable in a
   determined position must occur in a key position, or be a determined
   argument of a prerequisite whose own keys are covered. So
   `impl<T> Iterate<List<T>, T, Int>` is accepted,
   `impl<T> Iterate<Countdown, T, Int>` is rejected, and
   `impl<S, T, St> Iterate<Reversed<S>, T, St> requires Reverse<S, T, St>` is
   accepted.
4. **Consistency.** Two requirements of one declaration with equal keys are
   the same requirement; their determined arguments are unified. Two entries
   of one provision with equal keys are rejected as today (§3.4.4).
5. **Omission.** In a `requires` clause, a prerequisite list or a callable
   type, trailing determined arguments may be omitted. Each omitted argument
   is a fresh type fixed by the evidence: rigid inside a declaration that
   declares the requirement, inferred at a call. An implementation head
   writes all of them.
6. **No new solving.** Improvement happens once, after selection. It never
   makes a key more specific in order to find a match, so §5.6.3's "cannot
   choose a type for the caller merely to obtain a match" is unchanged for
   keys.

The dependency holds per evidence value, not globally: a scoped
`given PiecesOf` for key `Board` may fix `Item = Piece` where the canonical
implementation fixes `Item = Square`. That is sound because the evidence in
force at each site is statically known (D.6). Global uniqueness holds among
canonical implementations, by rule 1.

Why not associated types? They are the same information with names
(`type Item = Square` inside the `impl`) plus projection syntax in types
(`Iterate<S>.Item`). Projections need type-level normalization in the
checker, which positional determined parameters avoid: a determined argument
is an ordinary type variable that gets unified. Telos effects already take
positional type arguments, so this adds one token. Other effects that want
it: an index effect (`Index<Collection -> Key, Value>`), parsing
(`Parse<Format -> Value>`), and the brief's `Module<T>` style contracts.

Why this hides state without existentials: a consumer writes
`requires Iterate<S>` or `requires Iterate<S, T>` and never names `State`.
Inside the consumer the state is a rigid type it can only pass back to
`Next`. An implementer who wants the representation private exports
`pub opaque type DarkCursor` (§11.5) and uses it as `State`.

### D.4 Type inference

For `for p in e { body }`:

1. Check `e`, giving `S`. Create fresh `I` and `St`.
2. Record one site `Iterate<S, I, St>` at the `for` keyword, in the
   environment outside the body.
3. If the site can be decided now (D.6), decide it and improve `I` and `St`
   immediately. A canonical head that matches the key one-way now stays the
   only match however `S` is refined later, because heads do not overlap; a
   `given` or declared requirement is in the static environment. Otherwise
   decide at the end of the declaration group, as every site is today.
4. Check `p` against `I` (it must be irrefutable) and check `body`.
5. At the end of the group, an undecided site whose key is still a type
   variable of an inferred function is exported as a requirement of that
   function, like any unresolved generic requirement (§5.6.3). An undecided
   site whose key is a known type with no implementation is an error. A key
   that is an unsolved variable of a non-generic declaration is an error.

Consequences:

- The loop variable's type never depends on its uses. Uses can only fail to
  match it.
- A generic body is checked once: with `requires Iterate<S, T>` the key `S`
  is rigid and step 3 of §5.6.1 applies.
- `fn walk(xs) { for x in xs { ... } }` currently infers
  `fn(List<'a>) -> ()`. Under rule 5 it infers
  `fn<S, T>(S) -> () requires Iterate<S, T>`, and a call with a list resolves
  the list implementation at the call. This is [open decision 2](#i-open-decisions).

### D.5 Ownership and coherence

Nothing new beyond §5.6.3, applied to keys:

- `std/iterate` owns `Iterate`, so it may implement it for `List<T>`,
  `Range`, tuples or any type.
- Another module may write `impl Iterate<X, ...>` only if it owns the outer
  nominal type of `X`. `type Board = { rows: List<List<Piece?>> }` is a
  transparent alias for a record and owns nothing;
  `type Board = Board(List<List<Piece?>>)` does.
- Two canonical implementations with unifiable keys are rejected, whatever
  their `Item` and `State`.
- Named implementations are unrestricted and never selected automatically.
- Adding a canonical implementation for a type that had none cannot change a
  loop that compiled, because that loop had to resolve somewhere else
  (a `given`, a declared requirement) or was an error.

Nominal wrappers are therefore required for user types that are structural
aliases. For views they are what one wants anyway (`OccupiedSquares(board)`).
For "my record should be iterable" they are a cost; the alternative, open
ownership for structural types, is deferred by decision 15.

Ownership cannot be tested yet: `ad2c0dc` has no modules, so a single-file
program owns every effect it declares and may implement it for `List<T>`
(verified).

### D.6 Implementation resolution

A `for` loop is one resolution site, decided by §5.6.1 without change:

| Order | Source                                         | Effect on the loop                                                                   |
| ----- | ---------------------------------------------- | ------------------------------------------------------------------------------------ |
| 1     | Explicit receiver                              | Not applicable: `for` has no receiver syntax. `it.Next(...)` can be written by hand. |
| 2     | Matching `given` around the loop, in this body | Used. `{ for x in xs { ... } } given Backwards` traverses backwards.                 |
| 3     | Declared requirement of this function          | Used: the caller's choice.                                                           |
| 4     | Unique canonical implementation                | Used; prerequisites resolved in the same environment.                                |
| 5     | Residual                                       | Exported from an inferred function, or rejected.                                     |

**The evidence is fixed for the whole loop.** `Start` and every `Next` use
the evidence selected for the site, bound when the loop is entered. A `given`
inside the body is not around the site and has no effect on it. This closes
verified problem 4 for loops. Hand-written `Iterate.Start`/`Iterate.Next`
calls remain separate sites; a traversal whose state would be misread by
another implementation should use its own state type so the mix does not
type-check.

Should scoped substitution apply to iteration at all? I considered the five
options in the brief:

1. **Ordinary resolution** (recommended). The worry is action at a distance.
   §5.6.1 already prevents it: step 2 is the same body, step 3 is in the
   signature, and "no lookup inspects undeclared dependencies of callers".
2. **Canonical only.** Makes `for` a second resolution mode and breaks
   `requires Iterate<S>` forwarding for generic code.
3. **Ordinary, but frozen for built-in types.** A special case whose only
   effect is to forbid `{ for x in [1, 2] { ... } } given Backwards`, which
   is visible in the same body. It does matter for lowering (D.9): the
   intrinsic applies only when step 4 chose the standard implementation,
   which the checker knows.
4. **A restricted class of effects.** Not needed for canonical
   implementations, which §5.6.2 already restricts to plain functions with
   no state and no resumption. A _named_ implementation installed with
   `given` is a full handler: its `Next` clause may keep state, suspend, or
   decline to resume, which makes the `given` body answer early. That power
   is the ordinary meaning of `given` and is visible where it is written.
5. **Alternatives through views.** This is the recommended style, not a
   rule: `for x in reversed(xs)` reads better than a `given`.

Are ordinary effects too powerful to be traversal implementations?
Canonical ones are not, _once §5.6.2 is enforced_. Today the checker accepts
a canonical implementation with `mut` state and one that binds its
continuation (verified). That is a checker gap, fixed in phase 0.

### D.7 Effect propagation

A traversal implementation states its needs in its header, and they reach
the loop's row by §5.6.2 ("a selected implementation replaces the original
requirement with the union of its unresolved prerequisites"):

| Effects needed to               | Where they appear                                                                                   |
| ------------------------------- | --------------------------------------------------------------------------------------------------- |
| construct the source            | the row of the source expression, as today                                                          |
| begin and advance the traversal | the implementation's `requires`, hence the row of the function containing the loop                  |
| run the body                    | the body's row, as today                                                                            |
| finish or abandon the traversal | nothing: the protocol has no such step. A resource belongs to an enclosing scope (D.8, example 27). |

`Start` and `Next` cannot have different rows, because prerequisites belong
to the implementation (operation-level requirements are deferred, decision
16). What a canonical traversal may do:

| May it...                                    | Answer                                                                                                              |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| perform I/O, read state                      | Yes, through declared prerequisites; the loop's function then requires them.                                        |
| suspend                                      | Yes: a prerequisite request can suspend (§5.6.2). The loop frame holds source and state.                            |
| fail                                         | Not as a traversal. It yields `Result` items (example 23). `Next` has no error channel.                             |
| capture or resume a continuation             | No (§5.6.2). Never more than once in any case (§7).                                                                 |
| discard the surrounding computation          | No for canonical implementations. A scoped handler can, like any handler.                                           |
| depend on a scoped handler                   | Yes: a prerequisite resolves to a `given` around the loop in the same body, or to the function's incoming evidence. |
| see a different implementation between steps | No: evidence is fixed at loop entry (D.6). Its prerequisites are resolved once, statically, for the site.           |

Automatic selection proves no purity (§5.6.2). A pure loop is one whose
residual row is empty, checked as for any other code (§5.4).

### D.8 Control flow and operational semantics

`for p in e { body }` executes as follows. `ev` is the evidence chosen for
the site.

1. Evaluate `e` once to `v`. Later assignments to variables mentioned in `e`
   do not affect the loop.
2. Request `ev.Start(v)` once, giving `s`.
3. Request `ev.Next(v, s)`.
   - `None`: the loop completes with `()`. No further request is made.
   - `Some((x, s'))`: set `s` to `s'`, match `p` against `x` in a fresh scope
     (each iteration has fresh bindings and fresh `mut` cells, §5.1), run
     `body`.
4. When `body` completes, or executes `continue`, go to 3.
5. `break` completes the loop with `()`. `return`, `!`, `?`, `exit` and
   cancellation leave the loop as they leave any expression. In all these
   cases nothing more is requested from `ev`.

Guarantees that follow:

- **No lookahead.** `Next` for item _n+1_ is requested only after body _n_
  has completed. An infinite source with `break` terminates.
- **Independent nested traversals.** Each loop has its own `s`.
  `for a in xs { for b in xs { ... } }` visits every pair.
- **Reuse.** Iterating a value twice calls `Start` twice. Whether the second
  traversal sees the same items is a property of the source: values do,
  capability-backed sources may not (examples 23 and 27).
- **Determinism.** The loop adds no source of variation. Order is whatever
  `Next` computes; §2.4 requires that to be independent of hash seeds and
  addresses.
- **Suspension.** Inside the body: as today. Inside `Next`: the request
  suspends with the loop frame holding `v` and `s`; resumption continues at
  step 3 with the answer.
- **Cancellation and cleanup.** The loop owns no cleanup obligation. Dropping
  its frame drops `v` and `s`.
- **Errors.** `!` and `?` in the body propagate from the enclosing function
  as today. A body whose value is a `Result` is still rejected (§8.2). A
  traversal that can fail produces `Result` items, so a failure is never
  read as exhaustion and never discarded silently: the body must handle or
  propagate each item.
- **Value.** `for` has type `()`. Only `loop` breaks with a value. Unchanged.

### D.9 Lowering

Three levels, as the brief suggests:

| Level        | Content                                                                                                                                                                                                                                                            |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Semantics    | D.8, in terms of `Iterate`.                                                                                                                                                                                                                                        |
| Checked form | Each `for` carries a `Traversal`: `Intrinsic(List \| Range \| Scalars)` when step 4 selected the standard implementation for that type, otherwise `Evidence(plan)`, the same plan a call site gets today (`CanonicalWrap` layers or incoming/`given` evidence).    |
| Runtime      | `LoopNode::For { binder, items, traversal }`. `LoopPhase::Iter` holds `(source, state)`: for intrinsics a native cursor (`{ list, next }` as today; `{ current, end }` for a range; a byte offset for scalars), for evidence the source value and the state value. |

The standard implementations for `List`, `Range` and string scalars are
therefore **ordinary implementations with specified behavior and intrinsic
lowering**. Semantically there is one rule; an implementation that has no
intrinsics is still conforming.

The intrinsic is valid only for `Traversal::Intrinsic`. In a generic function
with `requires Iterate<S>` the loop uses the passed evidence even when the
caller passes a list.

### D.10 Worked example

```telos
// N1, N2. The same program with the three-parameter stand-in and a
// hand-written loop runs today and prints 5, 4, 3 (appendix, e-given).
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

fn first_small(limit: Int) -> Int? requires Console {
    for n in Countdown(5) {
        Console.Print("{n}")
        n <= limit ? {
            return Some(n)
        }
    }
    None
}
```

**Type checking.** `Countdown(5) : Countdown`. Site
`Iterate<Countdown, 'i, 's>` at the `for`. No `given` in this body offers
`Iterate`; `first_small` declares only `Console`; one canonical head has key
`Countdown`. Decide now: improvement gives `'i = Int`, `'s = Int`. Bind
`n : Int`. The body checks; `return Some(n)` matches `Int?`. The
implementation has no prerequisites, so the row of `first_small` is
`Console`.

**Selection.** Recorded as `Traversal::Evidence([Canonical("impl Iterate#…")])`.
An enclosing `first_small(3) given something_else` in a caller cannot change
it, because `first_small` declares no `Iterate` requirement.

**Lowering.** `LoopNode::For` with that traversal. A canonical clause is a
plain function, so the runtime may call `Start` and `Next` directly.

**Execution with `limit = 3`.** Evaluate `Countdown(5)` once. `Start` gives
`5`. `Next(_, 5)` gives `Some((5, 4))`: bind `n = 5`, print, continue.
`Next(_, 4)` gives `Some((4, 3))`: print. `Next(_, 3)` gives `Some((3, 2))`:
print, `return Some(3)`.

**Early termination.** `return` unwinds through `Frame::Loop` as it does
today. `Next(_, 2)` is never requested.

**Cleanup.** None is owed: the loop held a `Countdown` and an `Int`. If the
`Console.Print` request suspends at the host, the frame keeps `(Countdown(5), 4)`
and nothing else.

### D.11 Performance

Measured at `ad2c0dc`, release build, 250,000 elements, summing integers.
One machine, wall-clock, so only the ratios mean anything.

| Loop                                                                | Time   | Relative |
| ------------------------------------------------------------------- | ------ | -------- |
| `while` with a counter                                              | 0.12 s | 0.9      |
| `for x in list` (built-in)                                          | 0.14 s | 1.0      |
| `List.each(list, f)`                                                | 0.15 s | 1.1      |
| `while` with `xs[i]`                                                | 0.15 s | 1.1      |
| Installation per traversal, `it.Next` (design 10)                   | 0.33 s | 2.4      |
| Yield producer with handler (design 9)                              | 0.34 s | 2.4      |
| Closure `Seq` (design 7)                                            | 0.56 s | 4.0      |
| `Iterate.Next` through a canonical implementation (design 5, today) | 0.57 s | 4.1      |
| Closure `Seq` with one `map`                                        | 1.11 s | 7.9      |

What this says:

- The explicit-state protocol is the slowest effect-based option _as the
  runtime dispatches it today_: every `Next` re-installs the canonical
  implementation around the request (`CanonicalWrap`), dispatches, and
  allocates `Some((item, state))`, which is an `Rc<Variant>` holding an
  `Rc<Tuple>` (`value.rs:29`, `:318`). Two allocations per element.
- None of that is inherent. §5.6.2 makes canonical clauses plain functions,
  so a `Traversal::Evidence` with a prerequisite-free canonical
  implementation can be a direct call. The step result can be destructured
  by the loop frame without becoming a script-visible value. I have not
  measured that; it is an expectation, not a result.
- Built-in loops must not regress, which is why the intrinsic is part of the
  design rather than an optimization to hope for.
- Large state and repeated source passing cost nothing extra: values are
  reference-counted, so passing the source is a pointer copy.
- Nested loops add one frame each. Instruction budgets count `Next` like any
  call; an intrinsic step should count as one unit so budgets do not depend
  on whether an implementation has intrinsics (§13 decision 12).
- Native and Wasm run the same machine, so there is one implementation.

Separately, the built-in `for` over a large list is superlinear today:
250,000 items take 0.13 s and 1,000,000 take 1.35 s, while the indexed
`while` loop scales linearly (0.15 s and 0.61 s). I did not find the cause;
`trace_frame` visiting every item of the list in a live `Iter` frame on each
collection (`machine.rs:1605`) is a candidate. This is an implementation
issue independent of this design.

## E. Worked examples

Tags: **today** runs at `ad2c0dc`; otherwise the new features needed.

### Built-in sources

```telos
// 1, 2. A list and an empty list. Today.
fn total(numbers: List<Int>) -> Int {
    mut sum = 0
    for n in numbers {
        sum += n
    }
    sum
}
// total([1, 2, 3]) is 6. total([]) is 0: Start, then one Next answering None.
```

```telos
// 3. Optional items. Today; verified result 103 for [Some(1), None, Some(2)].
fn weigh(xs: List<Int?>) -> Int {
    mut seen = 0
    for x in xs {
        match x {
            Some(v) => {
                seen += v
            }
            None => {
                seen += 100
            }
        }
    }
    seen
}
```

```telos nofmt (elided bodies)
// 4, 5, 6. Ranges. N3, N4.
for row in 1..8 { ... }                     // 1, 2, ..., 8 (inclusive)
for i in 0..List.length(xs) - 1 { ... }     // every index; no iterations for an empty list
for row in reversed(1..8) { ... }           // 8, 7, ..., 1
for col in Range.by(first_dark(row)..8, 2) { ... }    // every second column
for n in 8..1 { ... }                       // no iterations: a reversed range is empty (settled)
```

`Range` is a library value `{ first, last }`-like nominal type with
`impl Iterate<Range, Int, Int>`. `reversed` is defined for sources that
implement a separate `Reverse` effect (ranges and lists), returning a
`Reversed<S>` view. `Range.by` returns a `Stepped` view; a step of zero or
less is a defect, like a negative `List.filled` count.

```telos nofmt (elided bodies)
// 7. A string. N4.
for ch in String.scalars("héllo") { ... }   // "h", "é", "l", "l", "o"

for ch in "hello" { ... }
// file.telos:1:11: error[canonical]: String has no default traversal: it could
// mean bytes, Unicode scalar values or grapheme clusters. Write
// String.scalars(text) for scalar values (spec §2.2)
```

There is no character type, so an item is a `String` of one scalar value,
which is what checkers already matches on (`(Start, " " | "\t")`). See
[open decision 3](#i-open-decisions).

### User-defined sources

```telos
// 8. Countdown: D.10.

// 9. Checkers. N1, N2.
type DarkSquares = | DarkSquares

impl Iterate<DarkSquares, Square, Int> {
    Start(_) => 0
    Next(_, i) => {
        match {
            i >= 32 => None
            _ => {
                let row = i / 4 + 1
                ({ row, col: first_dark(row) + (i % 4) * 2 }, i + 1)
            }
        }
    }
}
```

The brief's version uses `return None` inside the clause. That is rejected
today (`error[control]: return outside a function`): a clause is not a
function body. The paired conditional form is the valid one.

```telos
// 10. A tree. N1, N2. The state is the stack of subtrees still to visit.
type Tree<T> =
    | Empty
    | Node(Tree<T>, T, Tree<T>)

type Pending<T> = Done | Visit(Tree<T>, Pending<T>) | Emit(T, Pending<T>)

impl<T> Iterate<Tree<T>, T, Pending<T>> {
    Start(tree) => Visit(tree, Done)
    Next(source, state) => match state {
        Done => None
        Emit(value, rest) => (value, rest)
        Visit(Empty, rest) => Iterate.Next(source, rest)
        Visit(Node(left, value, right), rest) =>
            Iterate.Next(source, Visit(left, Emit(value, Visit(right, rest))))
    }
}
```

This is the weak spot of a pull protocol: the recursion has to be turned
into data. The same traversal as a push producer is the obvious recursion,
and it runs today:

```telos
// 10b. Today. Verified: (Some(5), None) for limits 3 and 100 on the tree 1, 5, 9.
effect Yield<T> =
    | Emit(value: T) -> Unit

type Tree =
    | Empty
    | Node(Tree, Int, Tree)

fn traverse(tree: Tree) -> Unit requires Yield<Int> {
    match tree {
        Empty => ()
        Node(left, value, right) => {
            traverse(left)
            Yield.Emit(value)
            traverse(right)
        }
    }
}

fn first_over(tree: Tree, limit: Int) -> Int? {
    {
        traverse(tree)
        None
    } given impl Yield<Int> {
        Emit(v), k => {
            match {
                v > limit => Some(v)
                _ => k(())
            }
        }
    }
}
```

Both stay available. A library author who wants `for value in tree` writes
the first; one who wants the simplest producer writes the second and offers
`Tree.each(tree, f)`.

### Generic consumers

```telos
// 11, 12, 13. N1, N2.
fn count<S>(source: S) -> Int requires Iterate<S> {
    mut n = 0
    for _ in source {
        n += 1
    }
    n
}

fn find<S, T, R>(source: S, wanted: fn(T) -> Bool requires R) -> T? requires { Iterate<S, T>, R } {
    for item in source {
        wanted(item) ? {
            return Some(item) // 16. early return from a generic traversal
        }
    }
    None
}

fn fold<S, T, A, R>(source: S, initial: A, step: fn(A, T) -> A requires R) -> A
    requires { Iterate<S, T>, R } {
    mut acc = initial
    for item in source {
        acc = step(acc, item)
    }
    acc
}
```

Compare the signature without determined parameters,
`fn count<S, State, Item>(source: S) -> Int requires Iterate<S, State, Item>`,
which also cannot be called (verified problem 5). At a call
`find(DarkSquares, fn(sq) { sq.row == 3 })` the requirement
`Iterate<DarkSquares, 't>` is resolved in the caller: canonical, `'t = Square`,
and the closure parameter is a `Square`.

### Views, nesting, control

```telos nofmt (elided bodies)
// 14. Several views of one collection. N1, N2.
type Board = Board(List<List<Piece?>>)
type OccupiedSquares = OccupiedSquares(Board)
type Pieces = Pieces(Board)

impl Iterate<Board, Square, Int> { ... }              // every square
impl Iterate<OccupiedSquares, Square, Int> { ... }    // squares holding a piece
impl Iterate<Pieces, Piece, Int> { ... }              // the pieces themselves

for square in board { ... }
for square in OccupiedSquares(board) { ... }
for piece in Pieces(board) { ... }
```

A view is an ordinary nominal value. Constructing one allocates one variant
holding a reference to the board; it copies nothing. A view holds values, so
it can be returned and stored. A view that holds a capability is bounded by
that capability's lifetime under §6.3, with no new rule (example 27).

Composition is wrapping, and reads well through a pipe:

```telos nofmt (elided bodies)
for (i, square) in OccupiedSquares(board) |> enumerate { ... }      // N7 for the binder

impl<S, T, St> Iterate<Enumerate<S>, (Int, T), (Int, St)> requires Iterate<S, T, St> {
    Start(Enumerate(inner)) => (0, Iterate.Start(inner))
    Next(Enumerate(inner), (i, state)) => match Iterate.Next(inner, state) {
        Some((item, next)) => ((i, item), (i + 1, next))
        None => None
    }
}
```

`enumerate`, `take`, `zip` and `reversed` are separate adapters. None of them
belongs in `Iterate`. `reversed` needs its own effect because not every
source can be traversed backwards.

**Two sources.** `zip<A, B>` requires `Iterate<A> | Iterate<B>`. The implementation
of `Iterate<Zipped<A, B>, (T, U), (SA, SB)>` names both prerequisites directly.
Each `Start` and `Next` selects its source's slot by key (§5.6.1). When the
keys coincide the caller supplies the same evidence twice. The pair of states
keeps the traversals independent. A scoped implementation applies to either
source whose key matches, including through nested views.

```telos
// 15. Nested loops over one collection. Today for lists.
fn pairs(xs: List<Int>) -> Int {
    mut n = 0
    for a in xs {
        for b in xs {
            n += a * b
        }
    }
    n
}
```

```telos
// 17. An infinite traversal. N1, N2.
type Naturals = | Naturals

impl Iterate<Naturals, Int, Int> {
    Start(_) => 0
    Next(_, n) => (n, n + 1)
}

for n in Naturals {
    n * n > limit ? {
        break
    }
}
```

```telos
// 18. An effectful body. Today for lists; verified with a granted Console.
effect Console =
    | Print(text: String) -> Unit

fn announce(rows: List<Int>) -> Unit requires Console {
    for row in rows {
        Console.Print("producing")
    }
}
```

### Rejections

```telos nofmt (elided bodies)
// 19. Conflicting canonical implementations. N1.
impl Iterate<Board, Square, Int> { ... }
impl Iterate<Board, Piece, Int> { ... }
// board.telos:9:1: error[canonical]: This canonical implementation of Iterate
// overlaps an earlier one: both select on Board, and Iterate determines Item and
// State from Source. For a second traversal, implement Iterate for a view type
// such as Pieces(Board) (spec §5.6.3, §5.6.6)
```

Today the same two declarations are accepted (verified problem 3). The
existing overlap diagnostic fires only for identical full heads.

```telos nofmt (elided bodies)
// 20. A structural alias. Needs modules (N5) to be observable.
import std/iterate.{Iterate}

type Board = { rows: List<List<Piece?>> }

impl Iterate<Board, Square, Int> { ... }
// board.telos:5:1: error[canonical]: This module owns neither Iterate nor the type
// it is implemented for: Board is an alias for a record, which no module owns.
// Declare a nominal type, for example type Board = Board(List<List<Piece?>>)
// (spec §5.6.3)
```

```telos nofmt (elided bodies)
// 21. An ambiguous element type.
fn main() -> Int {
    let plugin = Module.Load("p")!     // type not determined by anything
    for x in plugin { ... }
}
// main.telos:3:14: error[canonical]: Cannot tell what is being iterated: the type of
// this expression is not known here. Annotate it (spec §2.2)
```

With determined parameters there is no other way for an element type to be
ambiguous: a known source type has at most one evidence at a site. Today's
equivalent (problem 1) is not diagnosed at all: the check says `verified`.

```telos
// 22. A scoped alternative. N1, N2.
impl Backwards<T> for Iterate<List<T>, T, Int> {
    Start(xs) => List.length(xs) - 1
    Next(xs, i) => {
        match {
            i < 0 => None
            _ => (xs[i], i - 1)
        }
    }
}

fn show(xs: List<Int>) -> Unit requires Console {
    {
        for x in xs {
            Console.Print("{x}")
        }
    } given Backwards
}
```

Step 2 selects `Backwards` because the `given` is around the loop in this
body. A loop in a function called from the block is unaffected unless that
function declares `requires Iterate<List<Int>>`. Verified today with the
stand-in effect: same body `60402` (scoped), undeclared callee `504030201`
both times (canonical), declared callee `(30201, 60402)`.

### Effects, failure, resources

```telos nofmt (not parseable yet)
// 23. A traversal that can fail. N1, N2.
impl Iterate<Lines, Result<String, ReadError>, Unit> {
    Start(_) => ()
    Next(Lines(file), _) => match file.ReadLine {
        Ok(Some(line)) => (Ok(line), ())
        Ok(None) => None
        Err(e) => (Err(e), ())
    }
}

for line in Lines(file) {
    let text = line!            // propagates the read error from the enclosing function
    ...
}
```

The failure is an item, as in Rust's `io::Lines`. The body cannot ignore it
by accident: `line` has type `Result<String, ReadError>`. After an `Err` the
source decides whether a further `Next` makes sense; the loop usually ends
by propagation first.

```telos
// 24. A traversal that suspends. N1, N2.
impl Iterate<Inbox, Message, Unit> requires Mail {
    Start(_) => ()
    Next(Inbox(name), _) => match Mail.Receive(name) { // a host request: suspends
        Some(message) => (message, ())
        None => None
    }
}

fn drain(inbox: Inbox) -> Int { // inferred row: Mail
    mut n = 0
    for message in inbox {
        n += 1
    }
    n
}
```

`Inbox` is a consumable source: the position lives in the host, the state is
`Unit`, and two loops over one inbox share it. Nothing in the type says so.
That is acceptable because the row does: a traversal with a non-empty
`requires` is not a pure function of its source. Verified today with the
stand-in: the canonical implementation's prerequisite is requested from the
host at each step and `requires {}` callers are rejected.

```telos nofmt (elided bodies)
// 25. A lazy pipeline. N1, N2, N4.
let wanted = users
    |> filter(fn(user) { user.active })
    |> map(fn(user) { user.name })
    |> take(10)

for name in wanted { ... }
```

`filter`, `map` and `take` build view values (`Filtered<S, T>`, `Mapped<S, A, B>`,
`Taken<S>`); nothing runs until the loop. In the first version the functions
must be pure (`requires {}`). See [laziness](#laziness-and-effect-lifetimes).

```telos nofmt (not parseable yet)
// 26. Private traversal state. N1, N2, N5.
pub type DarkSquares = | DarkSquares
pub opaque type DarkCursor = DarkCursor(Int)

impl Iterate<DarkSquares, Square, DarkCursor> {
    Start(_) => DarkCursor(0)
    Next(_, DarkCursor(i)) => ...
}
```

A consumer never writes `DarkCursor`: `for square in DarkSquares` and
`requires Iterate<DarkSquares>` do not name the state. The type must be
public and opaque rather than private, because §11.5 rejects a private type
in an exported contract.

```telos
// 27. A resource. N1, N2. File.open is the existing provisional library over bracket.
fn count_lines(path: String) -> Result<Int, FileError> requires File {
    File.open(path, fn(file) {
        mut n = 0
        for line in Lines(file) {
            let _ = line!
            n += 1
        }
        n
    })!
}
```

The file belongs to `File.open`'s scope, not to the loop. It is closed on
every exit from the callback: normal completion, `!` propagation, `return`
or cancellation (§4.2, §7.1). `Lines(file)` holds the scoped instance `file`,
so capture tracking (§6.3) rejects returning it from the callback. The loop
needs no cleanup step because it owns nothing.

### Checkers, rewritten conceptually

The real example is unchanged. With N1–N4:

```telos nofmt (elided bodies)
fn initial_board() -> Board {
    mut board = empty_board()
    for square in DarkSquares {
        match {
            square.row <= 3 => {
                board = put(board, square, Some(Piece(White, Man)))
            }
            square.row >= 6 => {
                board = put(board, square, Some(Piece(Black, Man)))
            }
            _ => ()
        }
    }
    board
}

fn can_move(board: Board, player: Player, search: Search) -> Bool {
    for square in DarkSquares {
        can_move_from(board, player, square, search) ? {
            return true
        }
    }
    false
}

fn render(board: Board) -> Unit requires Console {
    for row in reversed(1..8) {
        for col in 1..8 {
            ...
        }
    }
}

fn parse(line: String) -> Command {
    mut state = Start
    for ch in String.scalars(line) {
        state = match (state, ch) { ... }
    }
    ...
}
```

Replaced: `for row in [1, 2, 3, 4, 5, 6, 7, 8]` with an inner
`mut col = first_dark(row); while col <= 8 { ...; col += 2 }` (twice),
`[8, 7, 6, 5, 4, 3, 2, 1]`, and the host passing `List<String>` because a
string cannot be traversed. `for dr in [1, -1]` stays as it is: a literal
list is the clearest way to write two values.

Assessment: ranges and `String.scalars` (closed built-ins would do) remove
most of the friction. `DarkSquares` is the part that needs user-defined
iteration, and it costs eleven lines to save about eight across two call
sites. The feature pays for itself in libraries (views, generic consumers),
less so in a 450-line program.

## Laziness and effect lifetimes

The brief's example:

```telos nofmt (elided bodies)
fn users_with_details() -> Mapped<List<User>, User, Details> requires Directory {
    users |> map(fn(user) { Directory.Find(user.id) })
}

let details = users_with_details() given Directory
for detail in details { ... }
```

Under this design a lazy `map` stores the function in a view value and runs
it inside `Next`, at the consuming loop. Three things follow from existing
rules:

1. Constructing the view performs nothing, so `users_with_details` does not
   require `Directory` for the reason the signature claims.
2. The closure's own requirement is resolved where it is _called_ (§5.6.1:
   "a nested function has its own inferred or declared parameters"), which
   is inside the `Mapped` implementation's `Next`, so it must be a
   prerequisite of that implementation. That needs
   `impl<S, A, B, R> Iterate<Mapped<S, A, B, R>, B, St> requires { Iterate<S, A, St>, R }`
   with `R` taken from the stored function's type: a row variable as a
   canonical prerequisite (N6). §5.6.2 and §5.8 do not say whether that is
   allowed.
3. A closure that captured a scoped instance explicitly (`db.Query(...)`)
   cannot leave its installation (§6.3), so the view cannot either.

So the semantics of an effectful lazy view are already determined: the
effect runs at consumption, under the consumer's handler, and is in the
consumer's row. This is the brief's approach 2 (requirements tracked in the
sequence type), and it needs no new lifetime rule. What is missing is N6 and
a decision that a row variable may appear in a type argument of a nominal
type. I recommend the brief's preference for the first version: lazy
adapters take pure functions, effectful work uses immediate consumers
(`for`, `fold`, `List.map`), and N6 is investigated on its own. The
difference from the brief is that approach 3 (scoped producers that cannot
escape) is not an alternative to choose: it already holds, for free, for
anything that captures a scoped instance.

## Iterable values, traversals, consumable sources

One abstraction covers all four categories in the brief, and the differences
are carried by things Telos already tracks:

| Kind                   | Example         | `State`  | Row of the traversal    | Reusable?                                   |
| ---------------------- | --------------- | -------- | ----------------------- | ------------------------------------------- |
| Reusable value         | `List`, `Range` | position | empty                   | Yes: `Start` gives a fresh position.        |
| Traversal in progress  | the loop frame  | —        | —                       | Not a value. It cannot be copied or shared. |
| Consumable source      | `Inbox`         | `Unit`   | `Mail`                  | No: position is outside the program.        |
| Resource-backed stream | `Lines(file)`   | `Unit`   | via the `file` instance | Bounded by the scope that owns `file`.      |

A separate interface for consumable sources would let a signature demand
restartability. Nothing here needs that yet; `requires {}` on the traversal
is a usable proxy. Deferred until a generic algorithm needs to traverse
twice.

## F. Specification impact

No spec file was edited. Sections that would change:

| Section                  | Change                                                                                                                                 |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------- |
| §2.2 (control, loops)    | Define `for` by `Iterate`; pattern binder; range expressions. Replaces the provisional P6 rule.                                        |
| §2.3 (evaluation order)  | Source once, `Start` once, one `Next` per iteration, no lookahead.                                                                     |
| §2.4 "Collections" row   | Keep "lists iterate by index"; add that traversal order is whatever the selected `Iterate` evidence computes and must be reproducible. |
| §5.6 intro, §5.6.1       | "Match the requested interface and all type arguments" becomes "all key type arguments".                                               |
| §5.6.3                   | Overlap, ownership and decrease speak of keys. Add improvement as distinct from choosing a type for the caller.                        |
| new §5.6.6               | Determined parameters.                                                                                                                 |
| §5.8 example             | The `for item in items` example gains a sentence on where its `Iterate` requirement goes.                                              |
| §11                      | `std/iterate`: `Iterate`, `Range`, `Reverse`, the views and consumers.                                                                 |
| §12                      | Acceptance rows ([H](#h-acceptance-and-conformance-plan)).                                                                             |
| §13                      | Decision 8 (traversal rules) and 20 (collection functions) partly settled; new decision for the open items in [I](#i-open-decisions).  |
| `docs/implementation.md` | P6 narrows to list literals and `List.each`/`List.map`.                                                                                |

### Draft normative text

**§5.6.6 Determined parameters.**

> **Core.** An effect declaration may separate its type parameters with `->`.
> The parameters before the arrow are its _key_; those after are
> _determined_. An effect without an arrow has only key parameters.
>
> Wherever §5.6.1 to §5.6.5 match, compare or order the type arguments of an
> interface, use the key arguments only. Canonical heads overlap when their
> keys can match the same request. Ownership is decided by the first key
> argument.
>
> After evidence is selected for a request, unify the determined arguments
> of the request with those of the evidence. If they differ, reject the
> request. Never select other evidence because of a difference in determined
> arguments.
>
> In an implementation head, each type variable in a determined argument
> must occur in a key argument, or be a determined argument of a declared
> prerequisite whose key arguments satisfy this rule. Reject other heads.
>
> In a requirement, a prerequisite or a callable type, trailing determined
> arguments may be omitted. An omitted argument denotes a distinct type
> fixed by the evidence. Within a declaration that declares the requirement
> it is abstract. Requirements of one declaration with equal keys denote one
> requirement.

**§2.2 `for`.**

> **Core.** `for p in e { body }` traverses the value of `e` using the
> evidence selected for `Iterate<S>` at the `for`, where `S` is the type of
> `e`. Select it under §5.6.1 as a single request made outside `body`. The
> pattern `p` must be irrefutable for the determined item type.
>
> Evaluate `e` once. Request `Start` once. Before each iteration request
> `Next` with the source and the current state. On `None` the loop completes
> with `()` and makes no further request. On `Some((item, state))` keep the
> state, bind `p` to the item in a fresh scope and evaluate `body`. Request
> the next item only after `body` completes or continues. A loop left by
> `break` or any other transfer makes no further request.
>
> `Start` and every `Next` of one execution of the loop use the same
> evidence, bound when the loop is entered. An installation made inside
> `body` does not affect it.
>
> The loop's requirements are those of `e`, the unresolved prerequisites of
> the selected evidence, and those of `body`. The loop has type `()`.
>
> An implementation may execute a loop whose evidence is a standard
> canonical implementation by any means with the same observable trace
> (§2.4).

### Contradictions with current decisions

- **P6** limits `for` to `List`. P6 is provisional and this replaces it.
- **§5.6.1** says to match "all type arguments". Narrowed to keys.
- **§5.6.3** says matching "cannot choose a type for the caller merely to
  obtain a match". Improvement chooses determined types for the caller, but
  only after the match and never to obtain one. The sentence stays true for
  keys and needs the clarification.
- **§5.6.2** says a canonical implementation has no state or resumption; the
  checker does not enforce it. Not a contradiction in the spec, but this
  design relies on it.
- **Decision 16** defers operation-level requirements. Consistent: `Start`
  and `Next` share one prerequisite row.
- **§11.5** forbids private types in exported contracts, so "private state
  type" means public opaque, not private.

## G. Implementation plan

The brief suggests starting with a common internal traversal representation.
I recommend a different order: fix what the experiments exposed, ship ranges
and string scalars as closed built-ins because they are independently useful
and need no type-system work, then do the type-system foundation, and only
then generalize the loop. Each phase can stop there.

| Phase | Kind                | Content                                                                                                                                                                                                                                                                                                 | Components                                                                                                                                         | Acceptance boundary                                                                                                                                                                                                                |
| ----- | ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 0     | Checker fixes       | (a) Enforce §5.6.2: reject `mut` setup and continuation binders in canonical implementations. (b) Reject a residual generic requirement whose arguments contain unsolved inference variables in a non-generic declaration, instead of reporting `verified`. (c) Investigate the superlinear list `for`. | `checker/canonical.rs`, `checker/mod.rs`, `machine.rs`                                                                                             | Positive: all existing cases unchanged. Negative: canonical with `mut`; canonical with `, k`; `Display.Show` of an undetermined type.                                                                                              |
| 1     | Library and syntax  | Traversal of the inclusive range `a..b` (the notation itself comes from the separate range work), `Range.by`, `reversed` for ranges; `String.scalars`. `for` accepts `List`, `Range` and the scalars view as closed built-ins. `List.length`.                                                           | the separate range work for syntax; here `checker/expr.rs` `loop_`, `lower.rs`, `machine.rs` `LoopPhase`, `builtins.rs`                            | Positive: ranges (empty, single value, stepped, reversed), scalars of ASCII, multi-byte and combining sequences, native and Wasm agree. Negative: `for ch in "x"`, `Range.by(r, 0)`. Commits to syntax and semantics only.         |
| 2     | Type system         | Determined parameters (N1): declaration syntax, key-only matching and overlap, improvement, coverage, omission. No `for` change.                                                                                                                                                                        | parser (`effect` generics), `checker/canonical.rs` (`collect_canonicals`, `resolve_site`, `matches`, `export_requirements`)                        | Positive: a hand-written `Start`/`Next` loop over `Countdown` resolves with no annotations; `count<S>` callable. Negative: conflicting keys, coverage violation, determined mismatch. All existing generic-effect cases unchanged. |
| 3     | Traversal semantics | `Iterate` in the prelude; `for` records a `Traversal`; `LoopPhase::Iter` generalized; phase-1 built-ins become `Traversal::Intrinsic` of standard implementations. Pattern binders (N7).                                                                                                                | `checker/expr.rs`, `capture/walk.rs` (item summary from `Next`'s result), `lift.rs`, `report.rs`, `lower.rs`, `ir.rs`, `machine.rs`, `fallible.rs` | Positive: examples 8, 9, 10, 14, 15, 17, 22, 24. Negative: 19, 21, no implementation. Existing `for` cases bit-identical in trace.                                                                                                 |
| 4     | Library             | Consumers: `count`, `any`, `all`, `find`, `fold`, `collect`.                                                                                                                                                                                                                                            | prelude                                                                                                                                            | Examples 11–13, 16 with pure and effectful callbacks.                                                                                                                                                                              |
| 5     | Library             | Pure views: `enumerate`, `zip`, `take`, `drop`, `map`, `filter`; `Reverse` effect and `reversed` for lists.                                                                                                                                                                                             | prelude                                                                                                                                            | Example 25; `zip` of unequal lengths; `take` of an infinite source requests no item past the last.                                                                                                                                 |
| 6     | Exploration         | Separately: row-variable prerequisites (N6) for effectful lazy views; `for` over push producers; `Finish`; `TryIterate`; `Map`/`Set`. Ownership tests when modules (N5) exist.                                                                                                                          | —                                                                                                                                                  | Design documents, not code.                                                                                                                                                                                                        |

Foundational type-system work is phases 0 and 2. Syntax is phase 1 and N7 in
phase 3. Runtime work is phases 1 and 3. Everything else is library.

Direct calls for prerequisite-free canonical evidence and an unboxed step
result are optimizations inside phase 3's boundary: they must not be
observable, and the phase is acceptable without them if built-in loops do
not regress.

The host protocol and the Wasm ABI do not change: loops are internal to the
machine. `telos check --types` output changes for effects with determined
parameters and, depending on open decision 2, for functions that iterate an
unannotated parameter.

## H. Acceptance and conformance plan

Proposed as an extension feature `iteration`, in the layout of
`conformance/extensions/cases` (cf. `data/indexed-*`). "Corpus" means a
portable `telos-conformance/1` case; "host" means an implementation-specific
check.

| Area                   | Case                                                                                                                                             | Where                                        |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------- |
| Type inference         | Loop variable typed from the source alone: a body that never uses the item still resolves                                                        | Corpus                                       |
| Type inference         | `find(DarkSquares, fn(sq) { sq.row == 3 })` types the closure parameter                                                                          | Corpus                                       |
| Type inference         | Determined mismatch: `for n in Countdown(3) { n + "x" }` reports `Int` against `String` at the use                                               | Corpus                                       |
| Missing implementation | `for x in 5`, `for ch in "hello"` (with the `String.scalars` hint), a nominal type with no implementation                                        | Corpus                                       |
| Conflicting            | Two canonical implementations with one key (example 19); coverage violation; implementation for an unowned type (after N5)                       | Corpus                                       |
| Generic traversal      | `count`, `find`, `fold` over a list, a range and a user type; evidence forwarded through two generic functions                                   | Corpus                                       |
| Nested traversal       | Same source nested twice; `zip(xs, xs)`                                                                                                          | Corpus                                       |
| Evaluation order       | Source evaluated once (a counting effect in the source expression); `Start` once; exactly _n+1_ `Next` requests for _n_ items; none after `None` | Corpus                                       |
| Evaluation order       | No lookahead: a traversal that logs each `Next` interleaves strictly with a logging body                                                         | Corpus                                       |
| Early termination      | `break`, `return`, `!` and `?` in the body: no `Next` afterwards; `break` from an infinite source                                                | Corpus                                       |
| Optional items         | `List<Int?>` and a user source with `Item = Int?` visit `None` items                                                                             | Corpus                                       |
| Scoped substitution    | Example 22 in three positions: same body, undeclared callee, declared callee                                                                     | Corpus                                       |
| Fixed evidence         | A `given` for the same key inside the body does not change the traversal                                                                         | Corpus                                       |
| Failure propagation    | `Result` items propagated with `!`; a body that drops a `Result` item at its end is rejected (§8.2)                                              | Corpus                                       |
| Effects                | A traversal with `requires Mail`: the row of the enclosing function, a `requires {}` caller rejected, host requests in order                     | Corpus                                       |
| Suspension             | Suspend in the body and in `Next`; resume; same trace                                                                                            | Corpus                                       |
| Cancellation           | Cancel while `Next` is pending at the host and while the body is; no further requests                                                            | Host                                         |
| Resource cleanup       | Example 27 with `break`, `return`, failure and cancellation: release exactly once, after the last `Next`                                         | Host (`bracket` cases are host checks today) |
| Determinism            | Two runs give one trace; replay from a journal reproduces `Next` requests                                                                        | Host (journal)                               |
| Native and Wasm        | Every corpus case through both; the protocol transcript for a suspended `Next`                                                                   | Host                                         |
| Intrinsic equivalence  | A list loop and the same loop through a generic function with passed evidence give the same trace                                                | Corpus                                       |
| Performance guard      | Built-in list loop step count and time do not regress                                                                                            | Host                                         |

## I. Open decisions

**1. Surface for determined parameters.** It fixes how every future
"type-level function" is written. Alternatives: positional
`effect Iterate<Source -> Item, State>` (recommended); named associated
types inside the effect body; an `out` modifier per parameter.
Recommendation: positional, because it adds nothing to `impl` syntax and no
projection types. Choosing associated types instead means adding
`Iterate<S>.Item` to the type grammar and normalization to the checker, and
gives named access in exchange. `out` reads like variance, which the brief
rightly wants kept apart.

**2. A loop over a source of unknown type.** `fn walk(xs) { for x in xs { ... } }`
infers `List<'a>` today. Alternatives: generalize to
`requires Iterate<S, T>` as §5.6.3 does for every other unresolved generic
requirement (recommended); default to `List`; reject and ask for an
annotation. Recommendation: generalize, for consistency, and because a
`List` default makes the meaning of a loop depend on whether an annotation
is present. Consequence of generalizing: printed types of such functions
change, loops in them use passed evidence rather than the intrinsic, and the
prototype's limits on generic requirements in closures
(`canonical.rs` `Pending::Escape`) will reject some unannotated closures
that loop over a parameter. If the corpus shows that, default to `List` for
closures only.

**3. Default traversal of `String`.** Alternatives: none, with
`String.scalars` required (recommended); scalars by default, as the brief's
`for ch in "hello"` suggests; grapheme clusters by default, as in Swift.
Recommendation: none. Scalar count, byte length and grapheme count differ,
graphemes depend on the Unicode version (which §2.4 would have to pin), and
the explicit view costs one call. Choosing a default later is compatible;
removing one is not.

**4. Scoped override of built-in traversal.** Alternatives: ordinary
resolution everywhere (recommended); freeze canonical traversal for
`List`, `Range` and strings. Recommendation: ordinary. Freezing adds a
special case to prevent something that is only possible in plain sight.
Choosing to freeze costs example 22 for lists and nothing else.

**5. Push producers in `for`.** Trees and resource streams are easier to
write as `Yield` producers, and Go chose that as its loop protocol.
Alternatives: pull only, with `Yield` as a library effect (recommended);
push only; both under one syntax. Recommendation: pull only. Push only loses
`zip` permanently, because Telos continuations cannot leave their clause.
Both needs a rule for which protocol a type uses, which is a priority rule
of the kind §5.6.3 forbids. Revisit if tree-like sources dominate real
programs.

**6. Fallible traversal.** Alternatives: `Result` items (recommended); a
second effect whose `Next` returns `Result<(Item, State)?, E>` with loop
syntax that propagates. Recommendation: `Result` items. It needs nothing
new and keeps the failure visible in the body. A second protocol doubles
every adapter.

**7. Ranges that count down. Settled, not open.** `8..1` is empty and a
descending traversal is `reversed(1..8)`. This is decided for the separate
range work and kept here only so the numbering of the other decisions is
stable. It is what makes `0..List.length(xs) - 1` safe for an empty list:
`0..-1` runs no iterations rather than visiting `0` and `-1`.

**8. A cleanup step in the protocol.** Alternatives: none; resources belong
to an enclosing scope (recommended); a `Finish(source, state)` operation
called on every exit. Recommendation: none. `Finish` would make every loop
a cleanup scope, add a request to every `break`, `return` and cancellation
path, and need rules for a `Finish` that suspends or fails. `File.open`
already gives the guarantee.

**9. Two operations or one.** `Start` and `Next` can be mixed across
implementations in hand-written code (verified problem 4). Alternatives:
keep both and fix the evidence per loop (recommended); a single
`Next(source, state: State?)`; split into two effects, one keyed by the
source and one by the cursor type. Recommendation: keep both. The single
operation makes every implementation match on `None` first; the split gives
coherent cursors by construction but makes generic signatures
`requires { Traverse<S, C>, Step<C, T> }`.

## Appendix: experiments

All at `ad2c0dc`, with `telos check` and `telos run` from `telos-cli`. The
stand-in is the brief's effect with ordinary parameters:

```telos
effect Iterate<Source, State, Item> =
    | Start(source: Source) -> State
    | Next(source: Source, state: State) -> (Item, State)?

type Countdown = Countdown(Int)

impl Iterate<Countdown, Int, Int> {
    Start(Countdown(n)) => n
    Next(_, n) => {
        n <= 0 ? {
            None
        } ?? {
            Some((n, n - 1))
        }
    }
}
```

| Name          | Program (added to the stand-in unless noted)                                                                                       | Result                                                                                                                                                   |
| ------------- | ---------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| e-start       | The brief's lowering: `mut state = Iterate.Start(source)`, then `loop { match Iterate.Next(source, state) { ... } }`               | `verified`; run: `error[host-call]: main requires Iterate, which the host does not provide`                                                              |
| e-annotated   | Same, every local annotated (`mut state: Int`, `let step: (Int, Int)?`)                                                            | Same failure: `Start` cannot mention `Item`                                                                                                              |
| e-next-used   | No `Start` (`mut state = 5`); body computes `total * 10 + item`                                                                    | `54321`                                                                                                                                                  |
| e-next-unused | No `Start`; body ignores the item                                                                                                  | `verified`; run: host-call error                                                                                                                         |
| e-generic     | `fn count<S, St, I>(source: S) -> Int requires Iterate<S, St, I>`, called with `Countdown(5)`                                      | `verified`; run: host-call error                                                                                                                         |
| e-conflict    | A second `impl Iterate<Countdown, Int, String>`                                                                                    | `verified`                                                                                                                                               |
| e-mixed       | `mut state: Int = (Iterate.Start(source) given upward)`, then bare `Iterate.Next`                                                  | `verified`; runs; `1`                                                                                                                                    |
| e-given       | Named `Evens`; `Next` loop inside `{ ... } given Evens`; undeclared callee `given Evens`; callee declaring `requires Iterate<...>` | `60402`; `(504030201, 504030201)`; `(30201, 60402)`                                                                                                      |
| e-effectful   | `impl Iterate<Directory, Int, String> requires FileSystem`; a `requires {}` caller                                                 | `error[requirements]: pure_claim requires FileSystem outside its declared requirements`                                                                  |
| e-option      | `impl Iterate<Maybes, Int, Int?>` over `[Some(1), None, Some(2)]`, no `Start`                                                      | `103`                                                                                                                                                    |
| e-canon-k     | Canonical clause `Next(_, n), k => k(None)`                                                                                        | `verified` (contrary to §5.6.2)                                                                                                                          |
| e-canon-mut   | Canonical implementation with `mut calls = 0`                                                                                      | `verified` (contrary to §5.6.2)                                                                                                                          |
| e-return      | `return None` inside a clause                                                                                                      | `error[control]: return outside a function`                                                                                                              |
| e-own         | `impl Iterate<Board, ...>` for a record alias and `impl<T> Iterate<List<T>, ...>` in the module declaring the effect               | `verified` (the module owns the effect; no modules exist to test the other case)                                                                         |
| y-early       | Example 10b                                                                                                                        | `(Some(5), None)`                                                                                                                                        |
| y-each        | `fn each<T, R>(produce: fn() -> Unit requires { Yield<T>, ..R }, body: fn(T) -> Unit requires R)`, body mutating a captured `mut`  | `15`                                                                                                                                                     |
| y-exit        | `boundary(fn(exit) { ... given impl Yield<Int> { Emit(v) => { v > limit ? { exit(Some(v)) } } } })` over a `for` producer          | `Some(4)`; the producer's code after the loop does not run                                                                                               |
| y-bracket     | Producer emitting inside `bracket`; handler stops resuming at the second item                                                      | host sees `Log.Say("open")`, `Log.Say("close")`; answer `Some(2)`                                                                                        |
| y-canonical   | `impl Traverse<Countdown> requires Yield<Int>`; `Traverse.Each(Countdown(n)) given impl Yield<Int> { ... }`                        | Works; with `Traverse<Source, Item>` the request is unresolvable (host-call error), as in e-start                                                        |
| y-escape      | `Emit(v), k => Some((v, k))`                                                                                                       | `error[affine]: The answer of this clause retains the continuation k ... beyond its clause`                                                              |
| y-impl-mut    | Handler expression assigning an enclosing `mut`                                                                                    | `error[handler]: impl Yield captures the mutable binding total; an implementation expression may capture only immutable bindings in this implementation` |
| i-two         | `impl Countdown(start: Int) for Iterator<Int>` with `mut current`; installed twice `as a`, `as b`                                  | `3221`                                                                                                                                                   |
| s-seq         | `type Seq<T> = \| Seq(fn() -> (T, Seq<T>)?)` with `countdown`, `map`, `sum`                                                        | Works; times in D.11                                                                                                                                     |
| b-string      | `for ch in "hello"`                                                                                                                | `error[type-mismatch]: for: expected List<'a>, found String`                                                                                             |
| b-infer       | `fn walk(xs) { for x in xs { x } }`                                                                                                | `walk: fn(List<'a>) -> ()`                                                                                                                               |
| b-overlap     | Two `impl Display<Countdown>`; `impl<T> Display<List<T>>` with `impl Display<List<Int>>`                                           | `error[canonical]: This canonical implementation of Display overlaps an earlier one: both can match the same request (spec §5.6.3)`                      |

Two limits of the implementation shaped the experiments and are not design
findings: an implementation expression cannot capture a `mut` binding
(y-impl-mut; a closure can), and a closure that requests a generic effect is
rejected where its calls are not followed (`canonical.rs` `Pending::Escape`).

## Follow-up on effectful views in std 0.4

The six library view constructors now store their arguments without requesting
traversal evidence. A view over a source that needs a handler can escape the
function that builds it. The same view can run under different handlers in
separate traversals. See `test_deferred` in [the iteration tests](../test/std/iterate.telos).
For immediate effectful work, use `list.map`, `iterate.each`, or `iterate.fold`.

### N6 investigation before the implementation

The following smaller experiment isolates storage from implementation selection.
The type parameter `F` carries the entire function type. The requirement row
occurs inside that type.

```telos
effect Counter = Next -> Int

impl Counting(start: Int) for Counter {
    mut n = start
    Next => {
        n += 1
        n
    }
}

type Saved<F> = Saved(F)

fn store<R>(f: fn(Int) -> Int requires R) -> Saved<fn(Int) -> Int requires R> requires {} {
    Saved(f)
}

fn apply<R>(Saved(f): Saved<fn(Int) -> Int requires R>) -> Int requires R {
    f(1)
}

fn main() requires {} {
    let saved = store(fn(i: Int) {
        i + Counter.Next
    })
    (apply(saved) given Counting(10), apply(saved) given Counting(20))
}
```

This returns `(12, 22)`. Removing either installation leaves an unhandled
`Counter`. A specialized mapped view with a concrete `Counter` requirement
also works. Mapping `n + Counter.Next` over `1..100`, taking two items and
collecting under `Counting(0)` and `Counting(10)` yields `([2, 4], [12, 14])`.

The generic version has three distinct obstacles.

1. Writing `Mapped<S, A, B, R>` directly makes the checker classify `R` as a
   value argument. Passing the whole function type as `F` avoids this conflict.
2. For `Iterate<Mapped<S, fn(A) -> B requires R>, B, St>`, one-way matching
   in `checker/canonical.rs` falls back to equality for function types.
   It cannot bind the head’s variables inside that function. Matching must
   substitute the callback’s argument, result and requirements, then resolve
   the latter alongside `Iterate<S, A, St>` at traversal. Preserve the rule
   that a candidate cannot specialize the request to force a match.
3. Replacing `Counter` in the storage experiment with a keyed effect
   `Counter<Int>` exposes a separate evidence routing limitation. The checker
   loses track of the closure’s requests through the wrapper. Test this with
   two distinct keys and a missing handler before enabling arbitrary callbacks.

Try the full-function representation first. It may suffice without introducing
row arguments on nominal types. Keep the checks for escaping scoped instances.
For lazy effects, test that constructing the view and taking zero items invoke
no callbacks, and that traversal invokes each callback only for items demanded.

### N6 implementation

The checker now matches a whole callable row in a canonical key. Both adapters
store the full function type as `F`. Their `Iterate` implementations forward
`..R` alongside the underlying traversal requirement (§5.6.3). First-class
callable layouts preserve generic keys across storage. The runtime and
language syntax are unchanged. See [the callback tests](../test/std/iterate.telos)
for independent handlers, demand, and generic forwarding. This leaves direct
row arguments on nominal data types outside the design.
