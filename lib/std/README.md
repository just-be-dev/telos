# The Telos standard library

Small modules written in Telos itself, for the everyday gaps between the language and
the prelude. Each file is one module (spec §11.5) whose logical path is `std/NAME`:

```telos
import std/list
import std/iterate {first}

fn main() {
    let ordered = list.sort_by([3, 1, 2], fn(a: Int, b: Int) {
        a > b
    })
    first(ordered) ?? 0 // 3
}
```

`import std` reaches all of them at once, as `std.list.sort_by(...)` and `std.iterate.first(...)`.
Only the modules that the file names are loaded, so it checks as fast and compiles as small as the
separate imports. It also leaves the short names free: a variable called `list` hides `list.map`,
and not `std.list.map`.

`telos doc` prints all of this in a terminal: `telos doc std/list` a module, `telos doc list.sort_by` one function and
`telos doc -k "sort list"` whatever is about that. It shows the comment above each declaration, so a new one needs a comment.

Nothing here is ambient: a program sees a module only by importing it. There is no
prelude extension, no host code and no I/O. Every function is ordinary Telos built on
the language and the existing prelude (`List.get`, `List.filled`, `List.length`, `for`,
`match`, interpolation).

**Loading.** These files are compiled into the runtime
(`blood/modules/std_sources.blood`), so `import std/...` works the same in every host: `telos run` and
`telos check` from any directory, the Wasm module through `loadModules` and
`loadModulesSync`, and the REPL. A host is never asked for a `std/` path and cannot
replace one; a `std/` path that is not here is `unresolved-module`. `telos --version`
names the library version (`std 0.4.0`), and the Wasm module lists the bundled sources
(`standardLibrary()` in JS, the `std` operation in the ABI). `mise run std:test`
checks every module and runs the tests in `test/std` and the examples in
`examples/std` through both the native CLI and the Wasm module.

## Conventions

- **Subject first, callback last.** `items |> list.prepend(x)` puts `x` at
  the front. `items |> iterate.fold(0, add)` calls `add(accumulator, item)`.
  Constructors such as `list.filled(count, item)` follow the prelude.
- **Values in, values out.** Arguments are never changed; functions that build lists
  return new ones (spec §2 value semantics).
- **Fallback arguments are eager.** `option.unwrap_or(o, load())`,
  `option.or(o, lookup())` and `result.unwrap_or(r, load())` evaluate both
  arguments before the call. To defer work, use `o ?? load()`,
  `option.or_else(o, lookup)` or a `match` on `r` with `Err(_) => load()`.
- **Callbacks keep their effects.** For an immediate callback of type
  `fn(A) -> B requires R`, the call requires `R`. For a lazy `iterate.map` or
  `iterate.filter` the traversal supplies `R` each time it runs. Each
  function says when and how often it calls a callback, and none is called more
  than documented (`option.unwrap_or_else` only for `None`, `list.partition` once
  per item in order, `traverse` stops at the first failure).
- **Map preserves the callback's whole answer.** `option.map(Some(1), f)` where `f`
  returns `Result<B, E>` gives `Some(Ok(..))` or `Some(Err(..))`; nothing
  propagates out of the combinator (spec §5.8.1). Use `traverse` to stop at the
  first failure, or `!` inside the callback's own function.
- **Expected errors are typed.** `int.pow` returns `Result<Int, NegativeExponent>`.
  Misuse that the prelude already treats as a defect (division by zero, a negative
  count) stays that defect.
- **Prefer the language.** `?`, `!` and `match` come first; these functions
  name what is awkward to say with them.

## API

`A?` is `Option<A>`. Rows (`requires R`) are omitted where a function takes no
callback.

### `std/equal` and `std/display`

`Equal<T>` is what `==` asks of a type that isn't the language's own, and
`Display<T>` is what `"{value}"` asks (spec §2.3.11). Records, lists, options,
tuples, results and unions have both already. Write an implementation for a
union to compare it or show it in your own way.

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

impl Redacted for Display<Money> {
    display(m) => "hidden"
}

fn main() requires {} {
    let a = { paid: Money(1200, "lunch") }
    let b = { paid: Money(1200, "refund") }
    (a == b, "{a}", "{a}" given Redacted)
}
```

This returns `true`, `{paid: $12}` and `{paid: hidden}`. A `Display` can be
given for part of a program and can require effects. An `Equal` can't: a type has
one, which only computes, so that `==` means the same everywhere. You don't need
an import to use the operators, only to name `Equal` or `Display`. The module that
declares a type implements them for it, and your main file can add one for a type
that has none, but never replace one.

`equal(a, b)` and `display(value)` do the same as functions, to pass as values.

| Type | Equality | Display |
| --- | --- | --- |
| `Int`, `Float`, `Bool`, `String` | Primitive `==` | Interpolation, with strings left unquoted |
| `Unit` | Always equal | `()` |
| Options | Same case and equal contents | `Some(1)`, `None` |
| Lists | Same length and equal elements in order | `[1, 2]` |
| Tuples of two to four | Compare by position | `(1, two)` |
| Records | Compare corresponding fields | Fields in label order, e.g. `{a: 1, b: two}` |
| Tagged unions | Same tag and equal payload | Tag around the normalized payload, e.g. `Data(1)`, `End(())`, `Move((2, hi))` |

The row pattern presents zero arguments as unit and multiple arguments
as a tuple. Display text can be ambiguous and is intended for people.
Every alternative needs an implementation for its payload, even when the
current value has a different tag. See [the example](../../examples/std/equal-display.telos).

**Recursive values.** Both modules work on recursive and mutually recursive
unions. For example, the list in this tree uses the same display implementation
for every level, including any scoped choices for its leaves.

```telos
type Tree<T> = Leaf(T) | Node(List<Tree<T>>)

fn main() requires {} {
    let tree = Node([Leaf(1), Node([Leaf(2)])])
    ("{tree}", tree == Node([]))
}
```

**Limits.** Tuple arities need individual implementations. Functions have
no default equality or display. Derivation rejects growing type arguments
such as `type Grow<T> = End(T) | More(Grow<List<T>>)` when the instance
is requested. An unused definition does not prevent importing either module.

### `std/json`

JSON text as values of your own types, for JSON that Telos didn't write: an API's answer, a webhook, a settings file.

```telos
import std/json
import std/json {Invalid}

type User = { id: Int, name: String, site: String? }

fn user(body: String) -> Result<User, Invalid> requires {} {
    json.parse(body)
}

fn main() requires {} {
    let good = user("\{\"id\": 7, \"name\": \"Ada\", \"admin\": true}")
    let bad = user("\{\"id\": \"7\", \"name\": \"Ada\"}")
    // (Ok({ id: 7, name: "Ada", site: None }), Err(Invalid("id", "expected an integer, found a string")))
    (good, bad)
}
```

| Name | Type | Notes |
| --- | --- | --- |
| `parse(body)` | `fn(String) -> Result<T, Invalid> requires Shape<T>` | the type that is expected decides what the JSON must look like |
| `print(value)` | `fn(T) -> String requires Shape<T>` | on one line, without spaces |
| `decode(json)`, `encode(value)` | `fn(Json) -> Result<T, Invalid>`, `fn(T) -> Json` | the same from and to a `Json` value |
| `Shape<T>.Schema(depth)` | `Json` | JSON Schema for a `T`, down to `depth` levels. Below that anything fits |
| `Invalid(at, reason)` | | `at` is where it went wrong, like `users[3].id` |

**`std/json` or `std/codec`.** Use `std/json` for JSON that someone else decides about. It skips what you didn't ask for. Use
[`std/codec`](#stdcodec) when both sides are Telos: every value has one form there, and anything else is refused.

| Telos value | JSON |
| --- | --- |
| Record | an object. Fields that the type doesn't have are skipped, and the last of two with the same name counts |
| `T?` | `null`, or in a record no field at all. `None` is left out when it's written. In a `T??`, `null` is `Some(None)` |
| `Int`, `Float` | a number. `20.0` is an `Int` too, and `20` a `Float` |
| `List<T>` | an array |
| Pair or triple | an array, which may have more items |
| `()` | anything, or nothing |
| `Entries<T>` | an object with any names, as `Entries([(name, value), ..])` |
| `Json` | anything, as it is |
| `Instant` of `std/time` | `"2011-04-22T13:33:48Z"` |
| Union | what its `Cases` says, below |

**Unions.** JSON has many ways to say which case it is, so each union says its own. `Cases` gets the name of a case and answers
what it looks like:

```telos
import std/json
import std/json {Cases, Field, Invalid, Json, Otherwise, Word, snake}

type State = Open | Closed

// "open" and "closed"
impl Cases<State> {
    Tag(case) => Word(snake(case))
}

type Block =
    | Words({ text: String })
    | ToolUse({ id: String, name: String, input: Json })
    | Unknown(Json)

// {"type": "text", "text": ".."}, {"type": "tool_use", "id": ..}, and any other
impl Cases<Block> {
    Tag(case) => match case {
        "Words" => Field("type", "text")
        "Unknown" => Otherwise
        _ => Field("type", snake(case))
    }
}

