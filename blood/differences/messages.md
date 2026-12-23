# What Blood's errors say beyond Rust's

An error that a requirement clause leaves something out points at the call that brings the effect in, shows the calls from
there down to the request, and gives the clause to paste:

    error[requirements]: report needs Clock, which its signature doesn't list
        16:5  heading()        needs Clock
        11:5  stamp("report")  needs Clock
        7:15  Clock.Now        asks for it
        help: write `requires { Log, Clock }`, or handle Clock inside report

Rust says `report requires Clock outside its declared requirements`, at the declaration's first line. Unknown names, fields,
operations and members of a module suggest a close one (`help: did you mean `stamp`?`).

| | Rust | Blood |
|---|---|---|
| `telos check`, `telos test`, `telos repl` and the other commands | One line for each diagnostic | The line, then a line for each place and one for the help, indented by four |
| Requirement error of a declaration, implementation, machine or closure with a clause | At the declaration | At the first call; `core.Diagnostic.subject` keeps the declaration |
| Requirement error of a guard | At the guard | At the first call in it, in Rust's words |
| Requirement error of an argument or a callable type | At the value | The same, with the places |
| The WebAssembly module's JSON | | Also `related` and `help`, with an edit; `rendered` is still the one line |
| `telos-lsp` | | Also `relatedInformation`; the help is the last line of the message. A quick fix can use `core.Help.edit` |

## What the path is

`Reqs.path` (check/paths.blood) walks the edges between requirement rows backwards, from the clause to the nearest request:
the fewest calls, and of two ways as short the one written first. Checking only notes the position of each request and of the
call that made each edge; the path is found for an error. Those notes are kept beside the rows and are no part of a snapshot,
so that trying two types costs no more for them. Where no body makes the request, the path ends at the clause that lists the
effect. Another module, one of `std/` included, is named before the position.

## What the help is

- The clause lists all that is missing from it, the generic effects at the types they are asked with, in the names the module
  at hand has for them. It is left out when it cannot be written: the type is not decided in the body, or the effect is
  private to another module. An implementation without a name gets none for its own effect.
- A close name differs in at most a third of its letters. One that the module does not import is not suggested.

## What still matches

The conformance cases compare the place of a diagnostic. They get `Diagnostic.owner()`, the declaration, as before, and the
order of diagnostics goes by it too.

`TELOS_AS_RUST=1` makes the commands print one line for each diagnostic with a requirement error in Rust's words and place,
rebuilt from what Blood prints. The parity scripts set it, so everything else is still compared byte for byte.
`tools/messages.py` does the same for JSON, where the place of a requirement error is not compared.

## Tests

`check/messages_tests.blood`, `modules/modules_tests.blood`, `lsp/lsp_tests.blood`, `wasm/session_tests.blood`.

`tools/check_messages.py` follows the advice. It empties each `requires` clause of the repository's programs, checks that the
path starts at the error and ends at a request, pastes the clause it is given and wants the program to check again; and it
misspells each function once and wants the help to say so. One program cannot take its clause:
`check/corners/canonical-row-forward.telos`, where another error of the emptied clause remains.
