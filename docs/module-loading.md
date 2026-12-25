# Host-defined module loading

Status: implemented for static imports (§11.5) in the native CLI and
the JS/Wasm and Effect APIs. Dynamic loading (§11.6) is follow-up work; see the end.

## The idea

The spec says a module's logical path "comes from the host" and that the host
"resolves the entry module and its transitive imports to a fixed graph before
checking the program" (§11.5). So loading is host-defined, but it is **not** a Telos
effect: a static import is resolved while the graph is prepared, before any checking
or execution, and the program cannot observe or handle it. Only dynamic loading
(`Module<T>`, §11.6) is an effect, answered by a handler or the host at run time.

Static loading is therefore an explicit **request/response protocol** between the
core and the host during graph preparation. The core never touches a file system or
a network; it asks, and the host answers. The shape follows the resolve/load split
of Node's module customization hooks
([`resolve`/`load`](https://nodejs.org/api/module.html#customization-hooks)) and of the
WHATWG/ECMAScript HostLoadImportedModule split between host resolution and
the language's graph semantics
([ECMA-262 §16.2.1.8](https://tc39.es/ecma262/#sec-HostLoadImportedModule)).

```text
core (blood/modules)                       host (CLI file system, memory, JS, ...)
--------------------                       ----------------------------------------
Resolve { importer, specifier, at }  --->  canonical ModuleId  (or a failure reason)
Load    { module }                   --->  { origin, text }    (or a failure reason)
... until no request is outstanding; then link -> one checked program
```

## Protocol

- **`Resolve`**: `importer` is the canonical id of the importing module (`None` for the
  entry), `specifier` is what the program writes after `import` (`counters/local`, a URL,
  anything), without quotes and unchanged, and `at` is the import's location. The host
  answers with a canonical **`ModuleId`**: its identity for the module, e.g. the
  root-relative logical path. Two specifiers that the host maps to one id are one module. Each distinct `(importer, specifier)` pair is asked once.
- **`Load`**: asked once per distinct `ModuleId`. The host answers with the source
  text and an **origin** (a file path or URL) that diagnostics name: the provenance.
- **Failures** (`not found`, `denied`, unreadable, anything the host decides) are
  answers too, carrying the host's reason. They become diagnostics at the import that
  needed the module (`unresolved-module`, `module-load-failed`).

The core is a **resumable state machine** (`ModuleGraph`): it hands out a batch of
pending requests, accepts answers in any order, and asks for more until the graph is
closed. A synchronous host (the CLI, tests) answers in a loop through the
`ModuleHost` trait; an asynchronous host (JS `fetch`, a bundler) keeps the graph
across awaits and answers whenever its promises settle. Nothing in the core blocks.
A host that already has every source (a preloaded bundle) answers from memory
(`MemoryHost`).

The core adds what the host cannot be trusted to do alone:

- **Dedup and caching**: one `Resolve` per `(importer, specifier)`, one `Load` per id.
- **Bounds**: a module count limit and the `u32` span space; a misbehaving host that
  invents ids forever is stopped with `too-many-modules`.
- **Cycles**: rejected in this revision (§11.5) with the cycle spelled out
  (`import-cycle: a -> b -> a`). Recursion inside one module stays legal.
- **Determinism**: the linked program does not depend on the order answers arrive.
  Spans, link order and names derive from the graph, not the arrival order.
- **Built-in modules**: `std` and `std/` belong to the language, not the host. The core answers
  every such import itself, before the host's `Resolve` is asked: `std/module`
  (it declares `Module<T>` and `LoadError`) and the standard library in `lib/std/`
  (`std/option`, `std/list`, ...), whose sources are compiled into the implementation.
  Their ids are reserved whoever resolves to them, a host's module cannot shadow
  one, and a `std/` path the library lacks is `unresolved-module` without asking
  the host. The CLI and the Wasm module therefore load the same library.
- **`import std`**: one module with every standard module as a member. The core finds the
  members that the importing file names (`std.list`) before anything is linked, and loads
  only those, so it costs what `import std/list` does. Other files can reach
  any member through a `pub import std`, so with one of those the core loads the members that
  any file of the graph writes after a dot.

## Linking

Checking and running stay single-program, so the
linker turns the module graph into one program.

- Each module is parsed with its own **span base**, so a span identifies one module
  and one offset. The entry module has base 0, so a single-file program has exactly
  the spans, diagnostics and names it had before modules. A `SourceMap`
  renders a span as `origin:line:col` of the right module.
- Every name is resolved per module (locals, then declarations and imports of the
  module) and every top-level declaration of a non-entry module gets a **stable
  linked name** `Name@module-id` (`Counter@counters`, `CountingFrom@counters/local`).
  `@` cannot occur in source names, so nothing collides; the entry module and
  `std/module` keep their plain names, so hosts call `main`, grant `Console` and handle
  `Module` as before. A host calls the entry module's functions only, never one by its linked name. An effect declared in another module reaches the host under its
  linked name, and so does one of the entry when a module it imports uses the
  prelude's effect of that name (`File@main`); the CLI grants it as `--grant util/words.Log` (the module id), as
  `words.Log` when no other module id ends in `words`, or by the linked name
  `--grant Log@util/words`. A plain `--grant Log` never selects it.
  Constructors, operations and fields keep their names; they are found through their
  type or effect.
- Linked names do not leak to readers: values print with the source name
  (`TooBig(1)`), and `Linked::render` writes a diagnostic in the module it points
  into, a linked name as `f` inside its own module and `numbers.f` elsewhere.
  An alias or re-export maps to the same linked name, so identity is preserved
  (§11.5: one installation satisfies requests through both paths).
- Importing executes nothing: a module is declarations only, and the link is a
  rename. Canonical (unnamed) implementations join §5.6 selection across the graph,
  and the checker's coherence rules then apply to the whole program. The linker refuses one
  in an imported module that declares neither its effect nor the type it is for (§5.6.3), so
  what a program selects never depends on an unrelated import.
- The main file is the entry module, or under `telos test` the test file, which the command
  has an entry of its own import (`TEST_ENTRY`). Its canonical implementation of an effect
  without type parameters takes the place of the imported one before checking (§5.6.3), so
  the checker, artifacts and compiled JavaScript know only that one. One for a type is never replaced: the
  checker refuses the main file's when the type has another, from its module or its shape.

### Names and visibility (§11.5)

```telos
import counters // binds the qualifier `counters`
import counters/local as provider // binds `provider`
import counters/local {CountingFrom} // binds `CountingFrom`
import shapes {Shape, Circle as Round} // selective, renamed
pub import counters/local {CountingFrom} // re-export: binds and exports
import https://example.com/geo.telos // binds `geo`
import "my shapes/v2" as shapes // quotes for a path with a space, `as` for one without a name
pub opaque type UserId = UserId(String) // exported type, private constructors
```

- What follows `import` is one text for the host, up to a space or a `{`. The core reads one thing
  in it: the name of a qualified import, its last piece after a slash or a dot (without `.telos`).
  Where that isn't a module name, the import needs an `as`.
- Older programs write `import counters/local.{CountingFrom}`. That still works, and `telos fmt`
  takes the dot out.
- Declarations and imports are private unless `pub`.
- Qualified names: `counters.pair()`, `counters.Counter.Next`, and in type, effect and
  pattern positions `counters.Counter`, `shapes.Circle(r)`.
- A selective import binds exactly the listed names; importing a type does not bind
  its constructors (list them, or write `Shape.Circle`).
- Rejected while linking: a missing or private member, a wildcard, two bindings of one
  name (including an import against a declaration), a cycle, constructing or matching
  another module's opaque type, and a name a module neither declares nor imports
  while another module declares it (`TooBig is not declared or imported in module
  main (it is declared in util/numbers)`).
- Only union types can be `pub opaque` in this implementation.
- Two unions of one module may share a constructor name (`Door.Open`, `Valve.Open`);
  the checker resolves them through their types as before.

### The CLI host

`telos check` and `telos run` load every script as a module graph. Imports resolve
against the entry's directory: in `app/main.telos`, `import counters/local` is
`app/counters/local.telos`, and that root-relative path is the module's id. A bare
file name (`main.telos`) has the working directory as its root, as `./main.telos` does.
Standard input resolves against the working directory. Imports cannot leave the root:
specifiers have no `.` or `..` segments, and a file whose real path (symbolic links
followed) is outside the root does not resolve. It reads files only, so a URL is refused.
A script without imports links to exactly the program it parsed to before, with the same
diagnostics.

## JS/Wasm hosts

The Wasm module exposes the
same state machine as four operations (`graph_begin`, `graph_answer`, `graph_link`,
`graph_drop`; see the [Wasm protocol](wasm-protocol.md)).
The JS adapter wraps them (`src/wasm/modules.ts`). A loader is two callbacks:

- `resolve({ ticket, importer, specifier, at })`: `importer` is the canonical id of the
  importing module (`null` for the entry), `specifier` the text the import has, for the
  loader to make sense of: a path, a URL, a package name. Answer the module's canonical id
  (a string). Ids are the host's: two specifiers that
  resolve to one id are one module, loaded once.
- `load({ ticket, module })`: answer `{ origin, text }`. `origin` (a path or URL)
  names the module in diagnostics.

Either may refuse with `moduleFailed(reason)` (not found, unreadable:
`unresolved-module` / `module-load-failed`) or `moduleDenied(reason)` (host policy:
`module-denied`). The diagnostic is at the import that needed the module, in the
importer's source.

```ts
import { TelosWasm, memoryModules, moduleFailed } from "telos-js/wasm";

const telos = await TelosWasm.instantiate(bytes);

// Synchronous: every source in hand (a bundle, a test).
const program = telos.loadModulesSync("main", memoryModules({ main, "util/strings": strings }));

// Asynchronous: requests run concurrently, answers settle in any order. Nothing is
// fetched implicitly: the network is the loader's choice, and so is its policy.
const loaded = await telos.loadModules(
  "main",
  {
    resolve: ({ specifier }) => specifier,
    load: async ({ module }, { signal }) => {
      const url = new URL(`${module}.telos`, base);
      const response = await fetch(url, { signal });
      return response.ok
        ? { origin: url.href, text: await response.text() }
        : moduleFailed(`HTTP ${response.status}`);
    },
  },
  { signal, concurrency: 8 },
);
```

A module error throws `TelosWasmError` with `failure: "module"` (or `"rejected"` for
a checker error in any module); each diagnostic carries `origin`, and its span and
line/column are within that module's source. A loader's throw or rejection is
rethrown unchanged; then, or when `signal` aborts, the in-flight calls see their
signal aborted and the graph is freed. `Program#modules` lists the linked modules,
dependencies first. `telos.beginModules(entry)` gives the low-level `ModuleGraph`
(`pending`, `answer([...])` all-or-none, `link()`, `dispose()`) for hosts with their
own scheduling. `telos.checkModulesSync(entry, loader)` checks a graph and doesn't load it: what is
wrong is in its report, as `telos.check(source)` gives one.

The Effect API (`telos-js/effect`) has `loadModules(entry, { resolve, load })` with
Effect answers: the program is scoped, each request runs in its own fiber, a module
error is a `TelosSyntaxError`, the loader's own failure stays typed, and interrupting
the load interrupts the loader's fibers and frees the graph. `syncLoader` adapts a
synchronous loader such as `memoryModules`.

## Dynamic loading is separate work

`Module<T>.Load(path)` (§11.6) is an ordinary effect request at run time. A host that
serves it would reuse the same resolve/load hooks to find code, then must check the
loaded module against the requested contract, record and pin it for replay
(§10, §11.6). None of that is implemented.

|                                                                                   | Status                                                            |
| --------------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| Static imports (§11.5): CLI, JS/Wasm, Effect hosts                                | implemented; never use `Module<T>`                                |
| `std/module`: `Module<T>`, `LoadError`, typed `Module.Load(path)`                 | implemented                                                       |
| Answering `Module<T>` with a scoped Telos `impl` (a fixture)                      | implemented ([example](../examples/modules/plugin-loading.telos)) |
| A host answering `Module<T>` by loading, checking against `T`, pinning for replay | proposed                                                          |