fn blocks(body: String) -> Result<List<Block>, Invalid> requires {} {
    json.parse(body)
}
```

| Tag | The case is | Its payload |
| --- | --- | --- |
| `Word("open")` | the text `"open"` | none |
| `Field("type", "text")` | an object whose `type` is `"text"` | a record, whose fields are in the same object |
| `Beside("type", "push", "data")` | an object whose `type` is `"push"` | the field `data` |
| `Bare` | whatever its payload fits, in the order of the cases' names | the JSON itself |
| `Otherwise` | what no other case is | the JSON itself |

Without an `Otherwise`, a case that the service adds later is an `Invalid`. With one it goes there. JSON that has the name of a case but
not its payload is always an `Invalid`.

**Names.** A record's fields have the same names in JSON. `json.parse(body) given CamelCase` reads `file_count` from `fileCount`, in
records inside records too. For a name that follows no rule, write an implementation of your own:

```telos
import std/json
import std/json {Invalid, Names, camel}

type Package = { dist_tags: { latest: String }, file_count: Int? }

impl Npm for Names {
    Name(field) => field == "dist_tags" ? "dist-tags" ?? camel(field)
}

fn package(body: String) -> Result<Package, Invalid> requires {} {
    json.parse(body) given Npm
}
```

**Defaults and checks.** A type of your own can have its own `Shape`. `Missing` is the value of a field that isn't there, and `None`
makes the field required.

```telos
import std/json
import std/json {Integer, Invalid, Object, Shape, Text}

type Retries = Retries(Int)

impl Shape<Retries> {
    Decode(from) => match json.decode(from)! {
        n ?> n > 0 => Retries(n)
        _ => Invalid("", "expected a positive number")
    }
    Missing => Retries(3)
    Encode(Retries(n)) => Integer(n)
    Schema(depth) => Object([("type", Text("integer")), ("minimum", Integer(1))])
}

type Settings = { url: String, retries: Retries }

fn settings(body: String) -> Result<Settings, Invalid> requires {} {
    json.parse(body)
}
```

**The text.** `parse` takes what JavaScript's `JSON.parse` takes, apart from these:

- More than 500 levels of arrays and objects, a number of more than 4000 digits in a row, or one too large for a `Float` is an
  `Invalid`.
- A `\uD83D` without its other half becomes `�`, since a `String` holds whole characters.
- An `Int` keeps every digit, also past 2^53. `9007199254740993`, `9007199254740993.0` and `9007199254740993e0` give the
  same `Int`. A fraction like `1.00000000000000001` is an `Invalid`, even though it rounds to `1.0` as a `Float`.

If you match on `Json` itself, handle `Decimal(n, power)` as well as `Integer` and `Real`. It means `n` times ten to the power
`power`. The parser keeps those digits when rounding to a `Real` would change an integer or make a fraction look whole.
Use `json.decode` to read it as an `Int` or a `Float`. Pass the original text to `json.parse`: a host that has already
rounded the number cannot recover the digits.

`Json` holds the entries of an object in order, also two with the same name. See [an example](../../examples/std/issues.telos) that reads
GitHub's issues and their events.

### `std/codec`

`Codec<T>` writes a value as `Json` and reads it back, for two sides that are both Telos. `std/remote`, `std/cache` and `std/protocol` use
it. A host turns the `Json` into text, or `json.print` and `json.parse` do. A host that does it keeps duplicate names in an
`Object`, so that the decoder can refuse them.

```telos
import std/json {Object, Text, Integer}
import std/codec {Codec, DecodeError, decode, encode}

type User = { id: Int, name: String }

fn main() requires {} {
    let wire = Object([("name", Text("Ada")), ("id", Integer(7))])
    let user: Result<User, DecodeError> = decode(wire)
    (user, encode({ name: "Ada", id: 7 }))
}
```

`encode(value)` selects `Codec<T>` from the input. For `decode(wire)`, the
expected result type determines `T`. Each codec provides three operations.

```telos
pub effect Codec<T> =
    | encode(value: T) -> Json
    | decode(value: Json) -> Result<T, DecodeError>
    | schema(depth: Int) -> Schema
```

| Telos value | JSON value | Schema |
| --- | --- | --- |
| `()` | `Null` | `SNull` |
| `Bool`, `String` | `Boolean(b)`, `Text(s)` | `SBool`, `SString` |
| `Int`, `Float` | `Integer(i)`, `Real(f)` | `SInt`, `SFloat` |
| `None`, `Some(x)` | Empty or single-element array | `SOption(item)` |
| `List<T>` | Array in list order | `SList(item)` |
| Pair or triple | Fixed-length array | `STuple(items)` |
| Record | Object with exactly the declared fields | `SObject(fields)` |
| Tagged union | One property named for the tag, containing its encoded payload | `SUnion(tags)` |
| `Result` | One property: `Ok` with the value, or `Err` with the error as a tagged union | `SUnion([("Err", SUnion(errors)), ("Ok", value)])` |

The current runtime supports arbitrary-precision integers and finite binary64
floats. A `Float` decodes from `Integer(3)` too, as `3.0`, since JSON has one kind of
number and JavaScript writes `3.0` as `3`. An integer past 2^53 gives the nearest `Float`,
as `Float.from` does, and one too large for any is a `DecodeError`. An `Int` decodes only
from an `Integer`, never from a `Real`, not even `Real(3.0)`. A host using JS
numbers for integers risks losing precision outside ±9,007,199,254,740,991.
Preserve the numeric kind and exact integer value at the boundary.

Records encode in label order and accept any input order. Missing, duplicate
and extra properties fail. An optional field is still required, with `[]`
for absence. This keeps `None`, `Some(())` and `Some(None)` distinct.
A nullary tag carries null, and a multi-argument tag carries a tuple.
Unknown tags and invalid payloads return `Err(DecodeError(...))`.

A result is a tagged union of `Ok` and `Err`, so a failure can be told from a value
without knowing the type. Inside `Err`, the error is a tagged union of its own. For
`Result<Int, Missing | Gone>` with `error Missing(id: Int)` and `error Gone`:

| Value | JSON |
| --- | --- |
| `Ok(1)` | `{"Ok": 1}` |
| `Err(Missing(7))` | `{"Err": {"Missing": 7}}` |
| `Err(Gone)` | `{"Err": {"Gone": null}}` |

Each layer of a result in a result has its own mark: `Ok(Err(Gone))` is
`{"Ok": {"Err": {"Gone": null}}}`. The decoder rejects an error without its `Err`, an
object with both properties, and an error that is not declared. A `Result<A, Never>` has no `Err`. Two errors with the same name from different modules cannot share a
result here. The same derivation gives results `std/equal` and `std/display`.

Ask a named requirement `c: Codec<T>` for `c.schema(4)` to expand four
container levels. The limit applies only to the schema. A remaining container
becomes `Truncated`, which means more detail is needed. Treat it as incomplete
when exporting a contract. The schema is a Telos description, independent of
any provider's schema dialect. For a custom wire format use a scoped
implementation with matching encode, decode and schema operations. See the
[recursive and scoped codec tests](../../test/std/codec.telos).

There are no default codecs for functions, live capabilities, or tuples
larger than triples. A module can supply an explicit implementation for an
opaque type without exposing its constructors.

### `std/protocol`

The base case `impl Protocol<{}>` describes an interface with no operations. In `Codec<{}>`, the same braces describe a record with no fields.

A requirement `p: Protocol<Workspace>` exposes two operations.

- `p.catalog(depth)` returns an ordered list of operation names, argument
  object schemas and answer schemas. Positional arguments use `arg0`,
  `arg1` and so on. An operation without arguments takes an empty object.
- `p.request(name, arguments)` validates the name and arguments, then returns
  a `Result<Effect<Workspace>, DecodeError>`. The caller can inspect the
  request without an installed workspace.

The interface scopes the names. A shared inherited operation occurs once.
Conflicting wire names are rejected during interface inclusion. Public
interfaces cannot include private parents. Every operation must have codecs
for its arguments and answer.

`perform_encoded(request)` dispatches under the original interface requirement
and encodes the selected operation's answer. Keep custom codec installations
in scope for discovery, construction and execution. A request does not carry
a live handler or capture the codecs that decoded it.

Run `telos run examples/std/provider.telos` for a [scripted provider
exchange](../../examples/std/provider.telos) that installs the workspace only
around dispatch.

### `std/remote`

Use an effect whose implementation runs in another program, such as a browser page and
its server. The calling side answers each operation with a call, and the other side
performs it with `std/protocol`. [The example](../../examples/std/remote.telos) has both, joined
in one program by a loopback.

```telos
import std/remote {Unreachable, Wire, receive, send}

effect Visits = Count(page: String) -> Int

impl Remote for Visits {
    Count(page), resume => match receive(send("visits", Effect<Visits>.Count(page))) {
        Ok(n) => resume(n)
        Err(e) => Err(e)
    }
    return(value) => Ok(value)
}

fn banner() -> String requires Visits {
    let n = Visits.Count("home")
    "{n} visits so far"
}

