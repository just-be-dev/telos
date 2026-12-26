# Notes: checked artifacts

## What is here

| Blood                                      | replaces                                                 |
| ------------------------------------------ | -------------------------------------------------------- |
| `ir/elaboration.blood`, `ir/checked.blood` | `telos-ir/src/{elaboration,checked}.rs`                  |
| `ir/artifact.blood`                        | `telos-ir/src/artifact.rs` without its macro tables      |
| `ir/artifact_nodes.blood`                  | the `record!`/`sum!` tables of `artifact.rs`             |
| `ir/artifact_tests.blood`                  | the unit tests of `artifact.rs`, plus one for the limits |

Nothing in this area is unported.

## Blood 0.0.19 and 0.0.20: limits hit

Each program below was run as written, in a package without `entry:` unless noted.

### 1. Only the manifest's `entry:` may be a `main` with `needs`, and the message hides it

With `entry: "r.main"`, `blood check` accepts this and `blood build r.other.main` does not:

    namespace r
    pub fn main() -> u8 { 0 }
    namespace r.other
    pub fn main() needs { std.sys.Stdio } { std.sys.Stdio.eprintln("hi") }

    [solve] unsupported generics (r:r.other.main) (in a.blood:4:1)
    error: 1 definition(s) refused

Without `entry:` in `package.blood` the same command builds it. So `package.blood` has no
`entry:` on this branch, and `blood build` needs the entry's name.

### 2. A trait call cannot take a local that holds a slice by `mut`

    namespace r
    struct Reader { bytes: [u8], pos: u64 }
    trait Codec { fn get(mut r: Reader) -> Self; }
    impl Codec for u64 { fn get(mut r: Reader) -> u64 { r.pos += 1; r.pos } }
    pub fn first(b: [u8]) -> u64 {
        let r = Reader { bytes: b, pos: 0 }
        let x: u64 = Codec.get(mut r)
        x
    }

    [access] rejected cannot_mutate_immutable_borrow: cannot mutate local `r` through an immutable
    borrow — bind a mutable owner or `.clone()` it (r:r.first) at a.blood:7:18 (expr 5)

A plain function in place of the trait call checks, and so does the trait call once `bytes` is
gone from the struct. Moving the trait calls into a helper that takes `mut r` did not help.
Redesign: `Reader` keeps only the position and depth, and the bytes travel beside it as `src`.

### 3. A trait call on a borrowed payload looks for an impl on `view T`

    namespace r
    trait Put { fn put(x: Self, mut n: u64); }
    impl Put for u64 { fn put(x: u64, mut n: u64) { n += x } }
    impl<T: Put> Put for Box<T> { fn put(x: Self, mut n: u64) { Put.put(x.view(), mut n) } }

    [check] rejected trait_impl: no impl of `r.Put` for `view T` (r.Put_for_Box) at a.blood:4:61 (expr 0)

Workarounds: read the slot (`x.slot[0]`), or call a function `f<T: Put>(x: T)` with the view.

### Smaller

- No macros and no user-defined derives: the 160 lines of tables in `artifact.rs` become about 1400
  generated lines. Rust's exhaustive `let Self { .. }` also fails to compile when a field is added;
  the generated `put` does not notice a new field (the decoder's struct literal does).
- A `test "one"` and an `fn one` in one namespace are a `duplicate_definition`.
- `Codec`'s methods share a name with `Map.put`, so a dot call finds the std one: write
  `Codec.put(map, ..)`.
- `std.Map` hashes without a seed. Artifacts are trusted input, so this is noted, not worked around.
