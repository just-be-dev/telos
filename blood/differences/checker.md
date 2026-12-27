# What the checker accepts and refuses, case by case

These are the cases where the answer isn't obvious from the [spec](../../spec/README.md), or where a checker easily gets it wrong. Each entry
names its programs in `differences/checker/`. `tools/golden.py` holds what Telos says about them, in `golden/expected/differences.txt`.

## Request patterns

### A type parameter equal to itself

`index-equal-to-itself`. Spec §5.9.1 rule 4.

- A request pattern whose answer is the matched type parameter `A` itself says `A = A`. An equation that already holds is not added, and
  neither is `B = A` after `A = B`. Following them would never end.

### Impossible request cases

`index-inside-itself`. Spec §5.9.1 rule 4: "Reject impossible cases".

- Matching an operation that answers `List<A>` against `Effect<F, A>` would need `A = List<A>`, so the arm is refused ("can never match"). A
  catch-all `_` covers the operation, as it does for the other impossible cases.

## Constructors with one name

### Cases spelled `Ok`, `Err`, `Some` or `None`

`union-with-prelude-cases`, `union-case-taken-for-prelude`. Spec §2.3.3 ("`.Case` selects the visible constructor of the expected family", "The
subject supplies a pattern's family", "Existing bare names retain their meaning"). Nothing in the spec reserves the four names.

- The matched type decides in patterns. A bare `Ok(1)` is the prelude's, in the checker and in the runtime (`runtime/lower.blood`).
- The runtime's own check of `match` coverage leaves out a match with such a name: it has no types, and the checker has already decided it.

### Cases of two unions

`union-cases-with-one-name`, `union-cases-missing`. Spec §2.3.3 ("Two declarations named `Open` in `DoorState` and `ConnectionState` remain
distinct"; the example of `Size` and `Weight`).

- Patterns find the case by the matched type, in the checker, its coverage and the runtime. So two unions may share a case's name with
  different payloads, also when one is inside the other, and so may an error.

### Cases of two modules

`tags-shared-with-std`, `tags-of-two-modules`. Spec §11.5: a declaration without `pub`, or not imported, is not visible; "Two distinct declarations
with identical spelling and layout remain distinct".

- The linker writes a bare constructor as `Type.Case` when a type its module cannot mean has a case of that name (`modules/rename.blood`), so a
  program with a case `Passed` can import `std/test`. In a pattern whose matched type is unknown, the case in the module's scope is meant.
- Two unions of one module, or imported into one, still need `Type.Case` for a shared name.

### Cases and errors of two modules

`error-with-a-cases-name`, `error-of-the-importer`. Spec §11.5: declarations and imports are private by default; §2.3.3 ("The subject supplies a
pattern's family").

- With `error Empty` in the entry, a bare `Empty` in an imported module is that module's own case: the linker writes the case as `Type.Case` in
  expressions. For patterns it tells the checker which case and which error a name can mean in its module (`Program.shared`): the matched
  type decides, as in one file.

### Private types in structural implementations

`private-types-at-home`, `private-types-elsewhere`. Spec §5.6.3 ("A module can request a structural implementation for a type, error or effect that is
private to it, whether the module is run itself or imported").

- The linker says which declarations are private to which module (`Program.sealed`), and the module of a request decides. Others that hold such a
  value are refused, also for one inside a list or a public type.
- No other module's structural implementation takes a `pub opaque` type apart.

### Prelude names that another module declares

`prelude-hidden-elsewhere`, `prelude_names_of_the_entry`, `prelude-types-of-the-entry`. Spec §11.5 ("A declaration hides a prelude name in its own
module only").

- A declaration hides the prelude only in its own module. The entry's names are plain in the program, since a host calls and grants them.
  When a module uses the prelude's `File`, the entry's effect `File` gets the id of the entry, as in `File@main`. Its function
  `seconds` keeps its name, and the module's `seconds` becomes `#seconds`.
- That goes for the entry too, which can use the prelude without its names: `File.open` brings `PermissionDenied`, `Task.Delegate` brings
  `Abandoned`, and `for` asks the prelude's `Iterate`. Its own declarations of these get its id. An effect `Iterate` or `Reverse` always does, and so
  does a type `Float`, `List`, `Effect` or `Impl`.
- A type leaves the prelude's functions of its name alone: `Task.scope` with a `type Task` beside it, in every module.
- A type that no program can declare, as `String`, is reported where the entry declares it, not where another module uses it.
  `Option` and `Result` are such types unless the declaration says what they are already, as `type Option<T> = Some(T) | None`.
  With such a declaration a module has the prelude's type, whichever module it is.
- A type parameter can't be called as a built-in type either, as in `fn a<Int>(e: Int) -> Int { e }`.

## Requirements

### The transform of `Wait.Map`

`wait-map-transform-with-effects`. Spec §9.5.1: "`Map` offers its underlying request, then applies its pure transform"; §5.4 (purity: an
empty requirement row, and no ambient mutable state).

- The transform's row is bounded by `requires {}`, as for a parameter of type `fn(A) -> B requires {}`: an effect or a captured `mut`
  is an error. A handler inside the transform is fine.
- Why not add the requirements to `Effect.perform` instead: the request's type does not name them, and the transform runs after another
  handler of the same effect may have been installed.

## Errors that callers add

`caller-adds-errors`, `caller-adds-errors-refused`. Spec §12.13: "Match only the known constructors of an open row | Reject unless the tail is
provably empty"; §8.4 (remaining errors: a binding "has the error alternatives that no earlier unguarded arm fully covers"). Found by
[the search in matches/](../matches/README.md).

- The errors known where a `match` stands need not be all there are: after `let s = known ? { Err(A) } ?? { r }`, a caller's `r` brings more,
  and so does a loop that later assigns `s`. So whether `Err(_)` after `Err(A)` is unreachable is decided when the whole declaration is
  checked, and only for errors that no caller adds. An arm that uses a binding of the remaining errors limits what callers can pass to the
  errors known there, as an exhaustive `match` does.

## Capture and affine use

### Summaries of recursive functions

`summary-grows-each-round`, `summary-counts-each-call`. Spec §6.4 (summaries), no rule on their size.

- A returned tuple of two recursive calls doubles the summary each round. A summary keeps at most 4,096 nodes and 32 levels apart. Below that
  it knows the captured roots but no shape, which only makes the check stricter. A parameter kept twice for the same scope is recorded once.

### Chains of more than 12 functions

`summary-of-a-long-chain`. Spec §7 (a continuation is resumed at most once), §6.4.

- Summaries are made again until they no longer change, so what the last function of a chain does with a parameter reaches the first.

### Continuations given to `Task.scope` and to list functions

`continuation-moved-by-prelude`, `continuation-copied`. Spec §7: a continuation "may be resumed once or discarded. ... Copying it, resuming
it twice or using it after transfer is invalid."

- `Task.scope(f)` uses up what `f` captures. `List.map`, `List.each` and `for` give an item to one call of their callback, as an argument is
  given, so it is used up, and refused when the callback may use its parameter twice. What `List.get` returns is the item. A list holds a
  continuation once, so `[k, k]` is refused. An implementation's arguments may be used many times.
- A function that only gives a continuation back, by itself or in a closure, a tuple or a record, doesn't use it up: `let again = pass(k)` is like
  `let again = k`, and both names stand for the one right to resume.

### Values out of lists

`list-items-keep-captures`. Spec §6.4.1 ("Transitivity"), §6.4.2.

- An item that comes out of a list retains what the list retains, a partial application such as `List.map(_, f)` what it was given, and an
  item that the callback of `List.map` or `List.each` stores must outlive that place.

### Payloads of request patterns

`request-pattern-keeps-captures`. Spec §5.9.1 rule 2 ("Carry all reachable captures, borrows and ownership obligations into the value").

- The `x` that `F.Op(x)` binds retains what the description retains.

### Answers of `Wait.Map`

`wait-answer-keeps-captures`. Spec §9.5.1 ("Check retained values, captures and multiplicity throughout the request tree").

- Performing a request of `Wait` gives what the transform's result retains.

### Values that leave through a `boundary`

`cell-leaves-through-exit`. Spec §7.1, §6.4.2, §5.2.

- What an exit receives moves to the place of the `boundary` call and must be valid there. A closure over a `mut` of the callback isn't.

### Exits after their `boundary`

`exit-outlives-its-boundary`. Spec §7.1: "Reject storage beyond that lifetime".

- An exit is valid only inside its callback, also when that isn't written in the call: a function by its name, one in a variable or a
  list, `boundary` itself by another name, or a callback that a function hands on to `boundary`.

### Leaving what a child resumed

`exit-before-the-first-request`. Spec §7.1: "When a clause of the installed implementation can hand on its continuation, reject every transfer
from the body ... to a target outside the installation".

- The checker doesn't look at the order. An `exit` that comes before the first request, which the parent still runs, is refused too. A function
  that installs its parameter is fine by itself, and the call that gives it such an implementation decides.
- When that function is itself handed on, or is a closure and the parameter is of the function around it, the checker doesn't know what it
  installs. It refuses an exit from there when any implementation of that effect in the program can do this.

### Errors raised in the middle of a function

`error-raised-with-cell`. Spec §8.1 (evaluating an error raises it; payloads are "subject to the same lifetime, sharing and ownership checks
as a normal result"), §6.4.2 ("error paths").

- An error raised anywhere, not only in tail position, must be valid outside the nearest failure boundary, and is part of the result of that
  function or block.

### Implementations shared with forked tasks

`task-shares-installation`. Spec §9.2 ("Reject access from a child ... through a closure, handler or promoted cell").

- A `given` whose implementation has a `mut` is refused when a forked task can reach it: by performing its effect, an operation of an
  interface that the effect includes, or a clause that itself uses the implementation. A `Machine` of `std/machine` has such state too, and
  `given x as c` with a binding `x` is no way around it.

### Implementations that resume explicitly, and forked tasks

`task-uses-explicit-clauses`. Spec §9 ("it cannot resume through its parent's control target. ... Otherwise reject the fork").

- When each clause of an implementation takes its continuation or drops it, no task but the one that installs it can use it. The rules are those
  for one with a `mut`. With a clause among them that just answers, it's accepted, since a child may ask only that one. The run stops with
  `unsupported` when it asks another.

### Cells shared with forked tasks

`task-shares-cell`. Spec §9.2 ("A handler that captures an ordinary mutable variable inherits this restriction"), §9.4.2 ("A captured parent `mut` is
illegal"), §12.23.

- That goes for the callback written in `Fork(...)`, for one that a local function or the callback of `List.map` or `List.each` forks, for the
  values an implementation was configured with when forked tasks run its clauses, and for those of an implementation given to `actor`.

### Tasks that fork into their parent's scope

`task-forks-into-parent`, `task-forks-into-own-scope`. Spec §9 ("Only the task that opened a scope forks into it"), §12.

- A task that captures a scope of its parent is refused, as in `tasks.Fork(fn { tasks.Fork(work) })`. A closure that calls `Task.Fork` captures
  the scope around the closure. So an implementation that was configured with one can't serve other tasks, nor as an actor.

### Captures that got away

`captures-that-got-away`. Spec §6.4 ("Unknown contracts cannot justify an escape"), §6.4.1 (generic calls, mutation), §6.4.2 ("returns, stores,
callback retention, error paths, operation arguments"), §9 ("a short-lived default required by a child causes rejection"). Found by
[the search in lifetimes/](../lifetimes/README.md).

- A contract also says what a function gives to its callbacks, and each clause of an implementation has one. A handler that could give an
  argument back is taken to outlive everything. What a closure read from a cell includes what is stored there later. Requests by a
  description, an operation value or a partial application are checked like direct ones. A loop is followed until its cells hold nothing new.

### Requests that the language makes

`captures-the-language-gives-away`. Spec §2.2 (a `for` requests `Start(source)` and `Next(source, state)`), §2.3.11 (`"{value}"` asks
`Display.display`), §6.4.2.

- The value that a loop visits or a text shows is an argument of the implementation that is asked. Its contract says whether it keeps it, so a
  value that is only shown or visited is fine. Inside a generic function the caller decides. What `Start` and `Next` answer may retain the
  source.

### What a callback returns

`callback-results-that-get-away`, `callback-results-that-stay`. Spec §6.4.2 ("every reachable borrowed root must outlive the destination"), §6.4.1
(generic calls), §9.6 ("The value given to a resolver may not depend on any scope").

- The contract of a function also says where it puts what its arguments return, as in `fn keep(make) { kept = make() }`: in cells, handlers,
  answers of delegated tasks and forked tasks. A callback that returns plain data is fine.

### Tasks that outlive an actor

`task-outlives-actor`. Spec §9.4.2 ("The forwarding capability remains scoped under §9"), §12.23 ("Fork into a scope that outlives the actor": "Reject
capture of the scoped forwarding capability").

- A task that uses the actor is refused when its scope is around the actor, as it is for a `given`:
  `actor(counting(1), fn { tasks.Fork(fn { Counter.Next }) })`. How the tasks take turns decides nothing, so this also goes for one that is
  joined inside.

### Functions stored in a cell after a closure calls them

`cell-called-later`. Spec §6.4.1 ("Mutation. ... Reads include every possible retained root").

- A closure that calls the function in a cell gives its values to whatever is ever stored there, also after the closure is made.

### Tasks that share state through a function

`task-shares-through-a-function`. Spec §9.2 ("Reject access from a child ... through a closure, handler or promoted cell"), §9 ("A child may capture a
capability only if it permits sharing and remains valid for the entire owning task scope. Apply this check to explicit references and inherited
defaults"), §6.4 (summaries of functions).

- The contract of a function says which installations it has around a callback, as in `fn around(f) { f() given Counting(1) }`, and which
  parameters it installs around tasks, as in `fn install(source: Impl<Counter>) { work() given source() }`. The call decides, since only there
  it's known what the callback forks and whether the implementation has state. `install(one)` stays right when `one` has none.

### Callbacks that are given themselves

`callbacks-given-themselves`. Spec §6.4.2 ("callback retention"), §6.4 ("Unknown contracts cannot justify an escape"), §6.4.1 (generic calls).

- The contract of a function also says when a callback is given itself, as in `selfish(k) { k(fn { k(fn { 1 }) }) }`. It says what a callback is
  given when the callback's type is declared, such as `fn(fn() -> Int) -> Int`. That type only tells that the result holds nothing. What a
  function gives its callbacks stays known when it is an item, an argument or a partial application.

### Numbers that leave

`numbers-leave`. Spec §6.3 (owned data may outlive the installation), §6.4.1 ("Projecting an owned field can yield an empty set even when another
field borrows a resource").

- A value whose type is plain data, with no function, reference or error inside, retains nothing, also when it came out of a list or a generic
  function together with a capture.

### Requests of a generic effect in callbacks of the language

`generic-effect-in-a-callback`, `generic-effects-in-a-task`. Spec §5.6.1 (a requirement is identified by its instantiated effect type), §9.4.2.

- Requests in the callback of `Task.scope`, `Fork`, `bracket` or `actor` are resolved where the call is, like those of any closure that is
  called, so two stores of different types stay apart. A request in an actor's callback for another instance than the actor's is refused, and
  so is one in `bracket` that a nearer installation hides, since the evidence can't be routed there yet.

### What an implementation without a name needs

`implementation-needs-an-effect`, `implementation-has-what-it-needs`. Spec §5.6.2 ("The header declares what the implementation needs").

- When `impl Greet { ... }` performs `Log` and its header doesn't list it, the implementation is refused at the request, with the clause to
  write: a program that uses `Greet` wouldn't show that it needs `Log`. An implementation with a name still infers its needs, since the
  `given` that installs it shows them.

### Requests that don't say which actor

`generic-actor`, `generic-actor-refused`. Spec §5.6.1 (arguments that inference leaves open), §9.4.2.

- In `actor(PileOf([x]), fn { Pile.Count })` the request goes to the actor when its type can be the actor's, as it does under a `given`.

### Closures after the values they are for

`closure-parameters`, `closure-parameters-refused`. The spec has no rule on the order of inference.

- Plain values before a closure decide the types that they share with it: `twice("ha", fn(s) { "{s}{s}" })` knows that `s` is a `String`. When a
  type is known only later, the interpolation is looked at again at the end of the group.

### Implementation expressions and what is around them

`implementation-uses-an-installation`, `implementation-assigns-outside`. Spec §6.1.5 (implementation expressions), §12.17 ("Capture lexical inputs").

- A `c` from around the implementation keeps its effect inside the clauses (`c.Next`, `work() given c`), unless the effect has type parameters.
  A clause that assigns a `mut` from around it gives one error.

## Declarations

### Parameters of an alias spelled like those of the function that names it

`alias-parameters`, `alias-parameters-refused`. Spec §2.3.3: "Resolve transparent aliases, substitute type arguments".

- The body of an alias sees the alias's parameters only. With `type Pair<A> = { first: A, all: List<A> }`, `Pair<B>` in `fn two<A, B>` is
  `{ first: B, all: List<B> }`.
- The requirement of a function type in an operation that comes with `..Base<Y, X>` is substituted too: `fn(X) -> Y requires Store<X>` becomes
  `fn(Y) -> X requires Store<Y>`.

### A type with the name of an effect or an error

`type-with-an-effects-name`. The spec does not say whether they can share a name.

- The checker refuses it, at the type. Otherwise `Log.Entry` would have two meanings. Types and effects of two modules can share a name.

## Not checked

- An implementation that a handler answers with, as in `work() given Pool.Get`, may have state, which its type `Impl<Counter>` does not say. Forked tasks may
  share it (§9.2). Nothing at the call tells what the handler gives.
- A clause of an actor's implementation can ask an implementation around the actor that resumes explicitly (§9). The run stops with
  `unsupported` then.
