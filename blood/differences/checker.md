# Where the Blood checker differs from Rust on purpose

`check/` follows `crates/telos-check` to the byte, its bugs included, except for what is listed here. Each entry names its programs in
`differences/checker/`: `NAME.telos` with what Blood prints in `NAME.expected`. `python3 tools/check_differences.py` compares them, and
fails also when Rust has come to print the same.

## Programs of the corpus

`tools/parity_check.py` and `tools/parity_compile.py` leave these out with `--except differences/checker.md`; everything else must
match Rust byte for byte.

- `blood/check/corners/types-request-refining.telos` (impossible request cases)
- `blood/check/corners/capture-description-of-wait.telos`,
- `blood/check/corners/wait-map-transform-impure.telos`,
- `telos-runtime-wait-00674da0.telos` (effects of a `Wait.Map` transform; the last is taken from a Rust runtime test)

## Request patterns

### A type parameter equal to itself

`index-equal-to-itself`. Spec §5.9.1 rule 4.

- Rust: a request pattern whose answer is the matched type parameter `A` itself assumes the equation `A = A`. The next time `A` meets
  another type, the checker follows the equation without end and overflows the stack. Two patterns that say `A = B` and `B = A` do the same.
- Blood: an equation that already holds is not added.
- Why: every program must get an answer.

### Impossible request cases

`index-inside-itself`. Spec §5.9.1 rule 4: "Reject impossible cases".

- Rust: matching an operation that answers `List<A>` against `Effect<F, A>` assumes `A = List<A>`, accepts the arm, and can overflow the stack
  as above. When the answer is not a bare parameter, Rust rejects the same case ("can never match").
- Blood: rejects both. A catch-all `_` covers the operation, as it does for the other impossible cases.

## Requirements

### The transform of `Wait.Map`

`wait-map-transform-with-effects`. Spec §9.5.1: "`Map` offers its underlying request, then applies its pure transform"; §5.4 (purity: an
empty requirement row, and no ambient mutable state).

- Rust: accepts any transform and forgets its requirements. `main() requires Wait` can then log, and fails at run time when the host
  provides no `Log`.
- Blood: the transform's row is bounded by `requires {}`, as for a parameter of type `fn(A) -> B requires {}`: an effect or a captured `mut`
  is an error. A handler inside the transform is fine.
- Why not add the requirements to `Effect.perform` instead: the request's type does not name them, and the transform runs after another
  handler of the same effect may have been installed.

## Capture and affine use

### Summaries of recursive functions

`summary-grows-each-round`, `summary-counts-each-call`. Spec §6.4 (summaries), no rule on their size.

- Rust: runs out of memory. A returned tuple of two recursive calls doubles the summary each round, and so does a parameter that two
  calls keep: the second program is well typed.
- Blood: a summary keeps at most 4,096 nodes and 32 levels apart. Below that it knows the captured roots but no shape, which only makes
  the check stricter. A parameter kept twice for the same scope is recorded once.

### Chains of more than 12 functions

`summary-of-a-long-chain`. Spec §7 (a continuation is resumed at most once), §6.4.

- Rust: recomputes the summaries at most 12 times. What the last function of a longer chain does with a parameter then never reaches the
  first, so a continuation resumed twice at the end of the chain is accepted, and running the program fails with `continuation-used`.
- Blood: goes on until the summaries no longer change.
