# Formatting

The layout rules of `telos fmt`, whose code is in [`blood/fmt/`](../blood/fmt).

```sh
mise run telos:fmt --write script.telos
mise run telos:fmt --check script.telos other.telos
echo 'fn main(){1+2}' | mise run telos:fmt -
```

## Layout policy

- Use four spaces per indentation level and LF line endings. Nonempty source
  ends with a single newline; whitespace-only source becomes empty.
- Put the nonempty body of a top-level declaration on separate lines. Inside
  it, keep a block written on one line as it is, such as `fn(n) { n + 1 }`,
  `None => { going = false }` or `a ? { 1 } ?? { 2 }`. A block with a line break
  anywhere inside gets separate lines. Keep empty inline bodies compact. Record types and values, grouped
  requirements and selective imports are different syntactic constructs and
  need not expand.
- Write the parameters of a trailing closure between bars, `fold(xs, 0) |sum, n| { .. }`
  for the older `fold(xs, 0) fn(sum, n) { .. }`. Keep `fn` where the closure has a written
  result or `requires`, and where its parameters take several lines or have alternatives.
- Write `{ file: file, from }` as `{ file, from }`. Keep the name in `{ quote: quote(3), from }`,
  which also says that the field stays `quote` when the function gets another name.
- Omit empty parentheses before a trailing closure on a name or member.
  Keep them when they contain comments or when removing them changes the call.
- Give implementations capital names, `CountingFrom` for the older
  `counting_from`, and leave out their empty parentheses (`blood/modules/respell.blood`).
  Keep a name where the capital one is taken.
- Put a space between the path of an import and its braces, `import std/list {map}`,
  in place of the older dot.
- Write alternatives (`type`, `effect` and `error`) on one line
  without a leading `|`: `type T = A(Int) | B`. When a later alternative starts a
  line, put the first one on its own line too, each with its `|`. Keep the `|` of
  `type T = | A`, which without it is an alias of the type `A`, and of a `|`
  separated from its alternative by a comment or a line break.
- Normalize horizontal spaces around operators, arrows, colons and commas.
  Keep calls, indexing, type arguments, paths, range operators, prefix minus
  and postfix propagation tight.
- Put parentheses where a chain of pipes is easy to misread: `f <- (x |> g)`,
  `f <- (a ? x ?? y)`, `(f <- x) given Handler` with the `given` on the same line,
  and `a ? (b ? c)`. A chain that goes one way needs none. A call between two pipes
  takes the first input in its own parentheses, so `x |> f(a) <- y` becomes
  `f(x, a) <- y`. Where that would run `x` later than before, as in
  `x() |> f(a(), _) <- y`, or where `x` is on a line above, the closure moves instead:
  `x() |> f(a(), _) { y }` (`blood/fmt/regroup.blood`).
- Indent existing multiline groups, alternatives, pipes and wrapped
  requirements. Preserve existing internal line breaks, cap consecutive blank
  lines at one, and leave literals and line comments intact (apart from line
  endings). Telos uses newlines to delimit statements, so not every line break
  is interchangeable with a space.

This is a deliberately conservative first formatter. It does not wrap to a
column limit, sort imports, add or remove trailing commas, rewrite literals,
or reformat invalid/incomplete syntax. Formatting does not require imports to
resolve or the user's program to type-check. A single style avoids introducing
formatter configuration before we have more experience using it.

## What formatting keeps

The parser gives the original token and comment spellings in source order, with roles for
ambiguous punctuation (such as a generic `<` versus a comparison, or a body brace versus a
record). Strings and interpolations are opaque slices.

The parser also says what to write in a chain of pipes that is easy to misread
(`blood/syntax/pipes.blood`). Each change is made on the source, which is parsed again. Its tree has
to be the same but for positions, with a moved input in its new place, or the change isn't made.

New names are written first. The linker then resolves every name in the program again, and
the names go back to what they were unless each one still means the same declaration.

The CLI validates the result before emitting or writing it:

1. Normalize parser-marked optional closure parentheses and first `|`, then re-lex and compare
   the ordered raw token and comment text.
2. Verify the physical adjacency used by compound assignments, `??` and `?.`.
3. Reparse the candidate's newline flags with the original tokens and spans,
   and compare the full AST for equality (including imports and visibility).
   This compares syntax without mistaking changed byte offsets for changed trees.

The CLI computes every requested result before performing in-place writes;
each changed file is replaced via a sibling temporary file rather than
truncating it. An I/O failure during a multi-file write is not a transaction
across files.

## Tests

```sh
(cd blood && blood test fmt)       # the rules, and that formatting twice changes nothing
mise run format:telos:check        # every Telos example in the repository
```

`blood/tools/golden.py` also records the formatted text of every program in the repository.
