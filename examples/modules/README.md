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
`LoadError`. The fixture is an in-memory `impl` that matches on the path. It is not
a real loader: it reads no files, and no code is fetched or verified. The checker holds the fixture to the contract: an answer that lacks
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

## Spec only: a multi-file module graph

> **Not runnable.** The current implementation rejects this syntax. These three files
> come from [§11.5](../../spec/11b-modules.md#115-static-modules). They exist only in
> this README, not as `.telos` files.

```text
// counters.telos
pub effect Counter =
    | Next -> Int

pub fn pair() {
    (Counter.Next, Counter.Next)
}
```

```text
// counters/local.telos
import counters.{Counter}

pub impl counting_from(start: Int) for Counter {
    mut current = start

    Next => {
        let value = current
        current += 1
        value
    }
}
```

```text
// main.telos
import counters
import counters/local as local_counter

fn main() {
    counters.pair() given local_counter.counting_from(10)
}
```

Expected behavior under §11.5 and acceptance case [§12.29](../../spec/12j-acceptance-modules.md):

- Every call of `main` returns `(10, 11)`. Importing runs no code and allocates no
  counter. The scoped `given` creates one counter, which answers both requests.
- `import counters` binds the qualifier `counters`. `import counters/local as
  local_counter` renames the final segment. `import counters.{Counter}` binds only
  `Counter`. The same installer can be brought into scope three ways:
  `import counters/local` (`local.counting_from`), `... as provider`
  (`provider.counting_from`) or `counters/local.{counting_from}` (`counting_from`).
- Declarations are private unless marked `pub`. The checker rejects imports of a
  private member, wildcard imports, two bindings with the same name, and import
  cycles.
