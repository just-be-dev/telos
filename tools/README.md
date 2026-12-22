# Telos formatter

`formatter.telos` is the implementation of `telos fmt`. Its entry point,
`format(tokens: List<Token>) -> String`, is a pure function of the input. The
formatter is embedded as Telos source in the native CLI and loaded by the same
checker and runtime that run user scripts. It has no host effects or I/O.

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
- Omit empty parentheses before a trailing closure on a name or member.
  Keep them when they contain comments or when removing them changes the call.
- Write alternatives (`type`, `effect`, `error` and machine `state`) on one line
  without a leading `|`: `type T = A(Int) | B`. When a later alternative starts a
  line, put the first one on its own line too, each with its `|`. Keep the `|` of
  `type T = | A`, which without it is an alias of the type `A`, and of a `|`
  separated from its alternative by a comment or a line break.
- Normalize horizontal spaces around operators, arrows, colons and commas.
  Keep calls, indexing, type arguments, paths, range operators, prefix minus
  and postfix propagation tight.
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

## Host boundary

The Rust compiler's [syntax layout API](../crates/telos-syntax/src/layout.rs)
uses the existing lexer/parser to produce the original token and comment
spellings in source order. It supplies parser roles for ambiguous punctuation
(such as a generic `<` versus a comparison, or a body brace versus a record).
Every indentation, whitespace and line-break decision is made by the Telos
function, not by the Rust host.

Each token is a record containing its exact `text`, its typed syntactic `role`
(the matching `Role` constructor named by `LayoutRole::constructor`), the count of preceding line `breaks`, and
whether it is `adjacent` to the previous token. Strings and interpolations
are opaque slices. The same function can be called by another Telos host with
this contract; we do not yet expose a browser or editor formatter API.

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

## Maturity and tests

The Rust CLI tests load the formatter itself, compare representative
input/output cases, exercise stdout/stdin, check and write modes, and format
the formatter source itself. A corpus test formats every syntactically valid
Telos file in the examples, std, test, conformance and CLI fixture trees
twice; the second result must be exactly the first.

```sh
cargo test -p telos-cli -p telos-syntax
telos check tools/formatter.telos
telos fmt --check tools/formatter.telos
```
