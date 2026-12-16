# Indexed lists: design rationale

Status: implemented in the Rust crates (syntax, checker, runtime; conformance
`data/indexed-lists`). Not yet done: the Tree-sitter grammar and the
checkers example. The normative text is spec §5.3.1
([`spec/05a-effect-declarations.md`](../spec/05a-effect-declarations.md#531-indexed-lists)),
with the place grammar in §5.3, evaluation-order notes in §2.3 and §2.4,
acceptance rows in §12.1 ([`spec/12a-acceptance-basic.md`](../spec/12a-acceptance-basic.md))
and decision 20 in §13. This file explains why the spec says what it says and
maps the change onto the crates.

## The problem

`examples/checkers/checkers.telos` models an 8×8 board without indexing. It
declares `type Eight<T> = { a: T, …, h: T }` and writes `filled`, `at` and
`replace` helpers that `match` on 0..7 to pick a field. Each update of a cell
rebuilds a row through `replace` and then the board through another
`replace`. That workaround is about 40 lines, only works for exactly eight
elements, and hides the rules behind helper code.

Three small features remove it:

```telos
mut board = List.filled(8, List.filled(8, Empty))   // construct
let piece = board[row][col]                         // read
board[row][col] = King(Black)                       // nested write
```

## Decisions

| Question                   | Decision                                                                             | Why                                                                                                                                                                          |
| -------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| New type?                  | No. Index the existing immutable `List<T>`.                                          | P6 already made `List<T>` the one sequence type. A separate `Array` would duplicate literals, `for` and `List.map`.                                                          |
| Base                       | Zero-based.                                                                          | Matches every host language Telos embeds in (JS, Rust) and the host protocol. The checkers game keeps its 1-based coordinates at its API boundary and subtracts 1 inside.    |
| Construction               | `List.filled(count, value)` in the existing `List` prelude namespace.                | Same mechanism as `List.each`/`List.map`: an ordinary function value, shadowable, no new syntax. Name follows Dart's `List.filled`; OCaml `Array.make`, Gleam `list.repeat`. |
| Read syntax                | Postfix `xs[i]`, same-line only.                                                     | Reads like every mainstream language. Same newline rule as call `(`, so a `[` that starts a line stays a list literal.                                                       |
| Out of range               | Defect at the `[`. Plus `List.get(xs, i) -> T?` that never fails.                    | Follows P9 (zero divisor is a defect) and Rust's `[]`/`get` split. A `Result` from every read would force `!` on every board access for an error no caller handles.          |
| Negative index             | Defect, never counts from the end.                                                   | Python's `-1` hides off-by-one bugs; nothing in Telos needs it yet.                                                                                                          |
| Write syntax               | `root[i] = v` and any mix of `.f`/`[i]` selectors, rooted at a `mut` binding.        | Generalizes the existing `a.x = v` (`StmtKind::SetField`). No references, no mutable collections, no new effect.                                                             |
| Semantics of a write       | Replace the value in the root's binding with an updated copy.                        | Value semantics, as §5.3 already requires for `a.x = v`. Copies and other bindings never change.                                                                             |
| Evaluation order           | Indices left to right, then the value, then commit (read root, check bounds, store). | See below.                                                                                                                                                                   |
| Atomicity                  | The commit runs no user code and stores nothing if any bound check fails.            | No half-updated grid is ever visible, even to cleanup.                                                                                                                       |
| Optional indexing `xs?[i]` | Rejected for now.                                                                    | `xs?.f` is local absence but `xs?` alone propagates; `xs?[i]` would be ambiguous. `(xs?)[i]` or `List.get` cover it.                                                         |
| `grid[r, c]`               | Rejected with a suggestion.                                                          | One expression per bracket keeps `[a, b]` unambiguous with tuples and lists.                                                                                                 |

## Evaluation order and the late root read

The earlier proposed text of §5.3 said to evaluate "the original aggregate,
index if present, and right-hand side once each, in that order". This design
changes that: the root is read at commit, after the indices and the value.

Reading the root first loses writes. In

```telos
grid[0][0] = bump()     // bump() does grid[1][1] = 9 through a captured cell
```

an early read would capture `grid` before `bump` runs and the commit would
store a grid without the `9`. Reading at commit keeps it, and the bounds check
then runs against the list actually being replaced. The current runtime already
does this for field updates: `machine.rs` evaluates the value, then reads the
binding and calls `data::set_path`. The spec now states the existing behavior.
Python goes further and evaluates the right side before the whole target
(`a[i] = f()` runs `f()`, then `a`, then `i`). Telos keeps index expressions
before the value so effects run in source order.

Index expressions run before the value, so effects happen in source order: `grid[mark("r", 1)][mark("c", 0)] = mark("v", 5)`
records `"rcv"` (§5.3.1 `order_demo`).

## Value semantics and aliasing

OCaml's `Array.make n (Array.make m 0)` famously makes `n` aliases of one row,
so writing one cell writes a whole column. Telos lists are immutable values,
so `List.filled(8, List.filled(8, 0))` builds eight equal rows and
`grid[0][0] = 1` changes only row 0 in `grid`'s binding. The implementation
shares the `Rc` for all eight rows; copy-on-write in the update keeps that
invisible. A value with real shared identity (a closure over a `mut` cell)
keeps it, exactly as `let b = a` does: `List.filled` neither adds nor removes
sharing.

## Failure model

Out-of-range indices and negative counts are defects (the runtime's
`Diagnostic` with a defect code, `kind: "runtime"` in conformance). They are
not typed errors, cannot be caught, add nothing to rows, and are
deterministic, so replay reproduces them. They join the P9 numeric defects.
Decision 20 in §13 leaves open whether that changes once panic syntax (§2.2)
exists. Checkers that prove a constant index out of range may warn but must
not reject, so every implementation fails the same way at the same place.

## Integration map

Unchanged: `telos-journal` (indexing records nothing), `telos-core`,
`telos-cli` (beyond picking up new diagnostics), the host value protocol of
`telos-wasm` (lists already cross it), and effect, handler and machine code.

| Crate or area                                                         | Change                                                                                                                                                                                                                                                                                                                                                                 |
| --------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/telos-syntax/src/lexer.rs`, `parser.rs`                       | Postfix `LBracket` in the postfix loop beside `LParen`, same-line only (reuse the call rule). Reject `?` adjacent to `[` and a comma inside index brackets. Generalize `at_field_update`/`field_update` to parse a place `ident { .ident \| [expr] }` before `=`.                                                                                                      |
| `crates/telos-syntax/src/ast.rs`                                      | `ExprKind::Index { object, index, open }` with `anchor()` = `open`. Replace `StmtKind::SetField { root, path, value }` by a place with `Vec<Selector>` where `Selector = Field(Ident) \| Index { index: Expr, open: Span }` (or add `SetPlace` and keep `SetField` as the field-only case).                                                                            |
| `crates/telos-syntax/src/library.rs`, `dump.rs`                       | Add `ListFilled`, `ListGet` prelude entries next to `ListEach`/`ListMap`; dump the new nodes.                                                                                                                                                                                                                                                                          |
| `crates/telos-check/src/checker/expr.rs`, `data.rs`                   | Type `Index` (unify object with `List<α>`, index with `Int`). Extend `list_function` with `filled`/`get` signatures. Generalize `set_field` to walk mixed selectors; same immutability diagnostics.                                                                                                                                                                    |
| `crates/telos-check/src/checker/mod.rs`, `lift.rs`, `capture/walk.rs` | Visit index expressions in `mention_expr`/`mention_stmts`, lifting and capture walks (an index expression may capture). Assignment through a captured root still counts as a write to the root.                                                                                                                                                                        |
| `crates/telos-runtime/src/lower.rs`, `ir.rs`                          | Lower `Index` to a two-operand node (object, index) with span = `[`. Lower `List.filled`/`List.get` through `Builtin::list_function`. Lower a place statement to: index operands in order, value, then a commit node holding the selector shape.                                                                                                                       |
| `crates/telos-runtime/src/machine.rs`, `data.rs`                      | Frames to evaluate index operands; read with bounds check; new defect code `index-out-of-range` (and `negative-count`, or reuse one `invalid-argument`). Generalize `set_path` to a `set_place(root, selectors, indices, value)` that checks every bound before building, so a failure stores nothing. `Rc::make_mut` on the list `Tuple` avoids copies when unshared. |
| `crates/telos-runtime/src/fallible.rs`                                | Handle the new node and statement wherever `SetField` is handled; indexing adds no expected failure (defects are not expected failures).                                                                                                                                                                                                                               |
| `tree-sitter-telos/grammar.js`, scanner, queries                      | `index_expression` with the same external `CALL_OPEN`-style token for a same-line `[`; `assignment` left side accepts index expressions. Regenerate; add corpus tests for the newline case.                                                                                                                                                                            |
| `conformance/extensions`                                              | New cases under `cases/data/` (see below), a decision note in `index.json`, a row in `docs/implementation.md`.                                                                                                                                                                                                                                                         |
| `examples/checkers/checkers.telos`                                    | After implementation, replace `Eight<T>`, `filled`, `at`, `replace` with `List<List<Square>>`, `List.filled` and `board[r - 1][c - 1]`. Keep the 1-based `Board` effect contract and game rules; the checkers tests should pass unchanged.                                                                                                                             |

## Conformance cases to add with the implementation

Mirroring the §12.1 rows, as `cases/data/indexed-*.telos` with JSON runs:

1. `List.filled(3, 0)`, count 0, nested type inference.
2. Negative count: runtime failure at the call's `(`.
3. Reads: in range, `-1`, `length`, empty list; failure location is the `[`.
4. `List.get`: in range, past the end, negative.
5. Nested write leaves other rows alone; copy leaves original alone.
6. `order_demo`: `("rcv", [[0, 0], [5, 0]])`.
7. Out-of-range nested write: value expression ran once, failure at the
   second `[`, a `bracket` release observes the unchanged grid.
8. Static rejections (checker cases): index a `String`, `Bool` index, write
   through `let`/parameter, element type mismatch, `f()[0] = v`.
9. Syntax: `xs` newline `[0]` parses as two statements; `xs?[0]` and
   `grid[1, 2]` are syntax errors.
10. A user `List` declaration shadows the prelude, as for `List.map`.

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