fn main() -> Result<String, Unreachable> requires Wire {
    banner() given Remote
}
```

| Name | Type | Notes |
| --- | --- | --- |
| `Wire.Call(operation, arguments)` | `fn(String, Json) -> Result<Json, Unreachable>` | `operation` is `visits.Count`, with the name that `send` got. Answered by the host, or by an implementation in a test |
| `send(name, request)` | `fn(String, Effect<F>) -> Result<Json, Unreachable> requires { Wire, Outgoing<F> }` | arguments travel as an object of their names; `Outgoing<F>` is derived when every argument has a codec |
| `described(request)` | `fn(Effect<F>) -> (String, Json) requires Outgoing<F>` | the operation's own name, and its arguments as `send` would send them |
| `receive(reply)` | `fn(Result<Json, Unreachable>) -> Result<A, Unreachable> requires Codec<A>` | an answer that does not decode is `Unreachable` too |

`banner` doesn't know that `Visits` is remote. A call that fails or an answer that doesn't
decode ends it at that request, and `Remote` returns `Err(Unreachable(reason))`. An
operation's own errors are different: they are part of its answer, so `resume` hands
them to the caller's code.

**A name for each effect.** Effects that share a `Wire` need a name each, or the other side can't
tell their operations apart. It reads the name in front of the dot and picks the effect by it:

```telos
import std/codec {DecodeError}
import std/json {Json}
import std/protocol {Protocol, perform_encoded}
import std/string

effect Prices = Of(item: String) -> Int
effect Stock = Of(item: String) -> Int

fn serve(operation: String, arguments: Json) -> Result<Json, DecodeError> requires { Prices, Stock } {
    match string.split_once(operation, ".") {
        Some(("prices", own)) => {
            let request = Protocol<Prices>.request(own, arguments)!
            perform_encoded(request)
        }
        Some(("stock", own)) => {
            let request = Protocol<Stock>.request(own, arguments)!
            perform_encoded(request)
        }
        _ => DecodeError("unknown operation {operation}")
    }
}
```

**The other side decides who may call what.** An entry like the example's `serve`
performs every operation that the effect declares, for anyone who can reach it. Before
it does, check who is calling and whether they may use that operation and those
arguments. Keep operations that aren't for callers in another effect.

In JavaScript, [`telos-js/remote`](../../src/remote.ts) is the host of both sides:
`fetchWire(url)` answers `Wire` with `fetch`, and `wireHandler` turns an entry like `serve` into a
function from a `Request` to a `Response`. A call that the program cancels, as `timeout` does, cuts off its request. The server
may have done what it was asked by then, so give an operation that changes something an id if it can be tried again.

### `std/cache`

`Cached` keeps the answers of an effect, so asking the same thing twice does the work once.

```telos
import std/cache {Cached, Memory}

effect Users = Name(id: Int) -> String

fn both() -> (String, String) requires Users {
    {
        (Users.Name(1), Users.Name(1))
    } given { Cached<Users>("users", 60), Memory }
}
```

`both` asks for the name once.

| Name | Type | Notes |
| --- | --- | --- |
| `Cached<F>(name, seconds)` | an implementation of `F` that requires `{ Cache, F }` | asks the outer `F` only for what isn't kept |
| `Memory` | an implementation of `Cache` | keeps everything until the handled code ends, and ignores `seconds` |
| `Cache.Lookup(operation, arguments)` | `fn(String, Json) -> Json?` | `operation` is `users.Name`, with the name that `Cached` got. `None` when nothing is kept, or it is too old |
| `Cache.Store(operation, arguments, answer, seconds)` | `fn(String, Json, Json, Int) -> ()` | |

- **Use it for questions.** Every operation of `F` is kept, so an effect that also has `Delete` or `Charge` needs those in an effect of
  their own.
- **An `Err` isn't kept.** The next request asks again. `None` is kept like any other answer.
- **A kept answer that no longer decodes** counts as missing, for example after the answer type changed.
- **A host decides what is too old.** It answers `Lookup` with `None` once the `seconds` are up. When one store serves
  several users, it should keep them apart itself: a request doesn't name its user.
- **Effects that share a store** need a name each, as in `given { Cached<Prices>("prices", 60), Cached<Stock>("stock", 60), Memory }`.
  With the same name they get each other's answers.
- **When the store outlives the run**, keep the name the same from run to run. After another name every question is asked again.
- **Tasks.** Two tasks that ask at the same time both do the work. `Memory` has state, so tasks share it with
  `actor(Memory, fn { .. })` in place of `given Memory`.

See [the example](../../examples/std/cache.telos).

### `std/machine`

`Machine` answers an effect from a state. A step function gets the state and a request, and gives the next state and the
answer.

```telos
import std/machine {Machine}

effect Gate =
    | Ticket -> Unit
    | Pass -> Bool

type Turnstile = Locked | Open

let turnstile = Machine<Gate>(Locked) |state, request| {
    match (state, request) {
        (_, Gate.Ticket) => (Open, ())
        (Open, Gate.Pass) => (Locked, true)
        (Locked, Gate.Pass) => (Locked, false)
    }
}

fn main() {
    {
        Gate.Ticket
        (Gate.Pass, Gate.Pass) // (true, false)
    } given turnstile
}
```

The top-level `let` names the machine. Every `given turnstile` starts in `Locked`. `Machine<Gate>(Locked)` says what `state` and `request` are, so the closure needs no types. `request` is the request itself, so
`match` checks that every operation is answered in every state, and each arm gives the answer of its own operation.

| Name | Type | Notes |
| --- | --- | --- |
| `Machine<F>(first, step)` | an implementation of `F` that requires what `step` does | `step` is an `fn<A>(S, Effect<F, A>) -> (S, A)` |
| `or_stay(state, transition)` | `fn(S, fn() -> Result<(S, A), E> requires R) -> (S, Result<A, E>) requires R` | an `Err` answers the request, and the state stays |

- **A step that can fail** goes in `or_stay`. `!` inside it leaves the block, not the step:

  ```telos nofmt (part of a step)
  (Locked, ATM.Authenticate(pin)) => or_stay(state) {
      let account = Bank.Authenticate(pin)!
      (Authenticated(account), ())
  }
  ```

- **Nothing is written until the step returns.** A step that ends in a defect or is cancelled leaves the state as it was. What it
  asked other effects for has still happened, so do what can fail first.
- **Several operations in one state.** Match the state first and the request inside it.
- **Settings and setup.** Write a function that gives a `Machine`, since a top-level `let` has nothing to work out. What it does before that runs once for each installation:

  ```telos nofmt (with the names of examples/checkers)
  fn checkers(first: Player, opening: Board) {
      Machine<Game>((start_turn(opening, first), opening), turn)
  }
  ```

- **A long step** can be a function of its own, like `turn` above. That one needs its types:
  `fn turn<A>(state: Position, request: Effect<Game, A>) -> (Position, A)`. `A` is what the request is answered with. If you
  forget the `<A>`, the checker says so.
- **Keep the state to yourself** by leaving `pub` off its type. `pub fn checkers` can still give the machine to other modules.
- **Tasks.** A machine has state, so tasks share one with `actor(turnstile, fn { .. })`.
- **A request in a step** goes to what is outside the machine, as in any implementation. Asking the same machine through a
  reference is a defect.

See [the ATM](../../examples/atm.telos) and [checkers](../../examples/checkers/checkers.telos).

### `std/schedule`

When to try again, and when to give up. A `Schedule` is a function from the number of the attempt that just ended to the
seconds to wait before the next one, or `None` to stop.

```telos
import std/schedule {TimedOut, capped, exponential, retry, timeout, up_to}

error Busy

effect Weather = Today(city: String) -> Result<String, Busy>

fn today(city: String) -> Result<String, Busy | TimedOut> requires { Weather, Wait } {
    retry(exponential(1) |> capped(30) |> up_to(5)) {
        (timeout(10) {
            Weather.Today(city)
        })!
    }
}
```

`today` gives each attempt ten seconds, waits 1, 2, 4 and 8 seconds in between, and answers with the last error after the fifth.

| Name | Type | Notes |
| --- | --- | --- |
| `Schedule` | `fn(Int) -> Int?` | write your own as a closure |
| `spaced(wait)` | `fn(Int) -> Schedule` | the same wait every time |
| `exponential(first)` | `fn(Int) -> Schedule` | twice as long each time |
| `capped(schedule, most)` | `fn(Schedule, Int) -> Schedule` | no wait longer than `most` |
| `up_to(schedule, attempts)` | `fn(Schedule, Int) -> Schedule` | counts the first attempt too |
| `retry(schedule, body)` | `fn(Schedule, fn() -> Result<A, E> requires R) -> Result<A, E> requires { Wait, R }` | the first `Ok`, or the last `Err` |
| `repeat(schedule, body)` | `fn(Schedule, fn() -> A requires R) -> A requires { Wait, R }` | goes on whatever `body` answers |
| `timeout(limit, body)` | `fn(Int, fn() -> A requires R) -> Result<A, TimedOut> requires { Wait, R }` | cancels `body` after `limit` seconds and releases what it holds first; waits for a `bracket` that is still acquiring |

- **Only retry what is safe to do twice.** An attempt that failed or ran out of time may still have done its work, and a host sees
  every attempt as a new operation with an ID of its own. Reading is safe. For a charge or a mail, pass a key of your own,
  such as `Payments.Charge(order, cents)`, so the other side can tell that it has seen this one.
- **To retry only some errors,** match inside `body` and answer the others as data, for example `Ok(Err(e))`.
- **`body`'s own error stays apart from `TimedOut`.** `timeout(10) { Weather.Today(city) }` is a
  `Result<Result<String, Busy>, TimedOut>`. The `!` above joins the two, so `retry` sees both.
- **All waiting is `Wait.Sleep`,** so the host's clock decides, and under a journal each wait survives a restart.
- **Tests.** An implementation of `Wait` that answers `Sleep` at once lets a retry finish immediately. It also makes a deadline
  pass immediately when `body` has to wait for anything, even for an actor.
- **`body` runs in a task of its own** under `timeout`, so it can't use an implementation with state unless that sits
  behind an `actor`.

### `std/task`

`task.map(items, limit, transform)` works on many items with at most `limit` calls at once. The answers come in the order
of `items`.

```telos
import std/task

