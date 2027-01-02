<!-- spec-nav:start -->
[Index](README.md) · Previous: [11. Library and DSL boundary](11-library-and-dsl.md) · Next: [12. Acceptance examples: base cases](12a-acceptance-basic.md)
<!-- spec-nav:end -->

### 11.5 Static modules

**Core.** One source file defines one module. Its logical path comes from the host.
The host resolves the entry module and its transitive imports to a fixed graph before
checking the program. A path can name source, a compiled module or a typed native
interface. Package discovery, version selection and physical locations belong to tooling
and the host. Reject unresolved paths and, in this revision, import cycles. Mutually
recursive functions in one module remain legal. The path `std` and the paths under `std/`
are reserved for the standard library: the implementation supplies them in every host, the
host is never asked for one and cannot replace one, and a `std/` path the library lacks is
unresolved. So is a path that starts with `std.`, which would read like one of them.
The canonical implementations a `std/` module declares (for example `std/iterate`'s
`Iterate` evidence for its views, §2.2) take part in §5.6 selection wherever the module
is imported, like any module's; its opaque types are owned by the module, so no other
module can implement their interfaces.

```telos
// counters.telos
pub effect Counter =
    | Next -> Int

pub fn pair() {
    (Counter.Next, Counter.Next)
}
```

```telos
// counters/local.telos
import counters {Counter}

pub impl CountingFrom(start: Int) for Counter {
    mut current = start

    Next => {
        let value = current
        current += 1
        value
    }
}
```

```telos
// main.telos
import counters
import counters/local as local_counter

fn main() {
    counters.pair() given local_counter.CountingFrom(10)
}
```

Each call of `main` returns `(10, 11)`. Importing the installer allocates no counter.
The scoped call initializes one counter for both requests (§6).

#### The main file

**Core.** The main file is the entry module: the one a program starts from. How it is
started decides that. Neither its name nor a function called `main` does, and a module
cannot declare it. A command's main file is the file it is given, a test runner's is each
test file, and an interactive session's is what has been entered so far. Compiling a
program settles it. The same module is not the main file of a program that imports it.

The main file can replace the canonical implementation of an effect without type
parameters (§5.6.3). The replacement applies in every module of the graph, so a module
that is checked or run on its own keeps the implementation it imports.

```telos
// clock.telos
pub effect Clock =
    | Now -> Int

impl Clock {
    Now => 1000
}
```

```telos
// report.telos
import clock {Clock}

pub fn stamp() {
    Clock.Now
}
```

```telos
// app.telos
import clock {Clock}
import report

impl Clock {
    Now => 12
}

fn main() {
    report.stamp()
}
```

With `app` as the main file, `main` returns `12`. With `report` as the main file, `stamp`
returns `1000`. A program that imports `app` is rejected, because `app` declares a
canonical implementation of an effect it doesn't own.

#### The version of a file

**Core.** A comment `// @version` above the first import and declaration names the version of
the syntax that a file is written in. A version has the date of the change that made it, as
`YYYY-MM-DD`. A second version of the same day has `.1` after the date, a third `.2`, and so on.
The first version is `2026-12-30`, the syntax of this document, and a file without the comment is
of that version in every later implementation too.

A file can name any date. It means the first version of that day, or the newest version before it
when the day has none. A date with a number means exactly the version of that name.

```telos
// @version 2026-12-30

import std/list {sort_by}
```

Only a change that would refuse a valid file, or read it as something else, makes a new version;
an addition to the syntax doesn't. The version says how one file is read and nothing about what
it does: the modules of a program can be of different versions, and a value, a type and a
compiled artifact have none.

An implementation says up to which day it knows the versions, the same day whenever it runs. It
refuses a later date, a date before the first version and a number that no version has, before
anything else in the file can be an error. A line comment above the first import and declaration
whose text starts with `@` is for the implementation, so another name than `version`, a second
`@version` and a version that isn't a date are errors as well. Anywhere else such a comment is an
ordinary one.

#### Names and visibility

**Proposed syntax.** An import has two forms. A qualified import binds one name for the
module. A selective import binds only the listed public names, and no name for the module.
The following alternatives each bring the same installer into reach.

```telos
import counters/local // local.CountingFrom
import counters/local as provider // provider.CountingFrom
import counters/local {CountingFrom} // CountingFrom
```

