# Porting crates/telos-syntax to Blood

Blood 0.0.19, telos 58c2e1f. Everything below was run; commands assume the environment of the brief.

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
are inputs of the two parity scripts, which compare the whole tree.

## Evidence

    blood build telos.dump.main -o out/dump
    python3 -I tools/parity_syntax.py --mutants 200000     # 402,885 sources, 0 mismatches
    python3 -I tools/parity_tree.py --mutants 2000         # trees, layout, libraries: 0 mismatches
    blood test syntax                                      # 23 tests

- parity_syntax: 93 of the 96 message templates in parser.rs and lexer.rs were produced. The other three
  ("Bad integer", "A module-level let accepts only ...", the 4 GiB one) cannot be reached by a small source.
- parity_tree compares after dropping braces, parentheses, commas, spaces and enum prefixes, because `Debug`
  and `Show` differ in form. It covers what `dump` omits (spans, visibility, imports, keys, bindings, layout
  roles, `link`, `link_iterate`, `preserves`).
- Both scripts were checked against broken versions: changing one column in the output, and six wrong lines in
  the port, were reported as mismatches.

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

1. **With `entry:` in the manifest, no other main that needs host services builds.** `entry: "r.one.main"` and

       namespace r.two
       pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError } { std.sys.Stdio.write_out("two\n")? }

   `blood check` passes; `blood build r.two.main` says `[solve] unsupported generics (r:r.two.main)`. The message
   does not hint at the cause. Workaround: leave `entry` out.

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

## Speed, size, compile time

`python3 -I tools/bench_syntax.py`, `python3 -I tools/compile_times.py`. Four cores shared with three other agents (load
about 3), so differences under some 20% mean nothing. Input: the 742 accepted programs of the repository, repeated.

| 29.8 MB, median of 7                   | Rust                             | Blood                       |
| -------------------------------------- | -------------------------------- | --------------------------- |
| parse and dump, NUL-separated programs | 1659 ms, 18.0 MB/s, 196 MB peak  | 1254 ms, 23.8 MB/s, 196 MB  |
| the same as one source                 | 2582 ms, 11.5 MB/s, 1080 MB peak | 2329 ms, 12.8 MB/s, 1281 MB |
| binary, stripped                       | 918 KB                           | 429 KB                      |

- A later run (19.9 MB, 9 alternating runs): 1339 against 910 ms, and 1591 against 1595 ms.
- Blood targets x86-64-v3 and the Rust binary baseline x86-64. Rust rebuilt with v3, fat LTO and one codegen unit was not
  faster within the noise (1680 ms and 2972 ms).
- Lexing alone, 19.9 MB: 332 ms Rust, 205 ms Blood. Lexing and parsing: 1106 and 955 ms. The token redesign helps Blood here.

| Compile time, range of 3       | Blood      | cargo     |
| ------------------------------ | ---------- | --------- |
| check, cold                    | 1.9-2.5 s  | 1.3-1.8 s |
| check, one-line change         | 0.04-0.3 s | 0.2-0.3 s |
| debug build, cold              | 2.5-5.1 s  | 2.5-2.9 s |
| debug build, one-line change   | 0.4-0.7 s  | 0.6 s     |
| release build, cold            | 3.8-5.7 s  | 5.3-7.9 s |
| release build, one-line change | 0.8-1.6 s  | 4.5-5.0 s |

Cold means an empty project store and an empty per-user object cache, with Blood's shipped precompiled std.