effect Pages = Load(url: String) -> String

fn load(urls: List<String>) -> List<String> requires Pages {
    task.map(urls, 4) |url| {
        Pages.Load(url)
    }
}
```

| Name | Type | Notes |
| --- | --- | --- |
| `map(items, limit, transform)` | `fn(List<A>, Int, fn(A) -> B requires R) -> List<B> requires R` | a `limit` under 1 counts as 1 |

An `Err` is an answer like any other, so the rest still run: `task.map(urls, 4, fetch)` gives a `List<Result<..>>`, and
`result.traverse` or a `match` decides what to do with the failures. `transform` runs in tasks, so an implementation with state
has to sit behind an `actor`. See [the example](../../examples/std/schedule.telos).

### `std/inbox`

An actor is a function that loops over its inbox. `examples/std/job-queue.telos` is a queue of jobs.

| Function | Type | What it does |
|---|---|---|
| `serve(body, use)` | `(fn(Inbox<M>) -> () requires { Mail<M>, R }, fn() -> A requires { Mail<M>, U }) -> Result<A, Never> requires { R, U }` | Runs `body` as an actor while `use` runs |
| `send(message)` | `(M) -> () requires Mail<M>` | Leaves a message and goes on |
| `ask(question)` | `(fn(Resolver<A>) -> M) -> Result<A, Abandoned> requires Mail<M>` | Sends a message with a resolver in it and waits for the answer |
| `receive()` | `() -> M? requires Mail<M>` | The next message. `for` over an `Inbox<M>` does the same |

- **The type of a message is its address.** `send` and `ask` reach the innermost `serve` for that type, so two actors that take the same messages can't be told apart.
- **An actor that can't answer any more abandons who asked.** That is one that ended, and also one that dropped the resolver and goes on.

### `std/workflow`

Two things that programs which run for days need again and again: taking back earlier steps when a later one fails, and waiting for
someone only so long. A workflow is an ordinary function. A host that keeps [a journal](../../blood/journal/README.md) makes
it durable, and each request is a step.

```telos
import std/workflow {on_failure, receive_within}

error SoldOut
error NotApproved

effect Hotels =
    | Reserve(city: String) -> Result<String, SoldOut>
    | Release(room: String) -> ()

effect Payments = Charge(room: String, cents: Int) -> String

fn trip(city: String) -> Result<String, SoldOut | NotApproved> requires { Hotels, Payments, Wait } {
    let room = Hotels.Reserve(city)!
    on_failure(fn {
        Hotels.Release(room)
    }) {
        match receive_within("approval", 86400) {
            Some("yes") => Payments.Charge(room, 42000)
            _ => NotApproved
        }
    }
}
```

Without a yes within a day, `trip` releases the room and answers `Err(NotApproved)`.

| Name | Type | Notes |
| --- | --- | --- |
| `on_failure(undo, rest)` | `fn(fn() -> B requires U, fn() -> Result<A, E> requires R) -> Result<A, E> requires { U, R }` | runs `undo` only when `rest` gives an `Err`, then gives that `Err` |
| `receive_within(source, limit)` | `fn(String, Int) -> String? requires Wait` | the next message, or `None` after `limit` seconds |
| `Generation<S, A>` | `Again(S) \| Finish(A)` | how one part of a workflow without an end can end |

- **Nest `on_failure`** to undo several steps, last to first. The rest of the workflow goes inside, so a step that comes after it isn't covered.
- **It covers errors,** not a defect or a cancelled run. To let go of something however the work ends, use `bracket`.
- **What `undo` answers is ignored,** so the first error is the one you see. Match inside `undo` if a failed undo needs its own handling.
- **An undo is a step like any other.** It can run twice when a worker is lost in the middle, so it should be safe to repeat.
- **A message that comes too late** stays with the host for the next request.
- **`receive_within` needs a real host.** It asks for `Wait.Choose`, which an implementation of `Wait` in a test can't answer.
- **`Generation` is an agreement with the host.** A workflow that never ends would make its journal grow forever. It can answer `Again(state)`
  instead, and the host calls the same entry with `state` and an empty journal. `telos run` only prints the value.

### `std/option`

Return a plain value for presence and `None` for absence. Use `x?` to return early
on absence, `x?.field` for an optional field lookup and `x ?? fallback` to evaluate
a fallback only when needed. A function or closure can infer an optional return
from either `None` or `?`.

| Function | Type | Notes |
| --- | --- | --- |
| `is_some(o)` | `fn(A?) -> Bool` | |
| `is_none(o)` | `fn(A?) -> Bool` | |
| `unwrap_or(o, fallback)` | `fn(A?, A) -> A` | `fallback` evaluated even for `Some` |
| `unwrap_or_else(o, fallback)` | `fn(A?, fn() -> A requires R) -> A requires R` | `fallback` runs only for `None` |
| `map(o, f)` | `fn(A?, fn(A) -> B requires R) -> B? requires R` | `f` runs only for `Some` |
| `and_then(o, f)` | `fn(A?, fn(A) -> B? requires R) -> B? requires R` |
| `filter(o, keep)` | `fn(A?, fn(A) -> Bool requires R) -> A? requires R` |
| `or(o, other)` | `fn(A?, A?) -> A?` | `other` evaluated even for `Some` |
| `or_else(o, other)` | `fn(A?, fn() -> A? requires R) -> A? requires R` | `other` runs only for `None` |
| `flatten(o)` | `fn(A??) -> A?` | `Some(None)` becomes `None` |
| `zip(a, b)` | `fn(A?, B?) -> (A, B)?` | |
| `to_list(o)` | `fn(A?) -> List<A>` | |
| `values(items)` | `fn(List<A?>) -> List<A>` | drops the `None`s |
| `traverse(items, f)` | `fn(List<A>, fn(A) -> B? requires R) -> List<B>? requires R` | stops at the first `None` |

### `std/result`

Return a plain value on success and raise an error directly on failure.
For example, `price ?? UnknownItem(name)` turns a missing price into an error.
Use these helpers for results held as values. To propagate write `r!`. To recover,
`match` the result. An error occurrence is never handed to a callback (a bound
occurrence used alone re-raises, §8.1), so there is no `map_err`: translate errors
with `Err` arms.

To recover from several steps at once, put them in a `try` block. An error inside ends the
block, and the function goes on with a result to match:

```telos
import std/result {try}

let sum = try {
    let a = price(first)!
    let b = price(second)!
    a + b
}
match sum {
    Ok(value) => value
    Err(Missing) => 0
}
```

The block is an ordinary closure. A `return` in it, and a `?` that finds `None`, end the block
with that value, and `break` and `continue` can't reach a loop around it. It has to have
something that can fail.

| Function | Type | Notes |
| --- | --- | --- |
| `try(body)` | `fn(fn() -> Result<A, E> requires R) -> Result<A, E> requires R` | an error in `body` becomes `Err` |
| `is_ok(r)` / `is_err(r)` | `fn(Result<A, E>) -> Bool` | |
| `ok(r)` | `fn(Result<A, E>) -> A?` | drops the error |
| `unwrap_or(r, fallback)` | `fn(Result<A, E>, A) -> A` | `fallback` evaluated even for `Ok` |
| `map(r, f)` | `fn(Result<A, E>, fn(A) -> B requires R) -> Result<B, E> requires R` | `f` runs only for `Ok` |
| `and_then(r, f)` | `fn(Result<A, E>, fn(A) -> Result<B, F> requires R) -> Result<B, E \| F> requires R` | error sets union |
| `values(results)` | `fn(S) -> List<A> requires Iterate<S, Result<A, E>>` | skips errors |
| `traverse(items, f)` | `fn(S, fn(A) -> Result<B, E> requires R) -> Result<List<B>, E> requires { Iterate<S, A>, R }` | stops at the first error |

### `std/list`

Use `list` for indexed access and building lists. Use `iterate` for traversal.
Both `list.collect` and `list.map` traverse their source immediately, once, in
the order chosen by the current `Iterate` implementation. Bound an infinite
source with `iterate.take` before materializing it.

```telos
import std/iterate
import std/list

