# Modules

The spec describes static modules in [§11.5](../../spec/11b-modules.md#115-static-modules)
and dynamic loading in [§11.6](../../spec/11b-modules.md#116-dynamic-loading). Only the
dynamic-loading part runs today, because it needs no new syntax: `Module<T>` is an
ordinary generic effect.

```sh
mise run telos:run examples/modules/plugin-loading.telos
# ("hello", "hello!", "cannot load absent: missing")
```

[`plugin-loading.telos`](plugin-loading.telos) follows acceptance case
[§12.29](../../spec/12j-acceptance-modules.md). The caller asks for a `Plugin`
record, and a scoped fixture (`given registry()`) answers with plugins or a
`LoadError`. The checker holds the fixture to the contract: an answer that lacks
`transform` is rejected with a `type-mismatch`. If no fixture is installed, `run`
exits with status 64 and reports that `main requires Module`.

## Not implemented yet

The parser and checker accept one file at a time and have no module syntax:

- `import` (qualified, `as`, or `.{...}`), `pub`, `pub import` and `pub opaque type`
  fail with `Expected a declaration (effect, error, impl, machine or fn)`.
- `telos check a.telos b.telos` checks each file on its own, and names in one file
  cannot see the other.
- There is no `std/module`, so the example declares `Module<T>` and `LoadError`
  itself.
- Nothing behind the fixture loads code: no host loader, no contract checks on real
  artifacts, and no recording or pinning for replay.

Multi-file layouts, imports, visibility, re-exports and opaque types are therefore
spec-only for now. The examples in §11.5 are the reference.
