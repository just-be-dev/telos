# Modules

Static modules ([§11.5](../../spec/11b-modules.md#115-static-modules)) and dynamic
loading ([§11.6](../../spec/11b-modules.md#116-dynamic-loading)). The design of the
loader is in [`docs/module-loading.md`](../../docs/module-loading.md).

```sh
telos run examples/modules/counter/main.telos         # (10, 11)
telos run examples/modules/shapes/main.telos          # (Ok(7), 3, 3, -2)
telos run examples/modules/plugin-loading.telos       # ("hello", "hello!", "cannot load absent: missing")
```

The CLI resolves imports against the directory of the entry script (for
`telos run main.telos`, the working directory): in
`counter/main.telos`, `import counters/local` names `counter/counters/local.telos`.
That path (`counters/local`) is the module's id, so every module that imports it
shares one module. Importing runs no code. Imports stay under that directory: a path has no `.` or
`..` segment, and a symbolic link that leads outside it does not resolve.

## [`counter/`](counter/)

The three files of §11.5. `main` returns `(10, 11)` on every call: the scoped `given`
creates one counter, which answers both requests made by `counters.pair()`.
`import counters` binds the qualifier `counters`; `import counters/local as
local_counter` renames it; `counters/local.telos` imports only `Counter`.

## [`shapes/`](shapes/)

Names and visibility:

- `geometry.telos` is a facade: `pub import` re-exports `Shape`, its constructors,
  `Negative` and `area` from `geometry/shapes`, and the whole of `geometry/ids` as the
  qualifier `geometry.ids`. A re-export is the same declaration, so
  `geometry.Square` and `s.Square` build one type.
- `geometry/shapes.telos` keeps `squared` private. `area` has no annotation: its
  error set (`Negative`) is inferred and crosses the module boundary.
- `geometry/ids.telos` exports `pub opaque type ShapeId`: other modules hold and pass
  ids but cannot construct or match one (`opaque-type`).
- `main.telos` uses qualified, renamed and selective imports (`next as following`),
  and passes `geometry.area` to `List.map` as a value.

## [`plugin-loading.telos`](plugin-loading.telos)

Dynamic loading, acceptance case [§12.29](../../spec/12j-acceptance-modules.md).
This example shows the part of §11.6 that is implemented; static imports do not
depend on any of it.

Supported today:

- `import std/module.{Module, LoadError}` brings in the generic effect `Module<T>` and
  its error. `std/module` is supplied by the language, not the host.
- The caller asks for a `Plugin` record; the expected type selects `Module<Plugin>`.
- A scoped Telos implementation (`given registry()`) answers with plugins or a
  `LoadError`. The checker holds it to the contract: an answer that lacks
  `transform` is rejected with a `type-mismatch`.
- With no implementation installed, `run` exits with status 64 and reports that
  `main requires Module`.

Proposed, not implemented: a host-backed `Module<T>` that fetches a module, checks
it against `T` and records it for replay. The `registry` fixture matches on the path;
no code is fetched, compiled or pinned. See
[Dynamic loading is separate work](../../docs/module-loading.md#dynamic-loading-is-separate-work).

## Not implemented

- Import cycles are rejected (§11.5 allows rejecting them in this revision).
- Wildcard imports are rejected, as the spec says.
- Only union types can be `pub opaque`.
- The CLI's root is the entry's directory: checking `shapes/geometry/ids.telos` on its
  own looks for its imports under `shapes/geometry/`.
- No host loads code for `Module<T>` (above).