fn main() {
    let squares = 1..100 |> iterate.map |n| {
        n * n
    }
    let first_three = squares |> iterate.take(3)
    (list.collect(first_three), iterate.sum(first_three)) // ([1, 4, 9], 14)
}
```

The prelude's `List.map` and `List.each` go by index even under a custom
traversal. `iterate.last` visits every item. For the last one by index use
`list.get(items, list.length(items) - 1)`.

| Function | Type | Notes |
| --- | --- | --- |
| `length(items)` | `fn(List<T>) -> Int` | physical length |
| `get(items, index)` | `fn(List<T>, Int) -> T?` | zero-based, out of range yields `None` |
| `filled(count, item)` | `fn(Int, T) -> List<T>` | a negative count is a defect |
| `collect(source)` | `fn(S) -> List<T> requires Iterate<S, T>` | in traversal order |
| `map(source, transform)` | `fn(S, fn(T) -> U requires R) -> List<U> requires { Iterate<S, T>, R }` | calls the transform once per item |
| `append(items, item)` | `fn(List<T>, T) -> List<T>` | `[..items, item]`; for a callback or a pipe |
| `prepend(items, item)` | `fn(List<T>, T) -> List<T>` | `[item, ..items]` |
| `concat(front, back)` | `fn(List<T>, List<T>) -> List<T>` | `[..front, ..back]` |
| `flatten(lists)` | `fn(List<List<T>>) -> List<T>` | |
| `sort(numbers)` | `fn(List<Int>) -> List<Int>` | ascending |
| `sort_by(items, less)` | `fn(List<T>, fn(T, T) -> Bool requires R) -> List<T> requires R` | stable merge sort, O(n log n) calls |
| `partition(items, keep)` | `fn(List<T>, fn(T) -> Bool requires R) -> (List<T>, List<T>) requires R` | `keep` once per item, in order |

**Index order and traversal order.** The prelude's `List.map` and `List.each` go by index, whatever
`Iterate` is in force. `list.map`, `list.collect` and all of `iterate` go by traversal, and `iterate.last`
visits every item. With an `Iterate` that goes through `xs = [1, 2, 3]` from the back:

| Expression | Result | When `double` runs |
| --- | --- | --- |
| `List.map(xs, double)` | `[2, 4, 6]` | immediately, in index order |
| `list.map(xs, double)` | `[6, 4, 2]` | immediately, in traversal order |
| `iterate.map(xs, double)` | a view | on each traversal, with the handlers of that traversal |
| `iterate.first(iterate.map(xs, double))` | `Some(6)` | once, for the item asked for |

`pair.first(p)` reads a field, `iterate.first(source)` may find nothing and `list.get(xs, 0)` asks
for a place, so they don't look alike on purpose. Nor do `int.min(a, b)` and `iterate.minimum(source)`,
which has no answer when the source is empty, or `string.find(s, part)`, which gives a position, and
`iterate.find(source, wanted)`, which gives the item.

### `std/pair`

| Function | Type |
| --- | --- |
| `first(p)` / `second(p)` | `fn((A, B)) -> A` / `fn((A, B)) -> B` |
| `swap(p)` | `fn((A, B)) -> (B, A)` |
| `map_first(p, f)` | `fn((A, B), fn(A) -> C requires R) -> (C, B) requires R` |
| `map_second(p, f)` | `fn((A, B), fn(B) -> C requires R) -> (A, C) requires R` |
| `map_both(p, f, g)` | `fn((A, B), fn(A) -> C requires R, fn(B) -> D requires R) -> (C, D) requires R` (`f` first) |

### `std/int`

`/` and `%` truncate toward zero; `div_floor` and `mod_floor` round down, so
`mod_floor(i, n)` is a valid index for any `i` and positive `n`. Division by zero is
the `division-by-zero` defect, as for the operators.

| Function | Type | Notes |
| --- | --- | --- |
| `abs(n)`, `sign(n)` | `fn(Int) -> Int` | `sign` is `-1`, `0` or `1` |
| `min(a, b)`, `max(a, b)` | `fn(Int, Int) -> Int` | |
| `clamp(n, low, high)` | `fn(Int, Int, Int) -> Int` | `max(low, min(n, high))` |
| `is_even(n)`, `is_odd(n)` | `fn(Int) -> Bool` | |
| `div_floor(n, d)`, `mod_floor(n, d)` | `fn(Int, Int) -> Int` | `mod_floor` has the sign of `d` |
| `gcd(a, b)`, `lcm(a, b)` | `fn(Int, Int) -> Int` | never negative; `gcd(0, 0) == 0` |
| `pow(base, exponent)` | `fn(Int, Int) -> Result<Int, NegativeExponent>` | exact; `pow(0, 0) == 1` |

`error NegativeExponent(exponent: Int)` is exported with the module.

### `std/float`

```telos
import std/float

type Direction = { x: Float, y: Float }

// As long as 1. One of no length stays.
fn normalized(d: Direction) -> Direction {
    let length = float.sqrt(d.x * d.x + d.y * d.y)
    match {
        length > 0.0 => { x: d.x / length, y: d.y / length }
        _ => d
    }
}

fn main() {
    normalized({ x: 3.0, y: 4.0 }) // { x: 0.6, y: 0.8 }
}
```

| Function | Type | Notes |
| --- | --- | --- |
| `from(n)` | `fn(Int) -> Float` | the nearest one; `float-overflow` defect past the largest |
| `floor(x)`, `ceil(x)`, `round(x)` | `fn(Float) -> Int` | `round` takes a half away from zero |
| `abs(x)` | `fn(Float) -> Float` | |
| `min(a, b)`, `max(a, b)` | `fn(Float, Float) -> Float` | |
| `clamp(x, low, high)` | `fn(Float, Float, Float) -> Float` | `max(low, min(x, high))` |
| `mod_floor(x, d)` | `fn(Float, Float) -> Float` | `x` wrapped into `0` up to `d`, never `d` itself |
| `sqrt(x)` | `fn(Float) -> Float` | negative `x`: `negative-root` defect |
| `pi()` | `fn() -> Float` | |
| `sin(angle)`, `cos(angle)` | `fn(Float) -> Float` | radians |
| `atan2(y, x)` | `fn(Float, Float) -> Float` | the angle of the direction `(x, y)`; 0 for `(0, 0)` |

**The same everywhere.** Every host gives the same answers to the last bit, so a run that was recorded on one replays on another.
The math libraries of browsers and systems don't promise that for a sine. So `sin`, `cos` and `atan2` are Telos, and only
`from`, `floor` and `sqrt`, with one right answer each, are built in. They are functions of the prelude too (`Float.sqrt(x)`,
spec §2.3.13).

**How exact.** `sin` and `cos` are within one unit of the last digit, and `atan2` within three. Past a million radians an angle is
only as exact as the `Float` that holds it, and past 2^53 there's no angle left in one, though the answer stays between -1
and 1.

**No infinity.** A `Float` is always a number, so what has no answer is a defect where you ask, like dividing by zero. Check
first if it can happen: `float.sqrt(float.max(x, 0.0))`.

### `std/string`

These functions keep Unicode text as given. A length or a position counts **Unicode scalar values**,
the items of `String.scalars(s)`, from 0. They are not bytes, and not always what a reader sees as one
character: an `e` followed by a combining acute accent is two scalars, and `slice` can part them.

| Function | Type | Notes |
| --- | --- | --- |
| `is_empty(s)` | `fn(String) -> Bool` | |
| `length(s)` | `fn(String) -> Int` | how many scalars |
| `join(parts, separator)` | `fn(List<String>, String) -> String` | `""` for no parts |
| `concat(parts)` | `fn(List<String>) -> String` | |
| `repeat(s, count)` | `fn(String, Int) -> String` | negative count: `negative-count` defect |
| `starts_with(s, prefix)`, `ends_with(s, suffix)`, `contains(s, part)` | `fn(String, String) -> Bool` | always true for `""` |
| `find(s, part)` | `fn(String, String) -> Int?` | the position of the first one; 0 for `""` |
| `take(s, count)`, `drop(s, count)` | `fn(String, Int) -> String` | the first `count` scalars, and the others |
| `slice(s, start, end)` | `fn(String, Int, Int) -> String` | without the scalar at `end`; positions outside `s` are its ends |
| `split(s, separator)` | `fn(String, String) -> List<String>` | `split("a,,b", ",")` is `["a", "", "b"]`; `[s]` for `""` |
| `split_once(s, separator)` | `fn(String, String) -> (String, String)?` | before and after the first separator |
| `strip_prefix(s, prefix)`, `strip_suffix(s, suffix)` | `fn(String, String) -> String?` | the rest, or `None` when it isn't there |
| `trim(s)`, `trim_start(s)`, `trim_end(s)` | `fn(String) -> String` | takes off spaces, tabs, ends of lines and all else up to U+0020 |
| `replace(s, part, replacement)` | `fn(String, String, String) -> String` | every `part`, from the left; none for `""` |
| `map(s, transform)` | `fn(String, fn(String) -> String requires R) -> String requires R` | `transform` once per scalar, in order |
| `lower_ascii(s)` | `fn(String) -> String` | `A` to `Z` only |

The text that `map` puts in the place of a scalar can have any length, so it also escapes:

```telos
import std/string

fn escape_html(text: String) -> String {
    string.map(text, fn(c: String) {
        match c {
            "&" => "&amp;"
            "<" => "&lt;"
            ">" => "&gt;"
            "\"" => "&quot;"
            _ => c
        }
    })
}