The path is one text on the line of the `import`. It ends before the first white space or
`{`, so a URL needs nothing special and a `//` inside it starts no comment. A path that holds
white space, a quote or a `{`, or starts with `//`, is written as a string literal, with the
escapes of one and without interpolation. Telos gives the text to the host as it is and
attaches no meaning to its slashes, dots or scheme. Whether two texts lead to one module is
the host's answer.

```telos
import https://example.com/geo.telos // geo.area
import https://example.com/geo?v=2 as latest // latest.area
import "my shapes/circle" {area} // area
```

A qualified import takes its name from `as`. Without one, the name is what follows the last
`/` or `.` of the path, after a final `.telos` is dropped. That must be a lower-case
identifier that isn't a keyword, and a path with a `?` or a `#` gives no name. Reject an
import that needs an `as` and has none. A selective import never needs one. Reject an `as`
beside a list.

| Path | Name |
| --- | --- |
| `std/list`, `geo.list`, `../list`, `https://example.com/list.telos` | `list` |
| `https://example.com/list/`, `..`, `list?v=2`, `list@1.2`, `my-list`, `List` | needs `as` |

**The older spelling.** Programs from before this rule write a dot before the list,
`import counters/local.{CountingFrom}`. Accept that spelling with the same meaning. A
formatter should write the newer one. A single `.` right before the `{` is therefore never
part of a path.

The path `std` names the whole standard library as one module, with each `std/NAME` as its
member `NAME`. A program then writes `std.list.map`, and `std.json.Json` in a type.

```telos
import std

fn main() {
    [3, 1, 2] |> std.list.length
}
```

An import of `std` brings into the graph only the standard modules that the file names: the
members in its list, or those the file writes after the import's name and a dot. So it takes
part in §5.6 selection, and costs, what imports of those modules would. A `pub import std`
gives other modules every member. It brings the ones that any file of the graph writes after
a dot.

Declarations and imports are private by default. Prefix a declaration with `pub` to
export it. A re-export such as `pub import counters/local {CountingFrom}` also binds
the name locally. A public qualified import exports its qualifier. Reject wildcard
imports, missing or private members and conflicting bindings. A directory grants no
special access to its descendants. A host may designate a private entry function such
as `main` in the entry module.

A name that a module defines never changes what that name means in another module. A
declaration hides a name of the prelude in its own module only, and the entry module is
no exception: its `seconds` or `File` leaves those of the modules it imports alone.

A public transparent type exposes its definition, including its constructors. Use
`pub opaque type UserId = UserId(String)` to export a nominal type while reserving
construction, representation access and pattern matching to its defining module.
A public contract must be expressible through public types and interfaces. Reject a
private type leaking through an inferred signature. A public opaque type may hide a
private representation.

#### Evaluation and separate checking

**Core.** Importing never executes script code, installs an implementation or grants
a capability. Module scope admits imports, declarations and immutable constants.
Reject top-level statements, `mut` and initializers that run arbitrary computations.
In this revision a module-level `let` may bind literals, immutable aggregates of
constants, references to constants, functions and installer values, including the
implementation expressions of §6.1. Reject cyclic constant evaluation. Function and
installer bodies remain unevaluated until called or installed respectively.

```telos
let limit = 5
pub let greetings = ["hello", "hi"]

// The machine of a gate, with a name.
let turnstile = Machine<Gate>(Locked) |state, request| {
    match (state, request) {
        (_, Gate.Ticket) => (Open, ())
        (Open, Gate.Pass) => (Locked, true)
        (Locked, Gate.Pass) => (Locked, false)
    }
}
```

A module-level `let` has a lowercase name, not a pattern, and may have a type. Its value is one of these:

- a number, also with a `-` in front, a string without interpolation, `true`, `false` or `()`
- a tuple, list, record or range of constants, a record with the fields of another constant (`..base`), or a constructor
  with constant arguments, such as `Some(1)`
- the name of a constant, function, constructor or implementation, or a constructor under its type
- a closure or an implementation expression
- an implementation with constant arguments, such as `Machine<Gate>(Locked) |state, request| { ... }`

Reject everything else: a call of a function, an operator, an interpolated string, a spread in a list, a field of a record,
control flow, a block, partial application, the name of an effect, a request, a failure and `given`. A function without parameters is the way
to name what has to be worked out.

1. Constants, like functions, can be used before their declaration and in every function of the module. A constant whose value
   needs itself is a cycle. A closure can name itself, since its body runs later.
2. A constant has a generalized type, as a function has: `let first = None` can be used at several types.
   One that is passed as a generic function (§5.10) needs that type written:
   `let same: fn<A>(A) -> A = fn(x) { x }`.
