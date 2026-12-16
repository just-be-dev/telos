# Host-defined module loading

Status: implemented for static imports (§11.5) in the Rust crates and the native CLI.
JS/Wasm hosts and dynamic loading (§11.6) are follow-up work; see the end.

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
core (telos-modules)                       host (CLI file system, memory, JS, ...)
--------------------                       ----------------------------------------
Resolve { importer, specifier, at }  --->  canonical ModuleId  (or a failure reason)
Load    { module }                   --->  { origin, text }    (or a failure reason)
... until no request is outstanding; then link -> one checked program
```

## Protocol

- **`Resolve`**: `importer` is the canonical id of the importing module (`None` for the
  entry), `specifier` is the path as written (`counters/local`), `at` is the import's
  location. The host answers with a canonical **`ModuleId`**: its identity for the
  module, e.g. the root-relative logical path. Two specifiers that the host maps to
  one id are one module. Each distinct `(importer, specifier)` pair is asked once.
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
- **Built-in modules**: `std/module` belongs to the language, not the host. The core
  answers it itself (it declares `Module<T>` and `LoadError`), and its id is reserved
  whoever resolves to it. Every other path, the library's `std/option` or
  `std/list` included, is the host's: a host decides where its standard library
  lives.

## Linking

Checking and running stay single-program, as the existing crates are built: the
linker turns the module graph into one `ast::Program`.

- Each module is parsed with its own **span base**, so a span identifies one module
  and one offset. The entry module has base 0, so a single-file program has exactly
  the spans, diagnostics and names it had before modules. A `SourceMap`
  (`telos-core`) renders a span as `origin:line:col` of the right module.
- Every name is resolved per module (locals, then declarations and imports of the
  module) and every top-level declaration of a non-entry module gets a **stable
  linked name** `Name@module-id` (`Counter@counters`, `counting_from@counters/local`).
  `@` cannot occur in source names, so nothing collides; the entry module and
  `std/module` keep their plain names, so hosts call `main`, grant `Console` and handle
  `Module` as before. An effect declared in another module reaches the host under its
  linked name (`--grant Log@util/words`): unambiguous, and stable as long as the id is.
  Constructors, operations and fields keep their names; they are found through their
  type or effect.
- Linked names do not leak to readers: values print with the source name
  (`TooBig(1)`), and `Linked::render` writes a diagnostic in the module it points
  into, a linked name as `f` inside its own module and `numbers.f` elsewhere.
  An alias or re-export maps to the same linked name, so identity is preserved
  (§11.5: one installation satisfies requests through both paths).
- Importing executes nothing: a module is declarations only, and the link is a
  rename. Canonical (unnamed) implementations join §5.6 selection across the graph,
  and the checker's coherence rules then apply to the whole program.

### Names and visibility (§11.5)

```text
import counters                         // binds the qualifier `counters`
import counters/local as provider       // binds `provider`
import counters/local.{counting_from}   // binds `counting_from`
import shapes.{Shape, Circle as Round}  // selective, renamed
pub import counters/local.{counting_from}   // re-export: binds and exports
pub opaque type UserId = | UserId(String)   // exported type, private constructors
```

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
`app/counters/local.telos`, and that root-relative path is the module's id. Standard
input resolves against the working directory. A script without imports links to
exactly the program it parsed to before, with the same diagnostics.

## Integration contract for JS/Wasm hosts (follow-up)

`telos-modules` builds for `wasm32-unknown-unknown`. A JS host drives the same
state machine through the Wasm protocol:

1. `graph = begin(entrySpecifier)`; read `graph.pending()`: a list of
   `{ id, kind: "resolve", importer, specifier, at }` and `{ id, kind: "load", module }`.
2. Answer each with `resolved(id, moduleId)`, `loaded(id, origin, text)` or
   `failed(id, reason)`, in any order, possibly across `await`s.
3. When nothing is pending, `link()` returns the program or diagnostics, each with its
   module origin and line/column; then load, check and run as for one source.

A host that has every source ahead of time can answer synchronously in one pass,
which is what `MemoryHost` does natively.

## Dynamic loading is separate work

`Module<T>.Load(path)` (§11.6) is an ordinary effect request at run time. A host that
serves it would reuse the same resolve/load hooks to find code, then must check the
loaded module against the requested contract, record and pin it for replay
(§10, §11.6). None of that is implemented: `std/module` only declares the effect, and
a scoped `impl ... for Module<T>` fixture is the way to answer it today.