fn main() {
    escape_html("<b>Q&A</b>") // "&lt;b&gt;Q&amp;A&lt;/b&gt;"
}
```

`length`, `find`, `slice`, `split` and `join` are functions of the prelude too (`String.split(s, ",")`,
spec §2.3.12), and the others are built on them. `map` and `lower_ascii` go through a string one scalar
at a time, which is slower: to escape a long text, a `replace` for each character is the faster way.

### `std/time`

Dates and times, with a type for each meaning, so that the checker refuses to mix them:

| Type | What it is |
| --- | --- |
| `Instant(Int)` | a point on the timeline: nanoseconds since 1970-01-01T00:00:00Z |
| `Duration(Int)` | an exact length in nanoseconds |
| `Date` (opaque) | a calendar day that exists, in no zone |
| `LocalDateTime` (opaque) | a wall-clock reading, in no zone |
| `Zone` (opaque) | a named time zone and its rules |
| `Resolved` | what a reading means in a zone: `Unique(i)`, `Skipped(back, on)`, `Repeated(first, second)` |

`Instant` counts from 1970 because that is what hosts count from (`Date.now()`,
`Temporal`, Postgres, `clock_gettime`): a value crosses the boundary without an offset
to forget. An `Int` is unbounded, so no choice of epoch or unit can overflow.

Two effects reach the host; everything else is pure.

| Operation | Answer |
| --- | --- |
| `Clock.Now` | `Instant` |
| `Clock.Sleep(length)` | `()`, after `length` |
| `Zones.Rules(id)` | `ZoneRules?`: the zone's offsets as a table, `None` for no such zone |
| `Zones.Local` | `String`: the name of the machine's zone |

A function listed as "`Date`, or `InvalidDate`" returns `Result<Date, InvalidDate>`.

| Function | Type | Notes |
| --- | --- | --- |
| `milliseconds`, `seconds`, `minutes`, `hours` | `fn(Int) -> Duration` | |
| `plus(i, length)` | `fn(Instant, Duration) -> Instant` | |
| `since(later, earlier)` | `fn(Instant, Instant) -> Duration` | |
| `is_before(a, b)` | `fn(Instant, Instant) -> Bool` | `<` takes only numbers |
| `date(year, month, day)` | `Date`, or `InvalidDate` | |
| `date_parts(d)` | `fn(Date) -> (Int, Int, Int)` | |
| `add_days(d, n)` | `fn(Date, Int) -> Date` | |
| `days_since(later, earlier)` | `fn(Date, Date) -> Int` | |
| `is_date_before(a, b)` | `fn(Date, Date) -> Bool` | |
| `add_months(d, n)` | `Date`, or `NoSuchDay` | January 31 plus 1 fails |
| `add_months_clamped(d, n)` | `fn(Date, Int) -> Date` | January 31 plus 1 is February 28 or 29 |
| `at(d, hour, minute)` | `LocalDateTime`, or `InvalidTime` | |
| `at_exactly(d, hour, minute, second, nanosecond)` | `LocalDateTime`, or `InvalidTime` | |
| `date_of(local)` | `fn(LocalDateTime) -> Date` | |
| `time_parts(local)` | `fn(LocalDateTime) -> (Int, Int, Int, Int)` | hour, minute, second, nanosecond |
| `load_zone(id)` | `Zone`, or `UnknownZone \| BadZoneRules`; `requires Zones` | asks once; the zone keeps its rules |
| `zone(id, rules)` | `Zone`, or `BadZoneRules` | for rules you already have |
| `zone_id(z)` | `fn(Zone) -> String` | |
| `to_local(i, z)` | `LocalDateTime`, or `OutsideRules` | |
| `in_zone(local, z)` | `Instant`, or `SkippedTime \| RepeatedTime \| OutsideRules` | |
| `resolve(local, z)` | `Resolved`, or `OutsideRules` | every meaning, for you to choose |
| `parse_date(text)` / `format_date(d)` | `Date`, or `InvalidDateText \| InvalidDate` / `String` | `2026-03-08` |
| `parse_instant(text)` / `format_instant(i)` | `Instant`, or `InvalidInstantText \| InvalidDate \| InvalidTime` / `String` | `2026-03-08T14:00:00Z`; reads any offset, writes `Z` |

Nothing guesses. Where a question has no single right answer, the plainly named
function fails and the caller says what it wants instead, here what Temporal and
java.time do without asking:

```telos
import std/time
import std/time {Instant, LocalDateTime, OutsideRules, Repeated, Skipped, Unique, Zone}

fn compatible(local: LocalDateTime, zone: Zone) -> Result<Instant, OutsideRules> {
    match time.resolve(local, zone)! {
        Unique(i) => i
        Skipped(_, later) => later
        Repeated(earlier, _) => earlier
    }
}
```

- **A day is not 24 hours.** `add_days` moves a `Date` and keeps the wall-clock time you
  give it; `plus(i, hours(24))` moves an `Instant` and may not.
- **The past is an `Instant`, a future appointment is not.** Zone rules change. Keep the
  date, the time and the zone's name, and work out the instant when you need it.
- **Text** is one ISO 8601 form per type. A `Date` has no time; an `Instant` must have `Z`
  or an offset. A year outside 0 to 9999 has a sign and at least six digits.
- **Tests** need no fake clock: install a handler, `today() given fixed(...)`, as in
  [test/std/time.telos](../../test/std/time.telos).
- **Durable runs** journal the clock's answers and the zone's rules, so replay computes
  with what the run was first told. A run that sleeps for long should load its zone
  again when it wakes.
- **`Clock.Sleep` is not `Wait.Sleep`.** The prelude's `Wait.Sleep` counts whole seconds and can lose to
  another request (`Effect<Wait>.Choose`); [`std/schedule`](#stdschedule) and [`std/workflow`](#stdworkflow) wait
  with it. `Clock.Sleep` takes a `Duration` and only waits. `time.seconds(5)` is a `Duration`, the
  prelude's `seconds(5)` an `Int`; the checker refuses to swap them.
- **Hosts**: `telos-js/time` answers both effects in JavaScript
  ([docs/embedding.md](../../docs/embedding.md#dates-and-times)). `telos run` does not
  answer them: handle them in the program, as [the meeting example](../../examples/std/meeting.telos) does for `Zones`.

### `std/iterate`

Generic consumers and lazy views over any source `S` with `Iterate` evidence (spec
§2.2, §2.3.8): lists, ranges, `Range.by` and `String.scalars` views, `reversed(...)`,
user types with an `impl Iterate`, and the views below. `T` is the item type the
source's evidence determines.

| Function | Type | Notes |
| --- | --- | --- |
| `count(source)` | `fn(S) -> Int` | |
| `any(source, test)`, `all(source, test)` | `fn(S, fn(T) -> Bool requires R) -> Bool` | stop at the first item that decides |
| `find(source, wanted)` | `fn(S, fn(T) -> Bool requires R) -> T?` | stops at the first match |
| `fold(source, initial, step)` | `fn(S, A, fn(A, T) -> A requires R) -> A` | |
| `each(source, visit)` | `fn(S, fn(T) -> Unit requires R) -> Unit` | immediate, in traversal order |
| `is_empty(source)` | `fn(S) -> Bool` | requests at most one item |
| `first(source)` / `last(source)` | `fn(S) -> T?` | `None` when empty |
| `sum(source)` / `product(source)` | `fn(S) -> Int` | `Int` items, `0` / `1` when empty |
| `maximum(source)` / `minimum(source)` | `fn(S) -> Int?` | `Int` items, `None` when empty |
| `enumerate(source)` | `fn(S) -> Enumerated<S>` | items `(Int, T)`, from 0 |
| `take(source, count)` | `fn(S, Int) -> Taken<S>` | count ≤ 0 takes nothing |
| `drop(source, count)` | `fn(S, Int) -> Dropped<S>` | count ≤ 0 skips nothing |
| `zip(first, second)` | `fn(A, B) -> Zipped<A, B>` | items `(T, U)`, ends with the shorter |
| `map(source, transform)` | `fn(S, F) -> Mapped<S, F>` | `F = fn(T) -> B requires R` |
| `filter(source, keep)` | `fn(S, F) -> Filtered<S, F>` | `F = fn(T) -> Bool requires R` |

The table abbreviates consumer types. Each consumer requires `Iterate` for its
source and the requirements of its callback (see the [full signatures](iterate.telos)).
It traverses its source once, immediately.
A view is an opaque value that holds its source and traverses nothing until a `for`
or a consumer runs it; it can be stored and traversed again, from the start each
time. The consumer supplies the callback's requirements. Constructing the view
calls neither callback. Each traversal repeats the effects for the items it
requests. A filter tests discarded items too. Each step of `zip`
requests the left item first. If the right source ends first, the left callback
may already have run for one extra item. Use `list.map` to run a callback
immediately and reuse its results.

```telos
import std/iterate
import std/list

effect Offset = get -> Int
impl Shift(n: Int) for Offset {
    get => n
}

fn build() requires {} {
    1..100 |> iterate.map |n| {
        n + Offset.get
    } |> iterate.take(2)
}

fn main() requires {} {
    let view = build()
    (list.collect(view) given Shift(0), list.collect(view) given Shift(10))
    // ([1, 2], [11, 12])
}
```

Views compose (`Naturals |> filter(odd) |> map(square) |> take(3)`)
and stop asking their source once they end, so a view of an infinite source ends
when the view does. Creating any of these six views requires no
traversal evidence. The consumer supplies it, including both sources of a
`zip`. A missing implementation or incompatible item type is reported at
traversal. Annotate a callback parameter if its type is ambiguous when the
view is built. Two sources of the same type share one
implementation and keep separate traversal states.

### `std/test`

Tests written in Telos: named cases grouped into suites, run later by `run`. A
test file is an ordinary program whose entry returns `run([...])`.

```telos
import std/test {TestsFailed, expect, expect_equal, require_some, run, suite, test}

