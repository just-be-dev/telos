# Standard library consistency review

This review covers the bundled std 0.4 modules after
[collection changes #32](https://github.com/just-be-dev/telos/pull/32),
[effectful views #33](https://github.com/just-be-dev/telos/pull/33) and
[CLI command blocks #46](https://github.com/just-be-dev/telos/pull/46).
The [spec](../spec/README.md) defines the language rules. The
[library guide](../lib/std/README.md) lists the current API.

**Recommendation.** Keep the current public names and argument order. Use
the module to tell callers what they get, and document when their code runs.
The most consequential differences are visible when a callback reads a handler,
updates a counter or returns a failure.

## Names and argument order

- Put the transformed value first, configuration next and a trailing callback
  last. The [pipeline rules](../spec/03-direct-calls.md) make
  `items |> list.prepend(x)` and `items |> list.append(x)` symmetric.
  For `iterate.fold(source, initial, step)`, document the callback order
  separately. Each update calls `step(accumulator, item)`.
- Keep constructors aligned with the shape they build. `list.filled(count, item)`
  follows `List.filled`. It has no existing list to transform.
  `string.repeat(text, count)` transforms existing text.
- Use lower snake case for public functions and `is_*` for a property such as `is_empty`, `is_some` or `is_err`.
  Use qualified imports for overlapping verbs. `pair.first(p)` projects a
  field, `iterate.first(source)` can return `None`, and `list.get(xs, 0)`
  inspects a physical index. Renaming all three alike would obscure that difference.
- `std/string` uses the names of `std/iterate` and `std/list` where a string is treated as its
  scalars (`length`, `take`, `drop`, `map`). `string.find(s, part)` gives a position, and
  `iterate.find(source, wanted)` the item.
- Keep `int.min(a, b)` and `int.max(a, b)` distinct from
  `iterate.minimum(source)` and `iterate.maximum(source)`. Only the reductions
  need to represent an empty input.

## What runs, and when

[Sections 2.2 and 2.3.8](../spec/02-values-blocks-types.md) distinguish traversal
from indexed access. For a list `[1, 2, 3]` with a scoped backwards traversal
and a doubling function, callers can observe the following differences.

| Expression                               | Result      | Callback timing                                    |
| ---------------------------------------- | ----------- | -------------------------------------------------- |
| `List.map(xs, double)`                   | `[2, 4, 6]` | Immediately, in index order                        |
| `list.map(xs, double)`                   | `[6, 4, 2]` | Immediately, in traversal order                    |
| `iterate.map(xs, double)`                | A view      | On each traversal, under that traversal's handlers |
| `iterate.first(iterate.map(xs, double))` | `Some(6)`   | Once, for the first item requested                 |

Keep generic consumers and lazy adapters in [std/iterate](../lib/std/iterate.telos).
Use [std/list](../lib/std/list.telos) to materialize results. A lazy view stores
its callback's whole type, including its requirements. A consumer must supply
those requirements even for `take(view, 0)`. A filter may test several
candidates for one output. A `zip` can request one extra left item before
discovering the right side is exhausted. Cover both the output and the number
of calls, as in [the iteration tests](../test/std/iterate.telos).

## Absence, failure and fallback work

[Section 8](../spec/08-errors.md) makes `Option` and `Result` ordinary values.
A bare error occurrence raises. To keep a failure as data, capture it in
`Err`. To translate an error, match it in an `Err` arm. A generic
`map_err` accepting an ordinary error value would conflict with this rule.

- Preserve layers in `map`. If `missing(1)` returns `None` of type `Int?`,
  `option.map(Some(1), missing)` gives `Some(None)`. The same call to
  `option.and_then` gives `None`. Likewise `result.map` can produce
  `Ok(Err(...))`, while `result.and_then` combines the two error sets.
  [Completion tests](../test/std/completion.telos) exercise both.
- Use `values` to skip absent or failed elements already in a list. Use
  `traverse` to call a function until the first absence or failure. Mapping
  the whole list before calling `values` runs the remaining callbacks.
- [Ordinary arguments](../spec/03-direct-calls.md) evaluate left to right.
  `result.unwrap_or(r, load())` calls `load` even on success.
  A `match` on `r` with an `Err(_) => load()` arm delays it until failure. Similarly prefer
  `o ?? load()` or `option.unwrap_or_else(o, load)` when work is conditional.
  See the counter tests for [options](../test/std/option.telos) and
  [results](../test/std/result.telos). Add a result-specific lazy helper
  only if callers need to pass recovery itself as a function.

## Command blocks

[std/cli](../lib/std/cli.telos) follows the [DSL boundary](../spec/11-library-and-dsl.md).
Keep `command` and `group` for data-driven trees. The block API builds the
same tree for `Output` handlers. Keep these three phases visible in examples.

1. Build the tree with `app` or `leaf`. A declaration such as
   `cli.option("n", "Count") |> cli.number()` registers a parameter and returns a
   reader. It requires a value unless the declaration supplies a default.
   To keep an `Int?`, use
   `cli.option("n", "Count") |> cli.integer() |> cli.bind(cli.int)`.
2. Parse arguments with `parse` to inspect a command without running its
   handler. Help, version and usage errors skip the action.
3. Use `dispatch` for a typed outcome or `run` for an exit code and streams.
   The selected action invokes readers against fresh matches, including
   parent readers. The host owns process I/O. See the [nested command
   tests](../test/std/cli.telos) and [calculator](../examples/cli/calc.telos).

## Implementation boundaries and follow-ups

- **Reuse existing operations first.** The CLI counts, searches and cuts text with
  `std/string`, whose positions are Unicode scalars, and consumes `iterate.drop` directly in
  loops. It materializes a list where it needs an index. Keep parsing
  signs, digits and option syntax in Telos. If a second module needs the same
  decimal grammar, consider extracting `int.parse(text) -> Int?` and leaving
  the conversion to `UsageError` in the CLI. Decide whitespace, signs and digit
  policy before exposing it.
- **Keep representation access in the prelude.** [Runtime built-ins](../blood/runtime/builtins.blood)
  supply indexed list operations, the scalar view, and the search and cutting of strings (§2.3.12). A native shortcut for
  generic traversal must preserve scoped `Iterate` selection, callback order,
  short-circuiting and failure behavior. Check both hosts before adopting one.
- **Keep dependencies one-way.** `std/test` uses `std/equal` and `std/display`.
  `std/protocol` uses `std/codec` and `std/json`. Avoid importing `std/equal`
  from `std/list` for a future `contains` helper because `std/equal` already
  imports `std/list`. Consider a generic consumer using `Equal<T>` in
  `std/iterate` instead. [Section 11.5](../spec/11b-modules.md) rejects cycles.
- **Share sources across hosts.** [`std_sources.blood`](../blood/modules/std_sources.blood), generated from `lib/std/`,
  bundles the Telos modules for native and Wasm. The language-owned
  `std/module` declarations live in [`std_lib.blood`](../blood/modules/std_lib.blood). A new library
  module needs the generator run again and both-host coverage through `mise run std:test`.
