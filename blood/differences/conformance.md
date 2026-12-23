# Conformance: where Blood differs from Rust

The case format, the corpus reader and the comparison (`conformance/{format,corpus,loc,compare}`).

Rust's runner is gone. Before it went, five scripts (`tools/parity_conformance*.py` at a48d0da) compared the two on the corpora and on
thousands of damaged copies of them. What this file and the other `conformance-*.md` list is all that differed, besides the words
of a requirement error (`messages.md`), which `--informative` compares.

## Bugs of the Rust reader, fixed

`format.rs` promises to be at least as strict as `conformance/runner/fixture.ts`. Its serde derives accept two spellings
that the schema refuses, and Blood refuses them too (test "a struct is an object and a plain variant is text"):

1. **A struct written as the array of its fields**: `"loc": [1, 2]`, `"range": ["1", "3"]`, even a whole run. The derives
   read a struct from a sequence as well as from a map.
2. **A plain variant written as an object with `null`**: `"tier": {"legacy": null}`, `"load": {"ok": null}`, `{"unit": null}`.
   `serde_json` reads a unit variant either way.

No case of the repository uses either.

3. **`offset_of` with column 0** subtracts 1 from it, which panics in a debug build. Here it is `.None`, like a line 0
   (test "end of line and out of range"). A decoded `Loc` never has either.

## Differences by design

- The reason a file is refused for its shape is worded differently: it starts with the JSON path of the offending part
  (`$.runs[0].args[1].int: expected an integer as text, found a number`), where serde gives a line and column. Text that is
  not JSON gives both the line and column. The messages of `validate` are the same.
- `default_dir` looks for `conformance/cases` from the working directory upwards; Rust has the path of its crate compiled in.
- Rust turns every `\` of a source's name into `/`, for Windows. Here a name stays as it is.
