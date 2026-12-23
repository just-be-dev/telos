# Where the language server differs from Rust's `telos-lsp`

    blood build telos.lsp.main -o out/telos-lsp
    python3 -I tools/parity_lsp.py [--edits N --seed S] [GROUP...]     # every message and exit status
    python3 -I tools/parity_lsp.py --latency                           # from a change to its diagnostics

An editor starts `out/telos-lsp` as it starts Rust's binary, without arguments. The script counts the differences below by
name; anything else is a failure. For a name in a pattern it asks Rust what the same name means as a type, and wants that
answer. The tests are in lsp/lsp_tests.blood.

## Rust's faults, fixed here

| Input | Rust | Blood |
|---|---|---|
| A message that is not JSON, not UTF-8, or no request, notification or response (a batch included) | The server ends with status 1 | An error answer with `id` null, code -32700 or -32600, and the session goes on. The header says where the next message starts |
| `\ud83d` alone in a string, which `JSON.stringify` writes for a text with half an emoji | The same end | U+FFFD, as wide in UTF-16 |
| A `Content-Length` larger than memory | Allocates it first: aborts (134) or panics (101) | Reads what arrives; status 1 when the input ends |
| A URI that is not escaped (`file:///my work/a.telos`, `/ä.telos`) | Ignores the document, with no diagnostics ever; error -32602 to a hover | A URI is a key: any string opens a document |
| Hover and definition on an error or effect in a pattern (`Err(Gone(id))`, `Ask.Get =>`) | null | The declaration, as everywhere else the name stands |
| The same on `Counter`, the effect `machine counter` declares inline | null | `effect Counter`, declared at the machine's `effect` keyword, which stands for the name |

## Other differences

- Blood accepts only objects as messages and parameters. serde also reads a message or a parameter object from an array of its
  fields in order (`[1,"initialize",{}]`), which is not in the protocol.
- When the editor closes the server's output, Blood ends by SIGPIPE (std leaves its default); Rust ends with status 1.
- Message texts of errors with `id` null and what goes to standard error are each server's own.

Programs with `Int8` to `UInt64` differ until the checker in `check/` has them; `--without-widths` counts their messages apart.

## How the names are found

Rust's linker tells an observer of each name it resolves. `ModuleGraph.link_with_references` does without a change to the linker:
it links the entry a second time as an ordinary module, whose names all get a suffix, and walks the result.
