# `telos bind`: host bindings and the generator interface

`telos bind` turns a checked Telos program into code a host application compiles
against: one function per entry, an interface per effect the host implements, and the
types and errors that cross the boundary. It reads the program's
[host contract](host-contract.md) (the document `telos inspect` prints) and hands it to
a **target**, a code generator compiled into the `telos` binary. This page covers the
command, the output directory it manages, and the interface a target implements.

```sh
mise run telos:bind --target outline --out gen/ app/main.telos
mise run telos:bind --target outline --out gen/ --entry checkout app/main.telos
mise run telos:bind --target outline --out gen/ --check app/main.telos   # CI
mise run telos:bind --target typescript --out src/gen/ app/main.telos
mise run telos:bind --list-targets
```

Targets in this build:

| Target       | Status                                                                                            |
| ------------ | ------------------------------------------------------------------------------------------------- |
| `outline`    | Markdown description of the host surface and its host names; the reference target                 |
| `typescript` | TypeScript on telos-js: Promises, `AbortSignal` cancellation ([below](#typescript-and-effect-ts)) |
| `effect-ts`  | Effect on telos-js: services, typed errors, interruption ([below](#typescript-and-effect-ts))     |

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
| 70     | internal error (a generator broke its contract)                                |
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
  "contract": { "version": 1, "fingerprint": "fnv1a64:84f551ed7dedfec7" },
  "compatibility": { "implementation": "telos 0.0.0", "std": "0.4.0" },
  "files": [{ "path": "outline.md", "digest": "fnv1a64:227deb99abb65a18" }]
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
detector, not a security boundary, and no binding relies on it: the `typescript`
and `effect-ts` bindings embed the canonical contract and compare it with the loaded
program's section by section (see each target). Every generated file starts with a header naming the
target, module, entries, contract version and fingerprint, and the implementation and
`std` versions.

A generator reads contract version 1. A document of another version is refused
(`host contract version N is not supported`), and unknown fields are ignored, so a
field added within a version does not break existing targets; a change existing readers
would misread bumps the version (see [host-contract.md](host-contract.md#format)).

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
open it. A type variable the contract leaves open is the raw runtime `Value`.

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
aborts when the run is cancelled and doesn't need the answer any more; it returns the answer
or a `Promise` of it.
`effect-ts`: a `Context.Service` per effect an entry requires, its members `Effect`s
(an operation without parameters is an `Effect` value); an operation answering
`Result<A, E>` is an `Effect<A, E>`, its failure the `Err`. A generic effect's service
has the arguments the entries use it with (`Store<Sku, Int>` gives
`get_: (key: string) => Effect<Option<bigint>>`), so `effect-ts` refuses (69) entries
that use one effect at two instances: bind them into separate directories with
`--entry`. Effects of other modules keep their identity: the same-name fixture's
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
entries the binding does not hold. The program has to be loaded under the module id
`telos bind` saw: `load(source)` names its module `main`.

Limits: functions, capabilities, views and open records have no host value, so an entry
with one is skipped (or refused with `--entry`); type parameters of an entry are not
bound (its values are raw `Value`s); an alias is used by name only where the source
wrote it directly (`sku: Sku`, not inside `List<Sku>`); `typescript` and `effect-ts`
bindings are regenerated, never edited: `mise run bind:examples` regenerates the
committed ones, and `test/bind.test.ts` fails when one is stale.

## Remaining limitations

What the targets do not do yet, across the board:

- **No host value for some types.** Functions, capabilities, views and open records
  cannot cross the boundary: an entry with one is skipped with a note (refused, 69,
  with `--entry`); nothing is stubbed.
- **Generic entries.** Type parameters of an entry are not bound in `typescript` and
  `effect-ts` (the values are raw `Value`s). The runtime still checks every value.
- **Effect TS: one instance per effect.** An `effect-ts` service has one shape, so a
  generic effect used at two instances (`Store<String, Int>` by one entry,
  `Store<Int, String>` by another) is refused (69) for the whole bind, even without
  `--entry`; bind those entries into separate directories. `typescript` keeps
  such effects generic.
- **Effect TS: one program per context.** Service keys are
  `telos-bind/<module>/<effect>` and the bound API is one `<Module>Service`, so an
  Effect context holds one loaded program per binding: two programs bound with the
  same bindings (two games, say), or two scripts whose module ids and effect names
  coincide, cannot be provided side by side in one context. Use `bind(program)`
  directly per program, or provide each layer in its own scope.
- **Module ids.** A program has to be loaded under the module id `telos bind` saw (the
  file's stem). A stem that is not a usable identifier still binds: names are escaped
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
3. An arm in `generate` that adds its files:

```blood
.Plain => out.add("index.ts", plain(c, options)?)?
```

### What a target is given

- `c: Contract`, the contract of the selected entries (`blood/bind/model.blood`): `entries`
  in the contract's order, `effects`, `types` and `errors` by id, sorted, each type a `Type`
  tree. Every entry in it is supported. It is read from the JSON document, so a target does
  not touch the checker or the runtime.
- `options: Options`, the `--option` settings; `Options.get(key)` returns one.

Useful helpers on the model: `Contract.operation_owner(effect, op)` (the interface an
included operation comes from), `Contract.written_alias(field)` (whether the source wrote
an alias, for a nicer host type name) and `Type.text()` (Telos syntax, for comments and
messages).

### What a target returns

`Bindings`: files by path relative to `DIR`, added with `Bindings.add(path, text)`. A
path is `/`-separated, relative, without `.` or `..` segments, backslashes or `:`, and
not the manifest's name; a path may not also be a directory of another. `add` refuses
others, so a target cannot write outside `DIR`.

### The rules a target keeps

1. **Pure and deterministic.** Read nothing, run nothing, write nothing; the same
   `Input` gives the same bytes. The framework writes the files. Iterate the contract's
   maps in their (sorted) order and entries in contract order.
2. **No placeholders.** A shape the target cannot express yet is
   `GenerateError.Unsupported` (exit 69), never stub code that
   compiles and fails later. Returning no files is an error.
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
   and constructors are `PascalCase`.
3. **Characters.** Anything but letters, digits and `_` becomes `_` (non-ASCII letters
   stay); an empty name or one starting with a digit gets a
   leading `_`.
4. **Reserved words** (`TYPESCRIPT_RESERVED`) get a trailing `_`: `type` is `type_`,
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
vitest run test/bind.test.ts   # typescript and effect-ts bindings, executed
```

Three contracts and an outline are recorded in `test/fixtures/contract/`: the inventory
fixture (generic and included effects, an imported opaque type, aliases, errors and an
unsupported entry), the same-name fixture and the checkers example. `test/bind.test.ts`
compares `telos inspect` and the outline target with them. A new target should bind
the fixtures and compile (or type-check) what it writes. The
`typescript` and `effect-ts` bindings of checkers, the inventory and same-name
fixtures and `test/fixtures/bind/shapes` are committed, type-checked by
`mise run typecheck` and run by `test/bind.test.ts`.

`mise run bind:examples` regenerates every committed binding; after it, `git status`
shows nothing when the committed files are current.
