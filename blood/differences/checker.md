# Where the Blood checker differs from Rust on purpose

`check/` follows `crates/telos-check` to the byte, its bugs included, except for what is listed here. Each entry names its programs in
`differences/checker/`: `NAME.telos` with what Blood prints in `NAME.expected`. `python3 tools/check_differences.py` checks them.

## Programs of the corpus

The other programs of the repository and those of the Rust tests got the same report and artifact from both, byte for byte
(`tools/parity_check.py` and `tools/parity_compile.py` at d20b3f1). These did not:

- `blood/check/corners/types-request-refining.telos` (impossible request cases)
- `blood/check/corners/capture-description-of-wait.telos`,
- `blood/check/corners/wait-map-transform-impure.telos`,
- `telos-runtime-wait-00674da0.telos` (effects of a `Wait.Map` transform; the last is taken from a Rust runtime test)
- `blood/check/corners/capture-continuation-in-scope-callback.telos`,
- `blood/check/corners/capture-continuation-in-mapped-list.telos`,
- `blood/check/corners/capture-fork-continuation-match.telos`,
- `blood/check/corners/capture-list-callback-contracts.telos`,
- `blood/check/corners/capture-missing-arguments.telos` (continuations given to prelude functions)
- `blood/check/corners/capture-request-patterns.telos` (payloads of request patterns)
- `blood/check/corners/capture-boundary-and-bracket.telos`,
- `blood/check/corners/capture-escape-through-exit.telos`,
- `telos-runtime-transfers-849e8134.telos` (exits of a `boundary`; the last is also ill typed)
- `blood/check/corners/capture-cause-escapes.telos`,
- `blood/check/corners/capture-completion-return-and-propagate.telos`,
- `blood/check/corners/capture-failure-raised.telos`,
- `blood/check/corners/capture-raised-error-with-cell.telos`,
- `blood/check/corners/capture-raised-error-with-instance.telos` (errors raised outside tail position)
- `blood/check/corners/rows-machine-forked.telos`,
- `blood/check/corners/rows-shared-install-included.telos`,
- `blood/check/corners/rows-shared-install-list.telos` (state shared between tasks)
- `blood/check/corners/coverage-narrow-broken-arms.telos`,
- `blood/check/corners/coverage-shadowed-constructors.telos`,
- `blood/check/corners/expr-err-hidden.telos` (union cases spelled like prelude constructors)
- `blood/check/corners/duplicate-declarations.telos` (a type with an effect's name)
- `blood/check/corners/member-no-closed-prerequisite-order.telos`,
- `blood/check/corners/uncovered-error-keys.telos`,
- `blood/programs/result-codec.telos` (implementations derived for `Result`, which only Blood does)

## Request patterns

### A type parameter equal to itself

`index-equal-to-itself`. Spec §5.9.1 rule 4.

- Rust: a request pattern whose answer is the matched type parameter `A` itself assumes the equation `A = A`. The next time `A` meets
  another type, the checker follows the equation without end and overflows the stack. Two patterns that say `A = B` and `B = A` do the same.
- Blood: an equation that already holds is not added.
- Why: every program must get an answer.

### Impossible request cases

`index-inside-itself`. Spec §5.9.1 rule 4: "Reject impossible cases".

- Rust: matching an operation that answers `List<A>` against `Effect<F, A>` assumes `A = List<A>`, accepts the arm, and can overflow the stack
  as above. When the answer is not a bare parameter, Rust rejects the same case ("can never match").
- Blood: rejects both. A catch-all `_` covers the operation, as it does for the other impossible cases.

## Constructors with one name

### Cases spelled `Ok`, `Err`, `Some` or `None`

`union-with-prelude-cases`, `union-case-taken-for-prelude`. Spec §2.3.3 ("`.Case` selects the visible constructor of the expected family", "The
subject supplies a pattern's family", "Existing bare names retain their meaning"). Nothing in the spec reserves the four names.

- Rust: a pattern `.Ok(n)` always means `Result`, so such a case of a union cannot be matched. The checker takes a bare `Ok(1)` for the prelude's;
  the runtime takes it for the union's, and refuses to load (exit status 70) a program that also matches a real result.
- Blood: the matched type decides in patterns. A bare `Ok(1)` is the prelude's, in the checker and in the runtime (`runtime/lower.blood`).
- The runtime's own check of `match` coverage leaves out a match with such a name: it has no types, and the checker has already decided it.

### Cases of two unions

`union-cases-with-one-name`, `union-cases-sizes-differ`, `union-cases-missing`. Spec §2.3.3 ("Two declarations named `Open` in `DoorState` and
`ConnectionState` remain distinct"; the example of `Size` and `Weight`).

- Rust: `check` accepts two unions whose cases share a name with different payloads, and `run` refuses the program (exit status 70). The coverage
  check knows a case only by its name, so a union inside another that has a case of that name gives "Patterns of different kinds in one position".
  The state of a machine or an error of that name hides the case.
- Blood: patterns find the case by the matched type, in the checker, its coverage and the runtime.

### Cases of two modules

`tags-shared-with-std`, `tags-of-two-modules`. Spec §11.5: a declaration without `pub`, or not imported, is not visible; "Two distinct declarations
with identical spelling and layout remain distinct".

- Rust: linking gives a declaration of a module a name of its own but leaves the constructors of unions as they are, so one module's `Passed` makes
  the bare `Passed` of every other module ambiguous. A program with a case `Passed` cannot import `std/test`, and `std/cli` and `std/codec` exclude
  each other (`Text`, `Integer`).
- Blood: the linker writes a bare constructor as `Type.Case` when a type its module cannot mean has a case of that name (`modules/rename.blood`).
  In a pattern whose matched type is unknown, the case in the module's scope is meant.
- Two unions of one module, or imported into one, still need `Type.Case` for a shared name.

### Cases and errors of two modules

`error-with-a-cases-name`, `error-of-the-importer`. Spec §11.5: declarations and imports are private by default; §2.3.3 ("The subject supplies a
pattern's family").

- Rust: the entry's declarations keep their plain names, and so do those of `std/module`. With `error Empty` in the entry, a bare `Empty` in an
  imported module is that error, though the module has a case `Empty` and cannot see the entry. An error and a case that share a name in an
  imported module, or an imported error and a case of the importer, cannot both be matched.
- Blood: the linker writes the case as `Type.Case` in expressions. For patterns it tells the checker which case and which error a name can mean
  in its module (`Program.shared`): the matched type decides, as in one file.

### Private types in structural implementations

`private-types-at-home`, `private-types-elsewhere`. Spec §5.6.3 ("A module can request a structural implementation for a type, error or effect that is
private to it, whether the module is run itself or imported").

- Rust: `Equal` for a module's private type or error is derived when the module is the entry, and refused in that same module when another one imports
  it. A test of a module that compares a `Result` with one of its errors then fails to compile.
- Blood: the linker says which declarations are private to which module (`Program.sealed`), and the module of a request decides. Others that hold such a
  value are refused as before, also for one inside a list or a public type.
- `pub opaque` types are as before: no other module's structural implementation takes them apart.

### Prelude names that another module declares

`prelude-hidden-elsewhere`, `prelude_names_of_the_entry`, `prelude-types-of-the-entry`. Spec §11.5 ("A declaration hides a prelude name in its own
module only").

- Rust: when an imported module declares `seconds`, or a union with a case `None`, those of the prelude are refused in every module that uses
  them bare ("None is not declared or imported").
- Rust: when the entry declares one, every module that uses the prelude's is refused, and so is a `for` loop when the entry has an effect `Iterate`, and
  `File.open` when it has a function `bracket`.
- Blood: a declaration hides the prelude only in its own module. The entry's names are plain in the program, since a host calls and grants them.
  When a module uses the prelude's `File`, the entry's effect `File` gets the id of the entry, as in `File@main`. Its function
  `seconds` keeps its name, and the module's `seconds` becomes `#seconds`.
- That goes for the entry too, which can use the prelude without its names: `File.open` brings `PermissionDenied`, `Task.Delegate` brings
  `Abandoned`, and `for` asks the prelude's `Iterate`. Its own declarations of these get its id. An effect `Iterate` or `Reverse` always does, and so
  does a type `Float`, `List`, `Effect` or `Impl`.
- A type leaves the prelude's functions of its name alone: `Task.scope` with a `type Task` beside it, in every module.
- A type that no program can declare, as `String`, is reported where the entry declares it, not where another module uses it.
  `Option` and `Result` are such types unless the declaration says what they are already, as `type Option<T> = Some(T) | None`.
  With such a declaration a module has the prelude's type, whichever module it is.
- A type parameter can't be called as a built-in type either. `fn a<Int>(e: Int) -> Int { e }` was read as a function of the built-in `Int`.

## Requirements

### The transform of `Wait.Map`

`wait-map-transform-with-effects`. Spec §9.5.1: "`Map` offers its underlying request, then applies its pure transform"; §5.4 (purity: an
empty requirement row, and no ambient mutable state).

- Rust: accepts any transform and forgets its requirements. `main() requires Wait` can then log, and fails at run time when the host
  provides no `Log`.
- Blood: the transform's row is bounded by `requires {}`, as for a parameter of type `fn(A) -> B requires {}`: an effect or a captured `mut`
  is an error. A handler inside the transform is fine.
- Why not add the requirements to `Effect.perform` instead: the request's type does not name them, and the transform runs after another
  handler of the same effect may have been installed.

## Errors that callers add

`caller-adds-errors`, `caller-adds-errors-refused`. Spec §12.13: "Match only the known constructors of an open row | Reject unless the tail is
provably empty"; §8.4 (remaining errors: a binding "has the error alternatives that no earlier unguarded arm fully covers"). Found by
[the search in matches/](../matches/README.md).

- Rust: takes the errors known when it gets to a `match` for all there are. After `let s = known ? { Err(A) } ?? { r }` with a parameter `r`,
  `Err(_)` after `Err(A)` is called unreachable, and so it is in a loop that later assigns `s` a result with other errors. With two
  known errors, `Err(e)` after `Err(A)` has the type of the second whatever a caller passes: `branch(c())` returns an `Err(C)` as a
  `Result<Int, B>`.
- Blood: decides whether such an arm is unreachable when the whole declaration is checked, and only for errors that no caller adds. An arm that
  uses a binding of the remaining errors limits what callers can pass to the errors known there, as an exhaustive `match` does.

## Capture and affine use

### Summaries of recursive functions

`summary-grows-each-round`, `summary-counts-each-call`. Spec §6.4 (summaries), no rule on their size.

- Rust: runs out of memory. A returned tuple of two recursive calls doubles the summary each round, and so does a parameter that two
  calls keep: the second program is well typed.
- Blood: a summary keeps at most 4,096 nodes and 32 levels apart. Below that it knows the captured roots but no shape, which only makes
  the check stricter. A parameter kept twice for the same scope is recorded once.

### Chains of more than 12 functions

`summary-of-a-long-chain`. Spec §7 (a continuation is resumed at most once), §6.4.

- Rust: recomputes the summaries at most 12 times. What the last function of a longer chain does with a parameter then never reaches the
  first, so a continuation resumed twice at the end of the chain is accepted, and running the program fails with `continuation-used`.
- Blood: goes on until the summaries no longer change.

### Continuations given to `Task.scope` and to list functions

`continuation-moved-by-prelude`, `continuation-copied`. Spec §7: a continuation "may be resumed once or discarded. ... Copying it, resuming
it twice or using it after transfer is invalid."

- Rust: calling a closure uses up the continuations it captures, but not when `Task.scope` calls it. The items `List.map` and `List.each`
  give to their callback are not used up either, and what `List.get` returns is not known to be the item. `[k, k]` counts as one `k`. An
  implementation configured with `k` may resume it at every request. All of these are accepted and fail at run time with `continuation-used`.
- Blood: `Task.scope(f)` uses up what `f` captures. An item goes to one call of the callback, as an argument does, so it is used up, and
  refused when the callback may use its parameter twice. A list holds a continuation once. An implementation's arguments may be used many times.
- `for` was already checked this way.
- A function that only gives a continuation back, by itself or in a closure, a tuple or a record, doesn't use it up: `let again = pass(k)` is like
  `let again = k`, and both names stand for the one right to resume. Rust refuses the first use of `again`.

### Values out of lists

`list-items-keep-captures`. Spec §6.4.1 ("Transitivity"), §6.4.2.

- Rust: the results of `List.get` and `List.filled`, and `List.map(_, f)`, retain nothing, and what the callback of `List.map` or
  `List.each` keeps is not looked at. A closure over a local `mut` leaves its function through any of them.
- Blood: an item retains what the list retains, a partial application what it was given, and an item the callback stores must
  outlive that place.

### Payloads of request patterns

`request-pattern-keeps-captures`. Spec §5.9.1 rule 2 ("Carry all reachable captures, borrows and ownership obligations into the value").

- Rust: `F.Op(x)` binds an `x` that retains nothing.
- Blood: `x` retains what the description retains.

### Answers of `Wait.Map`

`wait-answer-keeps-captures`. Spec §9.5.1 ("Check retained values, captures and multiplicity throughout the request tree").

- Rust: the answer of every performed description is owned data. That of a `Map` is what its transform returns.
- Blood: performing a request of `Wait` gives what the transform's result retains.

### Values that leave through a `boundary`

`cell-leaves-through-exit`. Spec §7.1, §6.4.2, §5.2.

- Rust: `exit(v)` is a call like any other, so a closure over a `mut` of the callback leaves with it.
- Blood: what an exit receives moves to the place of the `boundary` call and must be valid there.

### Exits after their `boundary`

`exit-outlives-its-boundary`. Spec §7.1: "Reject storage beyond that lifetime".

- Rust: an exit can be stored outside the callback or returned from it; calling it then fails at run time with `control`.
- Blood: an exit is valid only inside its callback, also when that isn't written in the call: a function by its name, one in a variable or a
  list, `boundary` itself by another name, or a callback that a function hands on to `boundary`.

### Errors raised in the middle of a function

`error-raised-with-cell`. Spec §8.1 (evaluating an error raises it; payloads are "subject to the same lifetime, sharing and ownership checks
as a normal result"), §6.4.2 ("error paths").

- Rust: checks what an error retains only where the error is the function's result: in tail position, or propagated with `!`. The result
  of a function and of a capturing block says nothing of errors raised elsewhere in it.
- Blood: an error raised anywhere must be valid outside the nearest failure boundary, and is part of the result of that function or block.

### Implementations shared with forked tasks

`task-shares-installation`. Spec §9.2 ("Reject access from a child ... through a closure, handler or promoted cell"), §6.5 ("The state cell is
fiber-local like a handler's `mut`").

- Rust: reports a `given` whose implementation has a `mut`, when a forked task performs exactly its effect. It misses machines, an
  operation of an interface the effect includes, a clause that a child runs and that itself uses the stateful implementation, and `given x as c`
  where `x` is a binding.
- Blood: reports all of these.

### Cells shared with forked tasks

`task-shares-cell`. Spec §9.2 ("A handler that captures an ordinary mutable variable inherits this restriction"), §9.4.2 ("A captured parent `mut` is
illegal"), §12.23.

- Rust: looks only at the callback written in `Fork(...)`.
- Blood: also at a callback that a local function or the callback of `List.map` or `List.each` forks, at the values an implementation was
  configured with when forked tasks run its clauses, and at those of an implementation given to `actor`.

### Tasks that fork into their parent's scope

`task-forks-into-parent`, `task-forks-into-own-scope`. Spec §9 ("Only the task that opened a scope forks into it"), §12.

- Rust: verifies `tasks.Fork(fn { tasks.Fork(work) })`, and the inner fork then always stops with "tasks.Fork on a scope that has closed or belongs to
  another task".
- Blood: refuses a task that captures a scope of its parent. A closure that calls `Task.Fork` captures the scope around the closure. So an
  implementation that was configured with one can't serve other tasks, nor as an actor.

### Captures that got away

`captures-that-got-away`. Spec §6.4 ("Unknown contracts cannot justify an escape"), §6.4.1 (generic calls, mutation), §6.4.2 ("returns, stores,
callback retention, error paths, operation arguments"), §9 ("a short-lived default required by a child causes rejection"). Found by
[the search in lifetimes/](../lifetimes/README.md).

- Rust: verifies each of these, and most then stop at run time, for example with "Installation is no longer active".
- Blood: refuses them. A contract now also says what a function gives to its callbacks, and each clause of an implementation has one. A handler that
  could give an argument back is taken to outlive everything. What a closure read from a cell includes what is stored there later. Requests by
  a description, an operation value or a partial application are checked like direct ones. A loop is followed until its cells hold nothing new.

### Requests that the language makes

`captures-the-language-gives-away`. Spec §2.2 (a `for` requests `Start(source)` and `Next(source, state)`), §2.3.11 (`"{value}"` asks
`Display.display`), §6.4.2.

- Rust: a closure in the value that a loop visits or a text shows can be kept by the implementation that is asked. The program is verified and stops
  with "Installation is no longer active".
- Blood: the value is an argument of that implementation. Its contract says whether it keeps it, so a value that is only shown or visited is fine.
  Inside a generic function the caller decides. What `Start` and `Next` answer may retain the source.

### What a callback returns

`callback-results-that-get-away`, `callback-results-that-stay`. Spec §6.4.2 ("every reachable borrowed root must outlive the destination"), §6.4.1
(generic calls), §9.6 ("The value given to a resolver may not depend on any scope").

- Rust: verifies `fn keep(make) { kept = make() }` for a `make` that returns a closure over a nearer installation. The contract of a function says where
  it puts its arguments, but not where it puts what they return.
- Blood: the contract says that too, for cells, handlers, answers of delegated tasks and forked tasks. A callback that returns plain data is fine.

### Tasks that outlive an actor

`task-outlives-actor`. Spec §9.4.2 ("The forwarding capability remains scoped under §9"), §12.23 ("Fork into a scope that outlives the actor": "Reject
capture of the scoped forwarding capability").

- Rust: verifies `actor(counting(1), fn { tasks.Fork(fn { Counter.Next }) })` with the scope `tasks` around the actor. The task stops with "The actor
  serving Counter has stopped" when it runs late enough.
- Blood: refuses a task that uses the actor when its scope is around the actor, as it does for a `given`. How the tasks take turns decides nothing, so
  this also goes for one that is joined inside.

### Functions stored in a cell after a closure calls them

`cell-called-later`. Spec §6.4.1 ("Mutation. ... Reads include every possible retained root").

- Rust: a closure that calls the function in a cell is checked with the function that is there when the closure is made. One that is stored
  later and keeps its argument lets that out.
- Blood: whatever is stored there gets what the closure gives, too.

### Tasks that share state through a function

`task-shares-through-a-function`. Spec §9.2 ("Reject access from a child ... through a closure, handler or promoted cell"), §9 ("A child may capture a
capability only if it permits sharing and remains valid for the entire owning task scope. Apply this check to explicit references and inherited
defaults"), §6.4 (summaries of functions).

- Rust: checks the tasks forked in the text of a `given`. It verifies `fn around(f) { f() given Counting(1) }` with an `f` that forks tasks, and
  `fn install(source: Impl<Counter>) { work() given source() }` with a `source` that keeps `mut` state. The tasks then share that state. A task of a
  scope around `around` can also outlive what `around` installs.
- Blood: the contract of a function says which installations it has around a callback, and which parameters it installs around tasks. The call
  decides, since only there it's known what the callback forks and whether the implementation has state. `install(one)` stays right when `one`
  has none.

### Callbacks that are given themselves

`callbacks-given-themselves`. Spec §6.4.2 ("callback retention"), §6.4 ("Unknown contracts cannot justify an escape"), §6.4.1 (generic calls).

- Rust: verifies `selfish(k) { k(fn { k(fn { 1 }) }) }` with a callback that keeps what it is given, and so a closure over itself with all it
  captures. The run ends in "Installation is no longer active".
- Blood: the contract of a function also says when a callback is given itself. It says what a callback is given when the callback's type
  is declared, such as `fn(fn() -> Int) -> Int`. That type only tells that the result holds nothing. What a function gives its callbacks stays known when it
  is an item, an argument or a partial application.

### Numbers that leave

`numbers-leave`. Spec §6.3 (owned data may outlive the installation), §6.4.1 ("Projecting an owned field can yield an empty set even when another
field borrows a resource").

- Rust: refuses a number that came out of a list or a generic function together with a capture, because it follows values and not their types.
- Blood: a value whose type is plain data, with no function, reference or error inside, retains nothing.

### Requests of a generic effect in callbacks of the language

`generic-effect-in-a-callback`, `generic-effects-in-a-task`. Spec §5.6.1 (a requirement is identified by its instantiated effect type), §9.4.2.

- Rust: forgets which instance the callback of `Task.scope`, `Fork`, `bracket` or `actor` requests. It verifies the first program, whose answers
  have the wrong type, and mixes up the two stores of the second one.
- Blood: resolves those requests where the call is, like those of any closure that is called. A request in an actor's callback for another instance
  than the actor's is refused, and so is one in `bracket` that a nearer installation hides, since the evidence can't be routed there yet.

### What an implementation without a name needs

`implementation-needs-an-effect`, `implementation-has-what-it-needs`. Spec §5.6.2 ("The header declares what the implementation needs").

- Rust: says nothing when `impl Greet { ... }` performs `Log` and its header doesn't list it. The program that uses `Greet` doesn't show that it
  needs `Log`, and stops when nobody answers. Only a missing generic effect is an error.
- Blood: refuses the implementation at the request, and says which clause to write. An implementation with a name still infers its needs, since the
  `given` that installs it shows them.

### Requests that don't say which actor

`generic-actor`, `generic-actor-refused`. Spec §5.6.1 (arguments that inference leaves open), §9.4.2.

- Rust: verifies `actor(PileOf([x]), fn { Pile.Count })` in a function with a type parameter, and the run stops because nobody answers `Count`.
- Blood: the request goes to the actor when its type can be the actor's, as it does under a `given`.

### Closures after the values they are for

`closure-parameters`, `closure-parameters-refused`. The spec has no rule on the order of inference.

- Rust: checks `twice("ha", fn(s) { "{s}{s}" })` with nothing known of `s`, and reports `incomplete` since it can't tell that `s` displays.
- Blood: plain values before a closure decide the types that they share with it. When a type is known only later, the interpolation is
  looked at again at the end of the group.

### Implementation expressions and what is around them

`implementation-uses-an-installation`, `implementation-assigns-outside`. Spec §6.1.5 (implementation expressions), §12.17 ("Capture lexical inputs").

- Rust: can't use a `c` from around the implementation in its clauses. `c.Next` is an error and `work() given c` is `incomplete`. When a clause assigns a `mut` from
  around it, a second error says that the implementation is `()`.
- Blood: `c` keeps its effect inside the clauses, unless the effect has type parameters. The `mut` gives one error.

## Declarations

### Parameters of an alias spelled like those of the function that names it

`alias-parameters`, `alias-parameters-refused`. Spec §2.3.3: "Resolve transparent aliases, substitute type arguments".

- Rust: looks a name in an alias's body up among the type parameters of the function first. With `type Pair<A> = { first: A, all: List<A> }`,
  `Pair<B>` in `fn two<A, B>` is `{ first: A, .. }`, and `Box<Box<A>>` loses a layer. Right programs are refused.
- Blood: the body of an alias sees the alias's parameters only.
- The requirement of a function type in an operation that comes with `..Base<Y, X>` kept the names of `Base`'s parameters. It is
  substituted too: `fn(X) -> Y requires Store<X>` becomes `fn(Y) -> X requires Store<Y>`.

### A type with the name of an effect or an error

`type-with-an-effects-name`. The spec does not say whether they can share a name.

- Rust: verifies the program, and then `telos run` and `telos compile` refuse it with an internal error, "Duplicate declaration Log".
- Blood: the checker refuses it, at the type.
- Why: a verified program must run. No program that works is lost, and `Log.Entry` has one meaning: the effect's name hides the type's in
  Rust, so that the cases of such a type cannot be written with it. Types and effects of two modules can still share a name.

## Not checked

- An implementation that a handler answers with, as in `work() given Pool.Get`, may have state, which its type `Impl<Counter>` does not say. Forked tasks may
  share it (§9.2). Nothing at the call tells what the handler gives.
