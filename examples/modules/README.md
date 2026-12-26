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
The file's header says what runs today: a scoped implementation (`given Registry`) answers
`Module<Plugin>`, and no host fetches, checks or pins code yet. The checker holds that
implementation to the contract: an answer that lacks `transform` is rejected with a
`type-mismatch`. Without `given Registry`, `run` exits with status 64. See
[Dynamic loading is separate work](../../docs/module-loading.md#dynamic-loading-is-separate-work).

## Checking one file

The CLI's root is the entry's directory: checking `counter/counters/local.telos` on its
own looks for its imports under `counter/counters/`.
