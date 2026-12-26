# Porting crates/telos-syntax to Blood

Blood 0.0.19.

## What is ported

| Blood                                                  | Rust                                             |
| ------------------------------------------------------ | ------------------------------------------------ |
| syntax/lexer.blood                                     | src/lexer.rs, and the two codes of src/lib.rs    |
| syntax/parser.blood, patterns.blood, expressions.blood | src/parser.rs                                    |
| syntax/layout_role.blood, layout.blood                 | src/layout.rs                                    |
| syntax/dump.blood                                      | src/dump.rs                                      |
| syntax/library.blood, visit.blood                      | src/library.rs, names of telos-ir/src/library.rs |
| syntax/prelude.blood                                   | src/prelude.rs, telos-ir/src/prelude.rs          |
| cli/dump.blood (`telos.dump.main`)                     | examples/dump.rs                                 |

Nothing in the crate is left out. Not ported from the tests: `split_intervals` in tests/ranges.rs, which
belongs to telos-ir. Rust tests that only assert the shape of trees are not repeated in Blood: their programs
are recorded, with the whole tree of each (`tools/golden.py`).

## Redesigns

- Tokens are `Copy`; literal values live in side tables (`Tokens.ints/texts/interps`) and a token holds an index.
  Rust clones a token, payload included, each time it consumes one. This is part of why Blood keeps up in speed.
- `comma_list(closure)`, `nested(closure)` and `with_header(closure)` became explicit open/more/comma/close,
  `enter`/`depth -= 1` and save/restore. Closures would work here; plain calls were simpler. A failed parse does
  not restore `depth` or `header`; the one place that recovers, `type_path`, saves and restores both.
- `visit_expressions` moves each node's payload out and builds it again (see limit 2).
- `bind_label` takes an index and is split in two (see limit 4). `LayoutToken.text` is an owned `str`.
- `wait()` parses its text instead of building the tree by hand.
- package.blood lost its `entry` line (see limit 1). core/ and ir/ are unchanged.

## Blood limits met, with what the compiler said

1. **With `entry:` in the manifest, no other main that needs host services builds**: NOTES-artifact.md, 1.

2. **An enum payload cannot be edited in place**, and `Box` has no mutable view.

       fn bump(mut k: K) { match k { .Leaf(n) => n += 1  .Many(xs) => xs.push(1) } }

   `[check] rejected cannot_mutate_immutable_borrow: pattern binding in match holds a copy of the scrutinee`.
   `match mut k` is a syntax error; `b.view().push(1)` on a `mut b: Box<..>` is `invalid_inout_argument`. Every
   rewriting pass must use `std.mem.replace`, `match move`, rebuild. The 161-line Rust walk is 266 lines, and
   writes each field of each variant twice. For the checker and the lowering passes this is the largest cost.

3. **`match try f(x) { .Ok(_) => ..` does not parse**: `syntax_error: unsupported word in this position: _`, pointing at
   the arm. The brace is read as a trailing closure of `f(x)`. `match (try f(x)) {` works.

4. **A `Vec<view T>` cannot be filled from a loop over `Vec<T>`**:

       let out: Vec<view P> = []
       for p in ps { out.push(p) }

   `[check] rejected convention_mismatch: takes argument 2 by move, but this argument is view`. std's
   `split_views` does it for `str`. Workaround: pass the element to a function, or keep indices.

5. **Stack frames are larger.** Every nested construct at the depth limit of 256 needs about 1.8 MiB of stack in a
   release build, against 1.0 MiB for the Rust binary (same inputs, found by bisecting `ulimit -s`; the worst case
   is nested `impl` for both). That is more than Wasm's usual 1 MiB, so a Wasm build would need a larger stack or a
   lower limit. Wasm was not built here.

Small things: a `str` constant passed to a `move` parameter needs `.clone()`; `assert` is a statement and needs braces
in a match arm; `let _ =` is needed on every ignored result; there is no `if let` chain, so guards nest.
