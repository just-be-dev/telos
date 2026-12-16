# Indexed lists

Telos indexes its immutable `List<T>` from zero. Three pieces cover what
programs need from an array:

```telos
mut board = List.filled(8, List.filled(8, 0))   // construct
let piece = board[row][col]                     // read
board[row][col] = 2                             // write through a mut root
List.get(board[0], 9)                           // read without failing: None
```

The normative text is spec §5.3.1
([`spec/05a-effect-declarations.md`](../spec/05a-effect-declarations.md#531-indexed-lists)),
with the place grammar in §5.3, evaluation order in §2.3 and §2.4, acceptance
rows in §12.1 ([`spec/12a-acceptance-basic.md`](../spec/12a-acceptance-basic.md))
and decision 20 in §13. This page explains why the spec says what it says.

## Why

Before indexing, [`examples/checkers`](../examples/checkers/checkers.telos)
modelled its 8×8 board as `type Eight<T> = { a: T, …, h: T }`, with `filled`,
`at` and `replace` helpers that matched on 1..8 to pick a field. Every cell
update rebuilt a row and then the board. The workaround took about 40 lines,
worked only for exactly eight elements and hid the rules behind helper code.
The board is now an immutable value of type `List<List<Piece?>>`:

```telos
fn cell(board: Board, square: Square) -> Piece? {
    if on_board(square) == false { return None }
    board[square.row - 1][square.col - 1]
}

fn put(board: Board, square: Square, piece: Piece?) -> Board {
    if on_board(square) == false || (square.row + square.col) % 2 != 0 { return board }
    mut next = board
    next[square.row - 1][square.col - 1] = piece
    next
}
```

Squares still count rows and columns from 1; these two functions convert at
that boundary. `put` updates a `mut` copy, so the board it was given, which
the game machine may still hold in its `Position`, never changes.

## Decisions

| Question                   | Decision                                                                             | Why                                                                                                                                                                             |
| -------------------------- | ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| New type?                  | No. Index the existing immutable `List<T>`.                                          | P6 already made `List<T>` the one sequence type. A separate `Array` would duplicate literals, `for` and `List.map`.                                                             |
| Base                       | Zero-based.                                                                          | Matches the host languages Telos embeds in (JS, Rust) and the host protocol. A program with one-based coordinates, like checkers, converts at its own boundary.                 |
| Construction               | `List.filled(count, value)` in the `List` prelude namespace.                         | Same mechanism as `List.each`/`List.map`: an ordinary function value, shadowable, no new syntax. Named after Dart's `List.filled`; OCaml has `Array.make`, Gleam `list.repeat`. |
| Read syntax                | Postfix `xs[i]`, same line only.                                                     | Reads like every mainstream language. Same newline rule as a call's `(`, so a `[` that starts a line stays a list literal.                                                      |
| Out of range               | Defect at the `[`, plus `List.get(xs, i) -> T?` that never fails.                    | Follows P9 (a zero divisor is a defect) and Rust's `[]`/`get` split. A `Result` from every read would force `!` on every board access for an error no caller handles.           |
| Negative index             | Defect; never counts from the end.                                                   | Python's `-1` hides off-by-one bugs, and nothing in Telos needs it.                                                                                                             |
| Write syntax               | `root[i] = v` and any mix of `.f`/`[i]` selectors, rooted at a `mut` binding.        | Generalizes the existing `a.x = v`. No references, no mutable collections, no new effect.                                                                                       |
| Meaning of a write         | Replace the value in the root's binding with an updated copy.                        | Value semantics, as §5.3 already requires for `a.x = v`. Copies and other bindings never change.                                                                                |
| Evaluation order           | Indices left to right, then the value, then commit (read root, check bounds, store). | See below.                                                                                                                                                                      |
| Atomicity                  | The commit runs no user code and stores nothing if a bounds check fails.             | No half-updated grid is ever visible, even to cleanup.                                                                                                                          |
| Optional indexing `xs?[i]` | Rejected for now.                                                                    | `xs?.f` is local absence but `xs?` alone propagates, so `xs?[i]` would be ambiguous. `(xs?)[i]` or `List.get` cover it.                                                         |
| `grid[r, c]`               | Rejected with a suggestion.                                                          | One expression per bracket keeps `[a, b]` unambiguous with tuples and lists.                                                                                                    |

## Evaluation order and the late root read

An assignment `root[i][j] = value` evaluates `i`, then `j`, then `value`, each
once, and only then reads `root`, checks both indices against the lists they
select and stores the result. Effects therefore happen in source order:
`grid[mark("r", 1)][mark("c", 0)] = mark("v", 5)` records `"rcv"` (§5.3.1
`order_demo`).

Reading the root first would lose writes. In

```telos
grid[0][0] = bump()     // bump() does grid[1][1] = 9 through a captured cell
```

an early read would capture `grid` before `bump` runs, and the commit would
store a grid without the `9`. Reading at commit keeps it, and bounds are
checked against the list actually being replaced: if the value shrinks the
list, the commit fails instead of writing past its end. This is what the
runtime already did for field updates, which evaluate the value and then read
the binding. Python goes further and evaluates the right side before the
whole target (`a[i] = f()` runs `f()`, then `a`, then `i`); Telos keeps index
expressions before the value so effects run in source order.

## Value semantics and aliasing

OCaml's `Array.make n (Array.make m 0)` famously makes `n` aliases of one row,
so writing one cell writes a whole column. Telos lists are immutable values,
so `List.filled(8, List.filled(8, 0))` builds eight equal rows and
`grid[0][0] = 1` changes only row 0 in `grid`'s binding; `grid[1][0]` stays
`0`. Likewise `mut copy = original; copy[0] = 99` leaves `original[0]`
unchanged. An implementation may share the rows and copy on write, as long as
no alias can observe it. A value with real shared identity (a closure over a
`mut` cell) keeps it, exactly as `let b = a` does: `List.filled` neither adds
nor removes sharing.

## Failure model

Out-of-range indices, in a read or at a commit, and negative counts are
defects: the run fails with a runtime diagnostic at the `[` (or at the call
of `List.filled`). They are not typed errors, cannot be caught, add nothing
to result types and are deterministic, so replay reproduces them. They join
the P9 numeric defects. A program that cannot rule out a bad index uses
`List.get`. Decision 20 in §13 leaves open whether this changes once panic
syntax (§2.2) exists. A checker that proves a constant index out of range
may warn but must not reject, so every implementation fails the same way at
the same place.

A count too large to allocate is a host execution limit (§2.5), not a defect.
The Rust runtime caps one `List.filled` at `Limits::max_list_items` (2^24 by
default; `limits.maxListItems` through the Wasm protocol, 10^6 in the REPL)
and ends the run with `list-limit` at the call's `(`, so a host never aborts
on a failed allocation. The cap is an execution limit like the frame limit: it
is host configuration, not language semantics, and a program cannot observe
or catch it. Only `List.filled` is checked, because it is the one operation
that builds a list much larger than its inputs.

## Tests

The acceptance cases are the `indexed-lists` feature of the extension corpus
([`conformance/extensions/cases/data/indexed-*`](../conformance/extensions/cases/data)):

```sh
mise run conformance:extensions --feature indexed-lists
```

They cover construction (zero, negative and host-supplied counts; nested and
generic inference), reads (in range, `-1`, the length, empty lists, nested,
computed indices, postfix precedence), `List.get`, writes (nested, mixed
field and index selectors, copies, the 8×8 grid, failures at each `[`),
evaluation order and the late root read, a failed nested write observed by a
`bracket` release, the newline rule, and rejections: a non-list operand, a
`Bool` index, a `String` count, writes through `let` roots and parameters, an element
type mismatch, `f()[0] = v`, `(xs)[0] = v`, `xs?[0]` and `grid[1, 0]`.

## References

- OCaml [`Array`](https://ocaml.org/manual/5.2/api/Array.html) (zero-based,
  `Invalid_argument`, the `Array.make` aliasing warning) and
  [`List.nth_opt`](https://ocaml.org/manual/5.2/api/List.html).
- Gleam [`gleam/list`](https://hexdocs.pm/gleam_stdlib/gleam/list.html):
  immutable lists, `repeat`, no index operator.
- Rust [slices](https://doc.rust-lang.org/std/primitive.slice.html): panicking
  `[]` beside `get` returning `Option`.
- Swift [`Array`](https://developer.apple.com/documentation/swift/array):
  value semantics with copy-on-write, nested `a[i][j] = v`.
- Python [assignment statements](https://docs.python.org/3/reference/simple_stmts.html#assignment-statements):
  evaluation order for subscription targets.
- Dart [`List.filled`](https://api.dart.dev/stable/dart-core/List/List.filled.html).
