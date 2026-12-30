# Host contracts

A host contract is what a host needs to know to call a checked Telos program: its
entries, their parameter and result types, the effects the host must grant, and the
effects, types and errors those entries reach. It is a JSON document, read off the
checker's report without running anything, and the input for host bindings
(TypeScript and Effect TS generators, through `telos bind`: see
[telos-bind.md](telos-bind.md)) and for dynamic inspection from JS.

```sh
mise run telos:inspect --json app/main.telos                 # every function of main.telos
mise run telos:inspect --json --entry checkout app/main.telos
```

Without `--json`, `telos inspect` prints [what a host has to implement](cli.md#what-a-host-has-to-implement), for people.

`telos inspect` loads the program as `telos run` does (module graph, checker gate).
Only a verified program (warnings allowed) has a contract; a rejected one prints its
diagnostics on stderr and exits 1, an incomplete one exits 2, and an `--entry` that is
not a function of the entry module exits 64. From JS, `Program#contract(entries?)`
returns the same document (the `contract` operation of the [Wasm protocol](wasm-protocol.md)). The builder is
`blood/contract/`.

## From JavaScript and Effect

The Wasm module sends the document compactly; `telos inspect --json` pretty-prints the same
keys in the same order (test/wasm-contract.test.ts checks the recorded fixtures under
`test/fixtures/contract/*/contract.json` byte for byte).

```ts
import * as Telos from "telos-js/effect";

const contract = Effect.gen(function* () {
  const program = yield* Telos.loadModules("main", loader); // freed with the scope
  return yield* Telos.contract(program, ["checkout"]);
}).pipe(Effect.scoped, Effect.provide(Telos.layerDefault));
```

- `Program#contract(entries?)` ("telos-js/wasm") returns the document as the module
  sends it, typed `HostContract`, without validating it.
- `contract(program, entries?)` ("telos-js/effect") decodes it with the `HostContract`
  schema: it fails with `HostContractInvalid` for another format version, and with
  `TelosHostError` for a name that is not a function of the entry module or a
  program whose scope has closed.
- `decodeHostContract(json)` validates a document from elsewhere (a saved
  `telos inspect --json` output). The schemas (`HostContract`, `ContractEntry`,
  `ContractEffect`, `ContractType`, ...) ignore fields they do not know.

The keys of `effects` are the capability names a host grants and handles: for an
entry that reaches the entry module's `Log` and an imported `Log`, `requires` is
`["Log", "Log@audit"]` and the host answers requests whose `effect` is `Log@audit`.

## Format

Format `telos.host-contract`, version **1**. The version changes when a field changes
meaning or is removed; new fields may be added within a version, so readers ignore
fields they do not know. Output is deterministic: the same program gives the same
bytes (`entries` are in name order, or in the order `--entry` / `entries` gives;
the maps are sorted by key; fields and alternatives keep declaration order;
operations list an effect's own, then its included ones).

```jsonc
{
  "contract": "telos.host-contract",
  "version": 1,
  "compatibility": { "implementation": "telos 0.0.0", "std": "0.4.0" },
  "module": "main", // the entry module
  "modules": [
    { "id": "main", "role": "entry" },
    { "id": "ledger", "role": "import" },
  ],
  "entries": [/* Entry */],
  "effects": { "Store": {/* Effect */} },
  "types": { "Account@ledger": {/* Type */} },
  "errors": { "Missing": {/* Error */} },
}
```

`compatibility.implementation` names the implementation and version that produced
the document; `compatibility.std` the bundled standard library. A generator records
both next to the bindings it writes, so a later load can tell whether they still match.

### Names and modules

Keys of `effects`, `types` and `errors` (and every reference to them: `ref`, `errors`,
`requires`, `effect`, `includes`, `owner`) are the declaration's name in the linked
program: plain for the entry module and built-in modules, `name@module-id` for an
imported module (`Account@ledger`, `Shape@geometry/shapes`) and for a type, error or
effect of the entry whose name an imported module uses for the prelude's (`File@main`).
Each declaration also carries:

| Field        | Meaning                                                                                      |
| ------------ | -------------------------------------------------------------------------------------------- |
| `name`       | the name its own module gives it                                                             |
| `module`     | the module id; `telos` for the implementation's own declarations (`Wait`, `Iterate`, `File`) |
| `visibility` | `public`, `private` or `opaque` (`pub opaque type`)                                          |

`modules[].role` is `entry`, `import` or `builtin`. Only `std/module` is `builtin`, the other library
modules are imports. A library module that the checker asks without an import, such as `std/equal`
for `==`, is listed when an entry reaches it.

### Types

A type is an object with a `kind`:

| `kind`                                                     | Fields                            | Telos type                                                              |
| ---------------------------------------------------------- | --------------------------------- | ----------------------------------------------------------------------- |
| `int`, `float`, `string`, `bool`, `unit`, `never`, `range` |                                   | the primitive                                                           |
| `fixed_int`                                                | `name`                            | `Int8` to `UInt64`                                                      |
| `tuple`                                                    | `items`                           | `(A, B)`                                                                |
| `list`                                                     | `item`                            | `List<T>`                                                               |
| `option`                                                   | `item`                            | `T?`                                                                    |
| `result`                                                   | `ok`, `errors` (keys of `errors`) | `Result<T, E1 \| E2>`, `open` or not (below)                            |
| `error`                                                    | `errors`                          | a reified error value, `open` or not (below)                            |
| `record`                                                   | `fields` (sorted by name), `rest` | `{ a: Int, ..r }`; `rest` is `null` when closed                         |
| `named`                                                    | `ref` (key of `types`), `args`    | a tagged union applied to arguments                                     |
| `var`                                                      | `name`                            | a type variable                                                         |
| `function`                                                 | `params`, `result`, `requires`    | a function value; with `type_params` for a generic one, `fn<A>(A) -> A` |
| `capability`                                               | `effect`                          | an effect used as a value                                               |
| `view`                                                     | `name`                            | `Stepped` or `Scalars`                                                  |
| `internal`                                                 | `of`, `text`                      | a handler, configuration, request description or row: no host value     |
| `unknown`                                                  |                                   | not established (never in a verified program's entries)                 |

Aliases are transparent: types are expanded. The annotation as its author wrote it
is kept beside the type as `written` (parameters, payloads) or `written_result` /
`written_answer`, with linked names; an alias it names is listed in `types`.

Type variables: a declaration's written parameters keep their names (`K`, `V`); an
inferred variable is `'a`, `'b`, ... in order of appearance, named consistently
across one entry's `params`, `result` and `instances` and matching its `type`
string.

Open error sets: `"open": true` beside `errors` says that callers choose what else is in
the set, as for the argument of `fn next(r) { r! + 1 }` or a type parameter `E` in
`Result<Int, E>`. A host can pass any error of the program there, and has
to expect any in a result. `errors` then holds the ones that the type names. A closed set
has no `open`, so `"errors": []` alone is `Never`. The variable of an open set is in
the entry's `type` string (`Result<Int, 'a>`) and not in its `type_params`.

### Entry

```jsonc
{
  "name": "restock", "module": "main", "visibility": "public",
  "type": "fn(String, Int) -> Result<Int, Missing>",
  "type_params": [],
  "params": [{ "name": "sku", "type": { "kind": "string" }, "written": "Sku" }, ...],
  "result": { "kind": "result", "ok": { "kind": "int" }, "errors": ["Missing"] },
  "written_result": "Result<Int, Missing>",
  "requires": ["Store", "Log"],
  "row": "declared",
  "instances": [{ "effect": "Store", "args": [{ "kind": "string" }, { "kind": "int" }] }],
  "callback_params": [],
  "start": "start",
  "unsupported": []
}
```

- `requires`: the effects the host grants to start the entry, as
  `Program#signature` reports them: the written row in its order (`row: "declared"`)
  or the inferred row sorted (`row: "inferred"`). A type parameter in a written row
  (`requires R`) is not listed: it stands for the effects of callbacks.
- `instances`: the type arguments of each generic effect in the row
  (`requires Store<Sku, Int>`, or exported by inference). An entry can need one effect at several
  types. A request then says which instance asks: its `types` are the arguments as `type` spells
  types, `["String", "Int"]` here, and the answer is checked against that instance. A type
  parameter of the entry is `_`, because only the caller knows it, and the answer can be anything
  there. So are the errors that callers add to an open set: `Result<Int, Missing | _>`. A request of an effect without type parameters has no `types`. A host grants the effect,
  so a grant covers all its instances.
- `callback_params`: parameter indexes whose callbacks' requirements become the
  call's (the row is polymorphic in them).
- `start`: `call` for an entry with no requirements (`Program#call`), else `start`.
- `unsupported`: why a host cannot call the entry with host values, one reason per
  parameter (a function, handler, capability or view has no host value, nor has a union
  or an error with one inside).
  Empty for an ordinary entry. Generators skip or flag such entries rather than guess.

Entries are the functions of the entry module, private ones included (a host may
call any of them); `--entry` / `entries` selects some. Implementations
are not entries.

### Effect

`type_params`, `keys` (how many leading parameters are keys, §5.6.6), `includes`
(the interfaces it includes, §5.6.5) and `operations`: `{name, params, answer,
written_answer}`, the own and included operations, with type parameters as `var`s.

### Type

A tagged union: `kind: "union"`, `type_params`, and `alternatives`: `{name, owner,
fields}` where `owner` is the union that declares the constructor (it differs after a
spread). For an `opaque` type of another module `alternatives` is `null`: the host
holds such values but cannot build or open them. An alias: `kind: "alias"`,
`type_params`, `target`, and `written`, the target as its author wrote it.

### Error

`fields`: the payload fields.

## Reachability

`effects`, `types` and `errors` hold exactly what the selected entries reach: the
types of their parameters and results, the effects of their rows and instances, and
from there operation payloads and answers, union alternatives, error payloads and
included interfaces. The constructors of another module's opaque type are not
followed. A declaration nothing reaches is left out.
