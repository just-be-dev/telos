# Ranges

`a..b` is the inclusive range of the integers from `a` to `b`. It has type
`Range`, iterates lazily, matches as a pattern and crosses the host boundary
as its two bounds.

```telos
fn sum(r: Range) -> Int {
    mut total = 0
    for n in r {              // 1, 2, 3, 4: no list is built
        total = total + n
    }
    total
}

fn describe(n: Int) -> String {
    match n {
        -9..-1 => "negative digit"
        0 => "zero"
        1..9 => "digit"
        10..99 | 100..999 => "small"
        _ => "large"
    }
}
```

The normative text is spec §2.3.7
([`spec/02-values-blocks-types.md`](../spec/02-values-blocks-types.md#237-integer-ranges)),
which is still marked **proposed**. Coverage rules come from §2.3.4 and the
host value form from §10.1. This page summarises the rules, shows where each
host implements them, and lists what is checked.

## Rules at a glance

| Rule                                | Example                                      | Result                                 |
| ----------------------------------- | -------------------------------------------- | -------------------------------------- |
| Both bounds included                | `for n in 1..3`                              | visits 1, 2, 3                         |
| `a > b` is empty                    | `for n in 3..1`                              | no iterations                          |
| Bounds evaluated once, `a` then `b` | `f()..g()`                                   | `f` runs before `g`, each once         |
| Equality compares bounds            | `1..0 == 2..0`                               | `false`, though both are empty         |
| `..` looser than arithmetic         | `0..n - 1`                                   | `0..(n - 1)`                           |
| `..` tighter than comparisons       | `0..n - 1 == r`                              | `(0..(n - 1)) == r`                    |
| Prefix minus tighter still          | `-3..-1`                                     | from -3 to -1                          |
| No chaining                         | `1..2..3`                                    | syntax error                           |
| Bounds are `Int`                    | `1..2.5`                                     | type error                             |
| Exact bounds                        | `18446744073709551615..18446744073709551616` | two iterations                         |
| Pattern bounds are literals         | `lo..9 =>`                                   | syntax error                           |
| Reversed pattern                    | `9..1 =>`                                    | rejected: matches nothing              |
| Set-based reachability              | `1..5`, `6..9`, then `3..7`                  | `3..7` is unreachable                  |
| `Int` match still needs `_`         | `match n { 1..9 => 1 }`                      | non-exhaustive                         |
| `for` operand                       | `for n in 3`                                 | type error: a `List` or a `Range` only |

A `Range` is not a `List<Int>`. There is no step, no half-open form, no
`Range` of other types, no `..b` or `a..` and no user-defined iteration;
those belong to the iteration design ([`iteration-design.md`](iteration-design.md)).

## Hosts

| Host                                          | Expressions and `for` | Patterns | Value form                                                                    |
| --------------------------------------------- | --------------------- | -------- | ----------------------------------------------------------------------------- |
| Native (`telos run`, `telos check --types`)   | yes                   | yes      | renders `-5..3`; CLI arguments accept `-5..3`                                 |
| Wasm protocol (`crates/telos-wasm`)           | yes                   | yes      | `{"t":"range","first":"-5","last":"3"}`, bounds as decimal strings like `int` |
| JavaScript (`telos-js`)                       | yes                   | yes      | `new RangeValue(-5n, 3n)`, exact `bigint` bounds; `formatValue` gives `-5..3` |
| Browser REPL                                  | yes                   | yes      | answers typed as `-5..3`; the _Ranges_ starter example                        |
| Editors (tree-sitter, Zed, REPL highlighting) | yes                   | yes      | —                                                                             |
| Conformance fixtures                          | yes                   | yes      | `{ "range": { "first": "-5", "last": "3" } }`                                 |

A host argument or answer is checked against the declared type: a list, an
`Int` or a tuple where a `Range` is expected is refused with
`Expected Range for …`, and a malformed range (a missing bound, a number
instead of a string, non-digit text) is a `malformed-request`.

```js
import { load, RangeValue, formatValue } from "telos-js";

const program = load(source);
program.call("sum", new RangeValue(1n, 100n)); // 5050n
program.call("sum", new RangeValue(2n ** 70n, 2n ** 70n + 1n)); // exact

let state = program.start("picked", [], { capabilities: ["Pick"] });
state = state.resume(new RangeValue(-6n, 6n)); // a range answer
formatValue(state.value); // "(-6..6, 0)"
```

## Runnable examples

- [`examples/ranges.telos`](../examples/ranges.telos): values, lazy loops,
  patterns and a host-picked range. `telos run examples/ranges.telos`.
- [`examples/run-ranges.js`](../examples/run-ranges.js): the same program on
  Wasm through `telos-js`, with range arguments past 64 bits, a range answer
  and a refused list. `node examples/run-ranges.js`.
- The REPL's _Ranges_ starter example steps through the same ideas in the
  browser.

`mise run examples` checks and runs both.

## What is verified

| Layer                    | Where                                                                                   |
| ------------------------ | --------------------------------------------------------------------------------------- |
| Parser, checker, runtime | `crates/telos-syntax`, `crates/telos-check`, `crates/telos-runtime` range tests         |
| Host type checks         | `crates/telos/tests/declared_types.rs` (`ranges_are_checked_as_ranges`)                 |
| Wasm protocol            | `crates/telos-wasm/tests/protocol.rs` (`ranges`), recorded in `fixtures/protocol.jsonl` |
| JavaScript codec         | `test/wasm.test.ts`                                                                     |
| REPL engine and examples | `test/repl-engine.test.ts`                                                              |
| Conformance              | `conformance/extensions/cases/data/range-*`, feature `ranges` (13 cases, 62 items)      |

Run one layer with `mise run conformance:extensions --feature ranges`, or all
of them with `mise run check`.
