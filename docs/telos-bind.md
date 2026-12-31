# `telos bind`: host bindings and the generator interface

`telos bind` turns a checked Telos program into code a host application compiles
against: one function per entry, an interface per effect the host implements, and the
types and errors that cross the boundary. It reads the program's
[host contract](host-contract.md) (the document `telos inspect --json` prints) and hands it to
a **target**, a code generator compiled into the `telos` binary. This page covers the
command, the output directory it manages, and the interface a target implements.

```sh
mise run telos:bind --target outline --out gen/ app/main.telos
mise run telos:bind --target outline --out gen/ --entry checkout app/main.telos
mise run telos:bind --target outline --out gen/ --check app/main.telos   # CI
mise run telos:bind --target typescript --out src/gen/ app/main.telos
mise run telos:bind --target blood --option namespace=game.script --out game/script/ rules.telos
mise run telos:bind --list-targets
```

Targets in this build:

| Target       | Status                                                                                            |
| ------------ | ------------------------------------------------------------------------------------------------- |
| `outline`    | Markdown description of the host surface and its host names; the reference target                 |
| `typescript` | TypeScript on telos-js: Promises, `AbortSignal` cancellation ([below](#typescript-and-effect-ts)) |
| `effect-ts`  | Effect on telos-js: services, typed errors, interruption ([below](#typescript-and-effect-ts))     |
| `blood`      | Blood, for a native host: structs, services and typed calls ([below](#blood))                     |

## The command

```text
telos bind --target TARGET --out DIR [--entry NAME]... [--option KEY=VALUE]...
           [--force | --check] FILE
telos bind --list-targets
```

`FILE` loads as `telos inspect` loads it (module graph, checker gate; `-` is standard
input); only a verified program is bound, and nothing runs. Flags may come anywhere and
take their value as the next argument or after `=`; `--` ends them.

**Entries.** Without `--entry`, every function of the entry module is bound, except
those the contract marks `unsupported` (a function-typed parameter, say): each of those
is skipped with a note on stderr, and the contract is rebuilt for the rest, so the
bindings hold exactly what the bound entries reach. With `--entry NAME` (repeatable),
just those entries are bound, and one the contract cannot bind is an error (69) rather
than a skip. A name that is not a function of the entry module is 64, as with `inspect`.

**Options.** `--option KEY=VALUE` (repeatable) passes a setting to the target. A key the
target does not declare is refused (64) before the target runs; `--list-targets` lists
each target's keys.

**Output.** `DIR` is created if missing. On success `bind` prints one line per file it
touched, `created`, `updated`, `removed` or `replaced PATH`, and a count of files left
unchanged. A run that changes nothing prints only the count.

**`--check`** writes nothing. It exits 0 when `DIR` holds exactly what `bind` would write
(each file and the manifest, byte for byte) and 1 otherwise, listing each file that is
`missing`, `out of date`, `no longer generated`, or in conflict. Use it in CI to catch
bindings that fell behind their script.

### Exit statuses

| Status | Meaning                                                                        |
| ------ | ------------------------------------------------------------------------------ |
| 0      | bindings written (or `--check`: current)                                       |
| 1      | `FILE` rejected or unreadable; `--check`: stale                                |
| 2      | `FILE` incomplete                                                              |
| 64     | usage: a bad flag, an unknown target, entry or option, an invalid option value |
| 69     | an entry or type the target cannot bind                                        |
| 70     | internal error                                                                 |
| 73     | files in the way in `DIR`; nothing was written                                 |
| 74     | writing `DIR` failed                                                           |

## The output directory

`bind` owns the files its **manifest**, `DIR/telos-bind.json`, lists, and no others:

```json
{
  "manifest": "telos.bind-manifest",
  "version": 1,
  "target": "outline",
  "module": "main",
  "entries": ["account", "charge", "lines", "peek", "restock"],
  "options": {},
  "contract": { "version": 1, "fingerprint": "fnv1a64:02f7c80a3da04367" },
  "compatibility": { "implementation": "telos 0.0.0", "std": "0.4.0" },
  "files": [{ "path": "outline.md", "digest": "fnv1a64:357832aed5a3c9ec" }]
}
```

`contract.fingerprint` identifies the bound interface (see below); each file's `digest`
is that of the bytes `bind` wrote. A run compares the directory with what it would
write:

| Found at a path                                      | Without `--force`     | With `--force` |
| ---------------------------------------------------- | --------------------- | -------------- |
| nothing                                              | created               | created        |
| exactly the new contents                             | unchanged             | unchanged      |
| a file the manifest lists, unedited (digest matches) | updated               | updated        |
| a file the manifest does not list                    | **conflict**: foreign | replaced       |
| a file the manifest lists, edited since              | **conflict**: edited  | replaced       |
| a listed file no longer generated, unedited          | removed               | removed        |
| a listed file no longer generated, edited            | **conflict**: kept    | kept           |
| a symbolic link, a directory, or a path below a file | **conflict**: blocked | **blocked**    |
| any other file in `DIR`                              | left alone            | left alone     |

A manifest that does not parse, or that names a path outside `DIR`, is foreign: nothing
it lists is trusted. On any conflict nothing is written (73). Otherwise each file is
written to a temporary name beside it and renamed into place, removals follow, empty
directories left by removals go, and the manifest is written last. A run interrupted
part way leaves files the next run either recognizes (they match) or reports.

So generated files can be committed and diffed, regenerated freely, and kept apart from
handwritten code in the same directory; a hand edit to a generated file is never lost
silently.

## Fingerprints and compatibility

A contract's **fingerprint** is `fnv1a64:` and 16 hex digits over its canonical JSON
(keys sorted, no whitespace) without the `compatibility` field. It changes when the
interface changes (an entry, a parameter's name or type, an effect, a type, an error)
and not when formatting or the producing implementation does. FNV-1a 64 is a change
detector, not a security boundary, and no binding relies on it: the bindings embed the
canonical contract and compare it with the loaded
program's section by section (see each target). Every generated file starts with a header naming the
target, module, entries, contract version and fingerprint, and the implementation and
`std` versions.

A generator reads contract version 1 and ignores unknown fields, so a field added within a
version does not break existing targets; a change existing readers would misread bumps the
version (see [host-contract.md](host-contract.md#format)).

## `typescript` and `effect-ts`

Both targets write one file, `index.ts`, on the telos-js runtime (the Wasm build of
the runtime): `typescript` imports `telos-js/bind`, `effect-ts` imports
`telos-js/bind/effect` and `effect`. `--option package=SPECIFIER` replaces `telos-js`
(a workspace alias, say). `examples/checkers/checkers.ts` is a host on the
`typescript` bindings in `examples/checkers/bindings/`.

```ts
import { sharedTelosWasm, memoryModules } from "telos-js";
import { bind } from "./bindings/typescript/index.ts";

// Load the script under the module id `telos bind` used (the file's stem).
const program = sharedTelosWasm().loadModulesSync("checkers", memoryModules({ checkers: source }));
const checkers = bind(program); // throws ContractMismatch when the bindings are stale
const board = checkers.newBoard(); // pure entries are synchronous
await checkers.play({ Terminal: { readLine: () => none, write: (t) => void out.push(t) } });
```

**Values.** `Int` is `bigint` (no precision is lost), `Float` is `number`, `String`,
`Bool` as themselves, `Unit` is `undefined` (`void` as a result), a tuple is a readonly
array, a list a `ReadonlyArray`, a record a readonly object with camelCase keys (a
reserved key gets `_`: `class` is `class_`). A union is a tagged object
(`{ _tag: "Man", _0: Player }`) with a constructor object of the same name
(`Piece.Man(Player.White)`, `Player.White`); an error is the same in `typescript` and a
`Schema.TaggedError` class in `effect-ts`. An option and a result are `$t.Option` /
`$t.Result` tagged objects in `typescript` and Effect's `Option` / `Result` in
`effect-ts`. An opaque type of another module (`Account@ledger`) is an
`Opaque<"Account@ledger">`: the host holds it and passes it back, and cannot build or
open it. A type variable the contract leaves open is the raw runtime `Value`. An error set
that callers add errors to (`Result<Int, 'a>`, `Result<Int, E>`) has every error that the
binding has a type for, and `$t.Variant` for the others:
`api.safe($t.err($t.errorValue("Boom", 3n)))`, with `$t` for `telos-js/bind`.

**Codecs.** Every declaration gets a codec (`Piece$`) that checks a value both ways:
an argument or an operation's answer the host builds wrong (`row: 1` for a `bigint`
field, a tag the union lacks) is refused with its path (`square.row: expected an Int`)
before the program sees it, and a value the program sends that the binding cannot read
is an error rather than a cast. A tuple or record inside another one has a type and a codec
of its own at the top of the module (`$Shape1`, `$shape1`); signatures show it in full.

**Entries.** One method per entry, named by the [naming rules](#naming-and-escaping).
An entry that needs no host effects is a synchronous call (`checkers.cell(board, sq)`).
One that requires effects takes its handlers keyed by the effects' host names, then
`{ signal?, limits? }`, and returns a `Promise`. The program is granted exactly the
effects the entry requires. In `effect-ts` an entry is an `Effect` (a zero-argument
entry is the `Effect` itself, not a function returning one), requiring the services of
its effects; an entry returning `Result<A, E>` succeeds with `A` and fails with `E`,
beside `TelosRuntimeError` (the script failed) and `TelosHostError` (a value did not
fit, a service failed outside its typed errors).

**Effects.** `typescript`: an interface per effect (generic ones keep their parameters),
one method per operation taking the payload and an `OperationContext` whose `signal`
aborts when the run doesn't need the answer any more, because the run or only the task that asked was
cancelled; it returns the answer or a `Promise` of it. An entry that needs `Settings<Int>` and `Settings<String>` takes one
`Settings<bigint | string>`, and `types` of the `OperationContext` says which one asks
(`["Int"]`). An answer of the other type is refused.
`effect-ts`: a `Context.Service` per effect an entry requires, its members `Effect`s
(an operation without parameters is an `Effect` value); an operation answering
`Result<A, E>` is an `Effect<A, E>`, its failure the `Err`. A generic effect's service
has the arguments the entries use it with (`Store<Sku, Int>` gives
`get_: (key: string) => Effect<Option<bigint>>`), [one instance to a binding](#remaining-limitations).
Effects of other modules keep their identity: the same-name fixture's
`Log@audit` is `AuditLog`, granted under the key `Log@audit`.

**Cancellation and cleanup.** Aborting `options.signal` (`typescript`) or interrupting
the fiber (`effect-ts`) cancels the run: the script's releases (`bracket`) run, and the
requests they make are answered by the same handlers, with a fresh signal; the call then
rejects with the signal's reason. An acquire that has begun finishes first
([§9.7](../spec/09-concurrency.md#97-acquiring-and-releasing)): the signal of its handler isn't
aborted, or its fiber isn't interrupted, and what it answers is released. So a slow acquire
delays the end of a cancelled run. A handler that throws or fails cancels the run the same
way and its error is the run's. The execution is freed however the run ends.

**The contract check.** `bind(program)` (`effect-ts`: the `bind` Effect, or `layer`
giving the `<Module>Service`) first compares the program's host contract for the bound
entries with the one embedded in the file, section by section: the module, each entry,
effect, type and error, as a host depends on them (names, parameters, types,
alternatives, owners, instances). The fingerprint is not trusted for this: a stale
binding or the wrong program fails with `ContractMismatch`, whose `differences` name
each section (`entry abs changed at params[0].name`, `effect Terminal changed at
operations (length 2 -> 3)`, `entry abs is gone`), before anything runs. Descriptions
the contract carries only for readers (`compatibility`, printed types, `written`
aliases, visibility) and fields added within contract version 1 are ignored, as are
entries the binding does not hold.

An alias is used by name only where the source wrote it directly (`sku: Sku`, not inside `List<Sku>`).

## `blood`

For a program written in Blood that Telos runs inside of, like a game's engine. The host keeps its
data in its own arrays, and the types that it shares with a script are declared once, in the script.
`examples/engine` is a small one: run `examples/engine/run.sh`.

```telos
type Position = { x: Float, y: Float }

type Velocity = { x: Float, y: Float }

effect World = At(entity: Int) -> Position | Turn(entity: Int, to: Velocity) -> Unit

pub fn drift(p: Position, v: Velocity, dt: Float) -> Position {
    { x: p.x + v.x * dt, y: p.y + v.y * dt }
}

pub fn halt(entity: Int) -> () requires World {
    World.Turn(entity, { x: 0.0, y: 0.0 })
}
```

The target writes one file, `<module>.blood`, in the namespace that `--option namespace=NAME` gives
(the module's name by default). Put it in the folder of that namespace. The host uses it like this:

```blood
layer Field(things: view Things): script.World {
    fn at(entity: i64) -> script.Position fails { bound.Stop } { things.positions[place(things, entity)?] }
    fn turn(entity: i64, to: script.Velocity) fails { bound.Stop } { things.velocities[place(things, entity)?].set(to) }
}

let rules = script.load("rules.telos")?
things.positions[i] = rules.drift(things.positions[i], things.velocities[i].get(), dt)?
provide { Field(things) } { rules.halt(3)? }
```

**Values.**

| Telos                                    | Blood                                                                                |
| ---------------------------------------- | ------------------------------------------------------------------------------------ |
| `Int`                                    | `i64`. One that needs more bits is an error                                          |
| `UInt8`, `Int32`, ...                    | `u8`, `i32`, ...                                                                     |
| `Float`, `Bool`, `String`, `Unit`        | `f64`, `bool`, `str`, `()`                                                           |
| `Range`                                  | `bound.Range`                                                                        |
| a tuple, `List<T>`, `T?`, `Result<T, E>` | a tuple of 2 to 6, `Vec<T>`, `Option<T>`, `Result<T, E>`                             |
| a record that an alias names             | a struct of that name, its fields in the order they were written                     |
| any other record                         | a struct named after its fields: `{ enum: Int, namespace: Bool }` is `EnumNamespace` |
| a union                                  | an enum                                                                              |
| an error                                 | a struct, and several of them as one value an enum, `FullOrLost`                     |
| an opaque type of another module         | a struct that the host can hold and give back, and can't open                        |
| a type variable                          | `embed.HostValue`                                                                    |
| an error set that callers add errors to  | an enum `AnyError`: one of the errors here, or `Other(bound.AnyError)` with its name |

`Position` and `Velocity` above are one type to Telos, since an alias is only a name, and two structs
in Blood. The bindings go by the name that is written at each place. Structs and enums derive `Copy`
and `Eq` where they can.

Blood has no generic enum that holds itself, so `Tree<Int>` is an enum of its own, `TreeInt`.
Other generic types stay generic.

**Effects.** Each effect that an entry requires is a `service`, and the host writes a `layer` for it.
An operation that answers `Result<A, E>` returns `A` and `fails` with `E`. An operation may also
fail with `bound.Stop`, for a request that has no answer (there's no such entity). That ends the
run: the script's releases (`bracket`) run first, and the call fails with the reason
(`World.At: there is no entity 9`). An operation that answers `Never` always ends it.

**Entries.** Each is a function on `Script` that `needs` the services of its effects. An entry that
returns `Result<A, E>` returns `A` and `fails` with `E`, beside `embed.CallError` for a script that
failed or a value that didn't fit, with its path: `World.At: answer.y: a Float is finite, got NaN`.
A call holds the thread until it's done.

**The contract check.** `load(path)` checks the script and compares it with the contract that the
bindings were made from. `bound.LoadError.Stale` says what changed: ``entry drift was `...` and is
`...` ``. A script with a new body, or more entries, still loads. `bind(program)` takes a
program that is loaded already: `bound.Program.of_text(name, text)` loads one from memory.

**Changes while the host runs.** `bound.Live<script.Script>` has the script and goes on with what its author saves, as long as it still fits
the bindings ([how](embedding.md#blood)). A change to what the host depends on needs `telos bind` again and a new build, and until then the old
script goes on.

**Errors.** `rules.explain(e)` says where in the script a call failed: `rules.telos:22:17: error[host-call]: World.At: there is no entity 9`.

**Speed.** A `Script` keeps one machine and empties it before each call, and values go straight between
Blood's and the machine's memory. On a 4-core cloud machine a call of `drift`, with two records in and
one out, takes about 0.45 µs, where `embed.Program.call`, which copies the machine, takes about 5.5 µs. A request
that the host answers takes about 0.16 µs. For a script that computes a lot in one call,
`Program.use_native` makes machine code, which needs `rt.Code.Real` provided in `main`. Every other
host provides `rt.Code.None`.

**Many things at once.** To run a function on thousands of rows in every frame, or to load types that weren't known when the host was
built, see [functions over columns](columns.md).

**Memory.** `Program.limit_memory(bytes)`, before `bind`, holds every call to that much
([a memory limit](embedding.md#a-memory-limit)). One that needs more ends with `embed.CallError.Limit`, without
its cleanup, and the next one starts afresh.

**Depending on Telos.** The generated code uses the package in `blood/`. Blood takes it from a folder in
the same workspace, so have a checkout of Telos (a Git submodule, say) beside the host's package:

```text
workspace.blood      Workspace { members: ["game", "telos/blood"] }
game/package.blood   deps: [Dep { name: "telos", source: .Path { path: "../telos/blood" }, allow_ffi: true }]
telos/               the checkout
```

It can't be a Git dependency yet. Blood wants every namespace of one to start with the package's
name, and Telos's are `rt`, `check` and so on.

## Remaining limitations

What the targets do not do yet, across the board:

- **No host value for some types.** Functions, capabilities, views and open records
  cannot cross the boundary: an entry with one is skipped with a note (refused, 69,
  with `--entry`); nothing is stubbed.
- **Generic entries.** Type parameters of an entry are not bound: the values are raw
  `Value`s, or `embed.HostValue`s in Blood. The runtime still checks every value.
- **Effect TS and Blood: one instance per effect.** A service has one shape, so a
  generic effect used at two instances (`Store<String, Int>` by one entry,
  `Store<Int, String>` by another) is refused (69) for the whole bind, even without
  `--entry`; bind those entries into separate directories. An entry that needs both itself
  can only be bound with `typescript`, which keeps such effects generic.
- **Effect TS: one program per context.** Service keys are
  `telos-bind/<module>/<effect>` and the bound API is one `<Module>Service`, so an
  Effect context holds one loaded program per binding: two programs bound with the
  same bindings (two games, say), or two scripts whose module ids and effect names
  coincide, cannot be provided side by side in one context. Use `bind(program)`
  directly per program, or provide each layer in its own scope.
- **Blood: some shapes.** A tuple of more than 6 and a `Result` with no errors inside another
  type are refused (69). An artifact from `telos compile` can't be bound, as it doesn't hold its contract.
- **Module ids.** A program has to be loaded under the module id `telos bind` saw (the
  file's stem); `load(source)` names its module `main`. A stem that is not a usable identifier still binds: names are escaped
  in comments and string literals ([Naming and escaping](#naming-and-escaping)).
- **The contract check is about shape.** It catches a stale binding, not a script
  that keeps the interface and changes behavior; it is not an integrity check.

## Writing a target

A target is a function in `blood/bind/` from a host contract to files, compiled into the
`telos` command. There are no external or executable plugins: a target is reviewed and
tested with the rest. Adding one takes three steps in `blood/bind/generator.blood`:

1. A variant of `Target`, its name in `targets()` and `Target.name`, and its
   `Target.description`, which `--list-targets` prints.
2. Its `--option` settings, if it has any, in `Target.options`. `generate` refuses other keys.
3. An arm in `generate` that gives its file:

```blood
.Plain => GeneratedFile { path: "index.ts", contents: plain(c, options)? }
```

### What a target is given

- `c: Contract`, the contract of the selected entries (`blood/bind/model.blood`): `entries`
  in the contract's order, `effects`, `types` and `errors` by id, sorted, each type a `Type`
  tree. Every entry in it is supported. It is read from the JSON document, so a target does
  not touch the checker or the runtime.
- `options: Options`, the `--option` settings; `Options.get(key)` returns one.

Useful helpers on the model: `Contract.operation_owner(effect, op)` (the interface an
included operation comes from) and `Type.text()` (Telos syntax, for comments and messages).

### What a target returns

`Bindings`: files by path relative to `DIR`. A path is `/`-separated, relative, without `.`
or `..` segments, backslashes or `:`, and not the manifest's name.

### The rules a target keeps

1. **Pure and deterministic.** Read nothing, run nothing, write nothing; the same
   contract and options give the same bytes. The framework writes the files. Iterate the contract's
   maps in their (sorted) order and entries in contract order.
2. **No placeholders.** A shape the target cannot express yet is
   `GenerateError.Unsupported` (exit 69), never stub code that
   compiles and fails later.
3. **Header.** Each generated file starts with `header(target, c, mark)` in
   the language's line comment, so a reader sees where it came from and that it is not
   for hand edits.
4. **Names** follow `blood/bind/names.blood` (below), so the outline shows the names
   every target uses.

The `outline` target (`blood/bind/outline.blood`) is the worked example; its output for
the inventory fixture is recorded in `test/fixtures/contract/inventory/outline.md`.

## Naming and escaping

`blood/bind/names.blood` gives every target the same host names for the same Telos names:

1. **Words.** A name splits into lowercase words at non-alphanumeric characters
   (`_ / @ - . '`) and at case changes: `restock_all`, `RestockAll`, `restockAll` all
   give `restock all`; `HTTPServer` gives `http server`; digits stay with the word
   before them (`utf8`).
2. **Case.** The target joins the words in its convention (`Snake`, `Camel` or
   `Pascal`). Entries and operations are functions (`camelCase` in TypeScript); effects, types, errors
   and constructors are `PascalCase`. Blood's entries, operations and fields are `snake_case`.
3. **Characters.** Anything but letters, digits and `_` becomes `_` (non-ASCII letters
   stay); an empty name or one starting with a digit gets a
   leading `_`.
4. **Reserved words** (`TYPESCRIPT_RESERVED`, `BLOOD_RESERVED`) get a trailing `_`: `type` is `type_`,
   `default` is `default_`.
5. **Collisions** in one host scope go through a `Scope`: the first claim keeps its
   name, later ones get `_2`, `_3`, ..., in contract order.
6. **Other modules.** `DeclarationNames` names each declaration by its own name,
   qualified by its module's words only when another declaration in the contract has
   the same name: `Account@ledger` is `Account`, or `LedgerAccount` beside a local
   `Account`.
7. **Positional fields** are `_0`, `_1`, ... by position; named fields go through
   rules 2 to 4.
8. **Text from the contract** in generated code is escaped: in a string literal by the
   language's escapes (JSON for TypeScript, which also escapes U+2028 and
   U+2029), and in a comment by `comment`, which writes control characters and
   line separators as `\u{XXXX}` (TypeScript also breaks `*/`). A module id comes
   from a file's stem and may hold any character; it can end neither.

## Testing

```sh
(cd blood && blood test bind)  # the model, names, manifest, overwrite rules and the command
(cd blood && blood test bound) # blood bindings, executed
vitest run test/bind.test.ts   # typescript and effect-ts bindings, executed
```

Three contracts and an outline are recorded in `test/fixtures/contract/`: the inventory
fixture (generic and included effects, an imported opaque type, aliases, errors and an
unsupported entry), the same-name fixture and the checkers example. `test/bind.test.ts`
compares `telos inspect --json` and the outline target with them. A new target should bind
the fixtures and compile (or type-check) what it writes. The
`typescript` and `effect-ts` bindings of checkers, the inventory and same-name
fixtures and `test/fixtures/bind/shapes` are committed, type-checked by
`mise run typecheck` and run by `test/bind.test.ts`. The `blood` bindings of the same, and of
`test/fixtures/bind/crossing`, are in `blood/bound/fixtures`, and `blood/bound/bound_tests.blood` runs them.

`mise run bind:examples` regenerates every committed binding, those of `examples/tui` too; after it, `git status`
shows nothing when the committed files are current.