fn main() -> Result<String, TestsFailed> {
    run([
        suite("lists", [
            test("first item") {
                let x = require_some(List.get([3, 4], 0)) // ends the case on None
                expect_equal(x, 3)
            },
            test("length") {
                expect(List.length([1, 2]) == 2, "two items")
            },
        ]),
    ])
}
```

`mise run telos:run FILE` prints `Ok("2 passed, 0 failed, 0 skipped, 2 total")` and
exits 0. When a case fails (here, had the first case expected 4) it prints the count line and one line per failure, and
exits 3 (the CLI's status for an `Err` result), so scripts and CI need only the exit
status:

```telos
Err(TestsFailed("1 passed, 1 failed, 0 skipped, 2 total", ["lists > first item: check 2: expected 4, got 3"]))
```

A failure names its suite, its case and the assertion's position in the case
(`check 2` is the second assertion made, passed ones included). A defect in a body
(division by zero, `List.filled` with a negative count) is not a failed case: it ends
the whole run with status 4. See [the example](../../examples/std/testing.telos)
(`mise run telos:run examples/std/testing.telos`) and [the self-tests](../../test/std/test.telos)
(`mise run std:test test`).

**Running a project's tests.** `telos test` finds and runs the tests of a whole project. A test file
exports its suites, and can keep a `main` to run without the command:

```telos
import std/test {Suite, TestsFailed, expect_equal, run, suite, test}

pub fn tests() -> List<Suite> {
    [suite("numbers", [
        test("adds") {
            expect_equal(1 + 1, 2)
        },
    ])]
}

fn main() -> Result<String, TestsFailed> {
    run(tests())
}
```

`telos test` runs every such file below the working directory, `telos test PATH...` the files named or below the
directories named, and `-k TEXT` only the cases with that text in `SUITE > CASE`. Each case is a run by itself, so a
defect fails that case and the others still run. It prints the failures, on a terminal with
[the source of a defect](../../docs/cli.md#errors), and warns about a case that checked nothing. The
status is 0 when all passed, and 1 when a case failed, a test file did not load or no test was found. A file's
imports are relative to its own directory, as for `telos check`. There is no time limit: a case that never ends has to
be interrupted.

**Expecting errors.** Much of what a library promises is that something does not compile. A comment above a line names an
error which that line must give, by its code and, if wanted, a part of its message:

```telos
import std/list

fn main() {
    // expect-error: type-mismatch "expected Int, found String"
    list.sort(["b", "a"])
}
```

`telos test` checks a file with such a comment and does not run it. The file passes when every comment has its error on
the next line of code and there is no other error. `telos test --update` rewrites the comments to the errors the file gives:
one whose error is on another line now moves there, and a new one quotes the whole message, to be cut to
the part that matters. See [the rejected programs of the standard library](../../test/std/reject).

**Cases and running.** Nothing runs while cases are built.

| Function | Type | Notes |
| --- | --- | --- |
| `test(name, body)` | `fn(String, fn() -> () requires { Assert, Snapshot }) -> Test` | a body that requires less is fine |
| `skip(name, body)` | same | listed and counted as skipped; `body` never runs |
| `suite(name, tests)` | `fn(String, List<Test>) -> Suite` | |
| `run(suites)` | `fn(List<Suite>) -> Result<String, TestsFailed>` | every case once, in order |
| `outcomes(suites)` | `fn(List<Suite>) -> List<Outcome>` | the same run, as data |
| `run_test(suite, case)` | `fn(String, Test) -> Outcome` | one case |
| `summarize(results)` | `fn(List<Outcome>) -> Summary` | counts and `report` |
| `report(results)` | `fn(List<Outcome>) -> List<String>` | one line per suite, case and failure, then the counts |
| `failure_lines(results)` | `fn(List<Outcome>) -> List<String>` | the lines `TestsFailed` carries |

`Outcome` is `{ suite, name, status, checks, failures }` with `status` one of
`Passed`, `Failed`, `Skipped`, and each `Failure` a `{ check: Int, message: String }`.
`Summary` is `{ passed, failed, skipped, total, report }`, and
`error TestsFailed(counts: String, failures: List<String>)`. A host calling an entry
through the Wasm module can return `summarize(outcomes(...))` and print `report`.

**Assertions.** Each needs `Assert`, which only the runner supplies. `expect_*`
records a failure and lets the case go on; `require_*` and `stop` also end it.

| Function | Fails when |
| --- | --- |
| `expect(ok, message)`, `require(ok, message)` | `ok` is false; the message is `message` |
| `expect_equal(actual, expected)`, `require_equal(...)` | they differ under `Equal<T>`; shows both with `Display<T>` |
| `expect_not_equal(actual, unexpected)` | they are equal |
| `expect_none(o)` | `o` is `Some` |
| `require_some(o)` | `o` is `None`; otherwise returns the value |
| `require_ok(r)` | `r` is `Err`; otherwise returns the value |
| `expect_err(r)` | `r` is `Ok` |
| `fail(message)`, `stop(message)` | always |
| `within(label) { ... }` | prefixes `label: ` to the failures `body` records |

Equality and display come from `std/equal` and `std/display`, so a scoped
`Display` changes the text of one assertion (`expect_equal(a, b) given Redacted`).
A type with no implementation (functions, tuples of five or more) is rejected by
the checker; compare a record or its fields instead.

**Snapshots.** `expect_snapshot(text, name)` compares a long text with a saved file instead of an expected value in the
code. It requires `Snapshot`, a second effect that a case may use and `telos test` answers:

```telos
import std/test {Suite, expect_snapshot, suite, test}

fn receipt(total: Int) -> String {
    "Thank you\nTotal: {total}\n"
}

pub fn tests() -> List<Suite> {
    [suite("receipts", [
        test("prints the total") {
            expect_snapshot(receipt(42), "receipt")
        },
    ])]
}
```

For the test file `app/prices.telos`, the text is `app/snapshots/prices/receipt.txt`. `telos test --update` saves what is
missing or differs, and nothing else writes there. Without it, a missing file is a failure, and a text that differs shows only the
lines that changed, saved (`-`) and new (`+`):

```text
prices.telos: 0 passed, 1 failed, 0 skipped, 1 total
  FAIL receipts > prints the total
    check 1: the snapshot `receipt` differs from snapshots/prices/receipt.txt
      - 2  Total: 41
      + 2  Total: 42
```

A name is a plain file name, used once in a test file. `run` has no files: under it a snapshot is a failed check that says so,
and suites without snapshots need nothing new.

**Effects.** Code under test keeps its requirements, and the case discharges them
with ordinary handlers: install a fake (`reorder(items, 10) given Shelf(3)`) or an
inline mock. A mock's clauses can assert, because a clause runs outside its own
installation, where the runner's `Assert` is:

```telos
let n = bump("hits") given impl Store {
    Get(key) => {
        expect_equal(key, "hits")
        41
    }
    Put(key, value) => expect_equal((key, value), ("hits", 42))
}
```

The runner is itself a handler: `Pass` and `Fail` resume the body and `Stop`
discards the rest of it, so each case ends with its own trace.

**Limits.** A body cannot use `!` or return errors (match the result, or use
`require_ok` and `expect_err`, whose failures do not show the error). Display text
is for people: strings are not quoted, so `expected , got a` means the empty string.
There is no I/O: the report reaches a person as the printed result.

### `std/property`

Property tests: a body draws its own inputs, `check` runs it on many of them, and a
failure is shrunk to a small one before it is reported. A property is one check inside
an ordinary `std/test` case.

```telos
import std/list
import std/property {check, int_in, list_of, named}
import std/test {TestsFailed, expect_equal, run, suite, test}