3. `pub let` exports a constant. A host can't read one. If it's an implementation, a host can call its operations (§6.1.9).
4. An implementation is installed at each `given`, so two uses of `turnstile` have a state each.

Export inferred contracts (§5), including error and requirement rows, capture and
ownership summaries, installer prerequisites and canonical evidence. Recheck affected
callers when a contract changes. An alias or re-export preserves the defining identity
of every type, constructor, error, effect and operation. Two distinct declarations with
identical spelling and layout remain distinct.

A named `pub impl` exports an ordinary installer. Its name has no role in automatic
selection. Unnamed module-level implementations participate in §5.6 selection across
the static dependency graph without a name import. Enforce ownership and coherence
when linking. Preserve choices already made in checked bodies, apart from the
replacements of the main file. A transparent alias
for a structural record does not confer nominal ownership.

### 11.6 Dynamic loading

**Core.** Dynamic loading is an ordinary generic effect. A program can request a
known module on demand or supply a path determined at runtime. In either case the
caller specifies a statically checked value contract. The host decides which artifacts
it will supply. A scoped implementation can instead supply a fixture.

**Proposed library interface** in `std/module`:

```telos
pub error LoadError(path: String, reason: String)

pub effect Module<T> =
    | Load(path: String) -> Result<T, LoadError>
```

```telos
import std/module {Module, LoadError}

type Plugin = {
    name: String,
    transform: fn(String) -> String requires {}
}

fn apply(path: String, input: String) -> Result<String, LoadError> requires Module<Plugin> {
    let plugin: Plugin = Module.Load(path)!
    plugin.transform(input)
}
```

The expected success type selects `Module<Plugin>` under ordinary generic inference.
Reject an ambiguous request. Postfix `!` propagates a load failure (§8). A literal path
uses the same effect and checks. Tooling may derive the expected record from a known
interface and defer fetching the code. No dynamic request introduces lexical names,
types or canonical candidates into its caller.

#### Checking exports

**Proposed.** For a record contract, project the requested fields from public value
exports by name. Ignore additional exports. For a direct installer contract, use
the public value named `Install`. A record can select other names or several installers.

```telos
import std/module {Module, LoadError}
import counters {Counter, pair}

fn sample(path: String) -> Result<(Int, Int), LoadError> requires Module<Impl<Int, Counter>> {
    let provider: Impl<Int, Counter> = Module.Load(path)!
    pair() given provider(10)
}
```

A module can satisfy this request with `pub impl Install(start: Int) for Counter`
using the body of `CountingFrom` above. Loading yields the installer. Only `given`
runs setup. If setup or a clause needs `Logger`, the requested contract must allow
it, for example `Impl<Int, Counter requires Logger>`. Installing that value leaves
`Logger` outstanding unless supplied locally.

Before exposing any value, the loader must verify the artifact and its dependencies
against the requested contract and host policy. Use the same compatibility checks
as for a statically typed value, including nominal identities, function requirements,
installer answers and failures, captured capabilities, lifetimes and sharing rules.
A function with an empty requirement row can still retain restricted authority (§5.4).
The host must have enough type information to perform these checks. Reject unverifiable
exports. Never cast on the strength of a path or field name.

Missing modules, denied loads, invalid artifacts and incompatible exports return
`Err(LoadError(...))` without exposing partial results. Cancellation and defects retain
their ordinary semantics. Check canonical coherence within the loaded graph and at
shared interfaces. Reject incompatible evidence. Loading cannot change resolution in
previously checked code.

#### Replay and lifetime

Keep code and its checked dependencies available while any returned value or suspended
execution refers to them. Caching code never shares fresh installation state. For durable
host loads (§10), record the request, contract and outcome. Pin the exact successful
artifact, dependency graph and binding versions so replay can reconstruct the values.
Replay failures as recorded. If pinned code cannot be recovered, stop recovery instead
of resolving the path to newer code. A host unable to guarantee recovery must decline
the durable load before exposing values.

**Open.** The binary interface format, artifact transport and cache eviction policy
are host implementation choices. This revision specifies no runtime type reflection
or general first-class module type.

<!-- spec-nav:start -->
[Index](README.md) · Previous: [11. Library and DSL boundary](11-library-and-dsl.md) · Next: [12. Acceptance examples: base cases](12a-acceptance-basic.md)
<!-- spec-nav:end -->
