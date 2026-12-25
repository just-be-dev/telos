# Where the formatter differs from `telos fmt`

The Rust command, which is gone, ran tools/formatter.telos. `tools/parity_fmt.py` (at d20b3f1) counted the first two rows as "Rust refused, fixed", the third
as "Rust unstable, fixed" and the closed input as "expected difference"; anything else it finds is a mismatch. The tests of
the first three are in fmt/fmt_tests.blood. A refusal ends the whole command with status 70: files not yet
reached are not looked at, and `--write` writes nothing.

| Input | Rust | Blood | Why |
|---|---|---|---|
| `apply()fn(x) { x }`: no space between an empty argument list and its closure | `error[formatter]: formatting would change syntax or comments; refused` | `apply fn(x) { x }` | To compare the trees, `preserves` cuts the dropped parentheses out of the source, and then reads `applyfn`. The port puts a space there before it formats |
| A comment that ends its line with two or more CRs (`// x\r\r\n`, or CRs at the end of the file) | The same refusal | The CRs are dropped, as white space at the end of a line | The tokens drop one CR as part of the line break and keep the rest in the comment. Written out, the comment ends its line with a CR again, which is dropped when the result is read back, so the two comments differ |
| `error E = // why`, then `A \| B` on the next line | `\| A \| B` at the level of `error`; formatting that again indents it | Indented by one level at once | A first name that gets a bar was not laid out as the alternative it becomes |
| A comment on a line of its own above `\| B`, `requires`, `\|>` and the like | At the level of the declaration, except right after `=` | At the level of the line below it | It is about that line. In a union, comments above all alternatives but the first moved out of it |
| A field whose value or pattern is a variable of its own name, `{ file: file, from: from }` | Kept | `{ file, from }` (spec §2.3.2) | The name alone says it. `{ file: file }` with nothing else stays, since `{ file }` is a block, except in a pattern |
| `fmt -` with standard input closed (`<&-`) | Formats an empty program, status 0 | `<stdin>: error[read]: Bad file descriptor (os error 9)`, status 1 | Rust's runtime opens /dev/null in place of a closed descriptor; Blood's does not, and an error is the better answer. |
| `--write` on a file with a set-user-ID, set-group-ID or sticky bit | Keeps it | Keeps only the read, write and execute bits | std's `Fs.write` does. The bits mean nothing on a source file. Seen by hand, not in a test |