fn main() -> Result<String, TestsFailed> {
    run([
        suite("lists", [
            test("sorting keeps every item") {
                check(494, 200) {
                    let items = list_of(20) {
                        int_in(-50, 50)
                    } |> named("items")
                    expect_equal(list.length(list.sort(items)), list.length(items))
                }
            },
        ]),
    ])
}
```

`check(494, 200)` tries 200 inputs drawn from the seed 494. A list function that
reversed its argument, tested as if it returned it unchanged, is reported like this:

```text
lists > reversing: check 1: xs = [0, 1]: expected [0, 1], got [1, 0] (input 2 of seed 494, shrunk; replay([1, 0, 0, 1, 0, 1, 0]))
```

The list in `replay` is the tape: the answers the body was given, in order. A tape
decides a run completely, so `replay([1, 0, 0, 1, 0, 1, 0]) { ... }` with the same body
repeats the failure and can stay in the suite as a regression test. Give the property
a name (`fn law() requires { Draw, Assert }`) to use it in both places. See [the
example](../../examples/std/properties.telos), [the self-tests](../../test/std/property.telos)
and the laws of [the collections](../../test/std/laws.telos),
[the codecs](../../test/std/laws-values.telos) and [the command line](../../test/std/laws-cli.telos).

| Function | Type | Notes |
| --- | --- | --- |
| `check(seed, cases) { ... }` | `fn(Int, Int, body) requires Assert` | one check of the case, passed or failed; `body` is `fn() -> () requires { Draw, Assert }` |
| `replay(tape) { ... }` | `fn(List<Int>, body) requires Assert` | one run; also fails when the body no longer draws what the tape holds |
| `search(seed, cases) { ... }` | `fn(Int, Int, body) -> Search` | what `check` does, as data |
| `named(value, label)` | `fn(A, String) -> A` | shows `label = value` in the report, through `Display<A>` |
| `assume(ok)` | `fn(Bool)` | discards the input unless `ok` |
| `int_in(low, high)` | `fn(Int, Int) -> Int` | both included; simplest nearest 0 |
| `bool()` | `fn() -> Bool` | simplest `false` |
| `one_of(choices)` | `fn(List<A>) -> A` | simplest first |
| `option_of { ... }` | `fn(fn() -> A requires R) -> A? requires R` | simplest `None` |
| `list_of(max) { ... }` | `fn(Int, fn() -> A requires R) -> List<A> requires R` | simplest shortest |
| `text(max)` | `fn(Int) -> String` | up to `max` scalars, some beyond ASCII |

`named`, `assume` and the generators also require `Draw`. `Search` is `Held(cases)`,
`Counterexample(found)` with `found` a
`{ case, message, inputs, tape, shrinks, finished }`, or
`Inconclusive(tried, discarded)`.

**Generators are functions.** `Draw.Pick(bound)` answers an integer from 0 up to
`bound - 1`. Everything else is a call: a generator for a record builds the record, one
for a union matches on `Draw.Pick`, and a later draw may depend on an earlier value.
Put the simplest case at 0. A recursive generator needs a depth that counts down.

```telos nofmt (two functions of a larger program)
fn tree(depth: Int) -> Tree requires Draw {
    match {
        depth == 0 || Draw.Pick(3) == 0 => Leaf(int_in(-20, 20))
        _ => Node(list_of(3) {
            tree(depth - 1)
        })
    }
}
```

**Searching.** The first input answers 0 to every draw, so the simplest one is always
tried. One draw in four from a long range stays near its simple end, where equal and
adjacent values are. The body may only draw and assert; its other effects need a
handler inside it. The first failed assertion ends a run.

**Shrinking** edits the tape and runs the body again: it cuts pieces out, lowers
entries, and lowers two together or moves an amount between them. It keeps a run that
fails with a smaller tape and stops when no edit helps, so the result is small but not
proven smallest. It accepts any failure, and the message can change on the way. After
2000 runs it stops where it is and the report says `partly shrunk`. A list drawn with
`list_of` loses items from anywhere; one drawn as a length and then that many items
only loses them from the end.

**Limits.** A pass means that these inputs passed, no more. An input is discarded only
by `assume`; more than ten discarded for each one asked makes the property fail as
`inconclusive`. A defect in a body (division by zero, a failed index) ends the whole
run, as in any case, and neither the input nor the tape is reported. To find the input,
lower `cases` until the defect goes away. The seed is an argument and nothing picks
one: give `main` a parameter to try others from the command line.

### `std/cli`

Command-line apps written in Telos. An app is a tree of commands declared as data;
`parse` reads a `List<String>` of arguments against it, `dispatch` also calls the
chosen command's handler, and `run` turns everything into an `Output`
(`{ code: Int, stdout: String, stderr: String }`). Nothing reads the process's
arguments or writes anywhere: the host passes the strings in and writes the
`Output`. `mise run telos:app FILE [ARG...]` is that host (below).

```telos
import std/cli
import std/string

fn main(argv: List<String>) -> cli.Output {
    let greet = cli.app("greet", "A greeter") {
        cli.on("hello", "Say hello") {
            let name = cli.argument("name", "Whom to greet") |> cli.default("world") |> cli.word()
            let times = cli.option("times", "How often") |> cli.short("n") |> cli.default("1") |> cli.number()
            cli.action {
                let who = name()
                cli.exit(0, string.repeat("Hello, {who}!\n", times()), "")
            }
        }
    }
    cli.run(cli.version(greet, "1.0.0"), argv)
}
```

**Command blocks** build the same `Command<Output>` tree as the constructors below.
Use `app` for a group, `branch` for a nested group and `on` for a command inside
either. For a single command without subcommands, use `leaf` in place of `app`
and put the parameters and action directly in its block.

Each block runs once when building the tree. Finish each parameter with a reader
to register it in the current block. Call the reader inside `action`, which runs
only after successful parsing of that command. A child can capture a parent's
reader, so a global flag needs only one declaration.

- `number()` and `word()` read an `Int` or a `String`. They require a value unless
  the parameter has a default. Use `word()` for text or a choice.
- `numbers()` reads all integers from a rest argument or repeated option.
- `bind(accessor)` pairs a parameter with a matching accessor, such as
  `flag("verbose", "Show details") |> bind(is_set)`. For optional values use
  `bind(text)` or `integer() |> bind(int)` to keep the optional result.

**Parameters** are `Param` records built by `flag(name, help)` (`--name`, no
value), `option(name, help)` (`--name VALUE`, `--name=VALUE`), `argument(name,
help)` (the next positional, required) and `rest(name, help)` (every positional
left, and everything after `--`), then refined with `|>`: `short("n")` (`-n 3`,
`-n3`, `-abc` for several flags), `integer()` (an optional sign and digits),
`choice(["a", "b"])`, `required()`, `optional()`, `default("text")` (converted
like a supplied value), `repeated()` (an option or flag that may appear more than
once) and `value_name("file")` (the placeholder in help).

**Commands** are `command(name, about, params, handler)` with a handler
`fn(Matches) -> A`, and `group(name, about, params, commands)` whose first
positional names a subcommand. A group's options are accepted anywhere below it
(`calc -v sum` and `calc sum -v`). `version(c, "1.2.0")` on the root adds
`--version`. Every command gets `-h`/`--help`.

**Reading values** from `Matches` (`{ command: List<String>, values: List<Entry> }`):
`text` and `int` give the last value (always `Some` for a required or defaulted
parameter of that kind), `texts` and `ints` every value in command-line order,
`values_of` the raw `Value`s, `is_set` and `count` a flag (`-vvv` counts 3), and
`subcommand` the chosen path below the root (`"remote add"`).

**Results.** `parse` returns `Run(Matches)`, `ShowHelp(text)`, `ShowVersion(text)`
or `Err(UsageError(message, command, usage))`; `dispatch` returns `Done(A)`,
`Help(text)` or `Version(text)` the same way. `run` writes help and the version to
stdout with status 0, a usage error to stderr with the usage line and a `--help`
hint with status 2 (`usage_status()`), and otherwise returns the handler's
`Output`: `print(line)` (stdout, 0), `failure(message)` (`error: ...` on stderr,
1) or `exit(code, stdout, stderr)`. `help(root, ["remote", "add"])` gives any
command's help text. Messages follow the common style:

```text
error: invalid value 'x' for '<exponent>': expected a whole number

Usage: calc pow [OPTIONS] <base> <exponent>

For more information, try 'calc pow --help'.
```

An unknown command or option close to a known one (edit distance up to a third of
its length) ends with `; did you mean 'range'?`. A word starting with `-` followed
by digits is a value (`sum -3 4`), never an option.

**Running an app.** `mise run telos:app FILE [ARG...]` loads `FILE` through the
Wasm module, calls its `main(argv: List<String>) -> cli.Output` with the ARGs as
plain strings (not Telos literals, unlike `telos run`), writes `stdout` and
`stderr` and exits with `code`. The app gets no other capability: no environment,
files or clock. Imports resolve as for `telos run` (`a/b` is `a/b.telos` beside
`FILE`). When the app itself cannot run the status is 1 (it does not load), 4 (a
defect), 64 (no `main` taking one argument) or 70 (`main` returned something else).
See [examples/cli/calc.telos](../../examples/cli/calc.telos) and
[test/std/cli.telos](../../test/std/cli.telos).

Not supported: long-option abbreviations, aliases for commands, options that
take several values at once (`--pair a b`), optional option values, mutually
exclusive groups, environment-variable fallbacks, shell completion, a positional
after a `rest`, and wrapping help to the terminal width. Handlers are pure, so an
app that needs effects (files, network) must have them granted by a host that
handles them; `telos:app` grants none.

## How the modules load

- `std/NAME` is `std/NAME.telos` in this directory, compiled into the `telos`
  command and the Wasm module. After changing, adding or removing a file here, run
  `python3 -I blood/tools/gen_std_sources.py`, and change the version in
  [std_lib.blood](../../blood/modules/std_lib.blood) for a release.
- `pub fn`, `pub effect`, `pub error`; qualified (`option.map`, `int.NegativeExponent`) and
  selective (`import std/list {get}`) imports; functions passed as values across
  modules (`list.map(pairs, pair.swap)`).
- Standard modules can import one another without cycles. For example,
  `std/protocol` uses `std/codec`, `std/json` and `std/list`; `std/remote` uses
  `std/codec` and `std/json`; `std/json` uses `std/list`, `std/option` and `std/string`;
  `std/cache` uses `std/remote`;
  `std/task` and `std/time` use `std/int` and `std/list`, and `std/time` uses `std/json`.
- An `impl` in a std module (`std/iterate`'s views) is canonical evidence wherever
  the module is imported.
- Private helpers such as `list.smaller` are unreachable from importers
  (`private-member`).
- Several modules export the same function names (`map`, `first`, `values`, ...);
  linked names such as `map@std/option` keep them apart, and a program may declare
  its own `map` beside them. Values print with source names
  (`NegativeExponent(-1)`), not linked ones.

## Not here yet

- Generic ordering and list helpers such as `contains`, `index_of` and `dedup`.
  `contains` would be a consumer in `std/iterate` that uses `Equal<T>`.
- `Float` helpers.
- A public number parser. `std/cli` has its own. It becomes `int.parse` once a second module needs it
  and its rules for spaces, signs and digits are decided.
- In `std/time`: text with a zone (`...[Europe/Paris]`), weekdays, a combined zoned type,
  differences in months, a steady clock for timeouts, and a native host adapter. Month names
  and local formats are the host's job.
- Native shortcuts for traversals. One has to keep the scoped `Iterate`, the order of the callbacks and
  where they stop.
