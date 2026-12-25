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

|                                                                                      | Rust                         | Blood                                                                                                                                                      |
| ------------------------------------------------------------------------------------ | ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `telos check`, `telos test`, `telos repl` and the other commands                     | One line for each diagnostic | The line, then a line for each place and one for the help, indented by four. On a terminal, a drawing of the source instead (`draw/`, `../../docs/cli.md`) |
| Requirement error of a declaration, implementation, machine or closure with a clause | At the declaration           | At the first call; `core.Diagnostic.subject` keeps the declaration                                                                                         |
| Requirement error of a guard                                                         | At the guard                 | At the first call in it, in Rust's words                                                                                                                   |
| Requirement error of an argument or a callable type                                  | At the value                 | The same, with the places                                                                                                                                  |
| The WebAssembly module's JSON                                                        |                              | Also `related` and `help`, with an edit; `rendered` is still the one line                                                                                  |
| `telos-lsp`                                                                          |                              | Also `relatedInformation`; the help is the last line of the message. A quick fix can use `core.Help.edit`                                                  |

## Names

Desugaring makes declarations, types and bindings of its own, and their names have a `#`, as in `impl impl Show#264`, `Two#row1`,
`#members:label:F:Pair`, `#row_arg0` and `#ok`. Rust prints them. Blood says what they stand for (`check/spoken.blood`), in every
message of the checker, also with `TELOS_AS_RUST=1`:

| Rust                                             | Blood                                                           |
| ------------------------------------------------ | --------------------------------------------------------------- |
| `impl impl Show#264 has no clause for Show.show` | `This implementation of Show has no clause for Show.show`       |
| `found impl E#264(String) for E`                 | `found impl(String) for E`                                      |
| `A is not a case of Two#row1`                    | `A is not a case of the rest of Two`                            |
| `Argument 1 of #members:label:F:Pair`            | `Argument 1 of label`                                           |
| `Pattern Count(#row_arg0) cannot match`          | `Pattern Count(_) cannot match`                                 |
| `found #ok`                                      | `found 'ok`, and that this is what the `Ok` of a `Result` holds |
| `` retains `#file_capability` ``                 | `retains the open file`                                         |

Copies of one body, made for the cases of a type, can fail at one place for one reason. What reads the same is said once, a finding about
`'ok` only where no other copy has it, and an unknown name that a refused label pattern would have bound is left out.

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
- What names a module that is not imported yet says so, `(import std/equal first)`, and comes after what needs no import.
- A close name differs in at most a third of its letters. One that the module does not import is not suggested.

## The other place

An error that has to do with two places shows both (`check/places.blood`), as the calls of a requirement are shown:

    7:24: error[type-mismatch]: Argument 2 of add: expected Int, found String
        5:16  b: Int  declared here

| Error                                                                                       | Other place                                |
| ------------------------------------------------------------------------------------------- | ------------------------------------------ |
| A name, type, operation or type parameter declared twice, or a name bound twice in a module | The first one, or the other one            |
| A call with too few or too many arguments, or one of another type                           | The declaration, or the parameter or field |
| An implementation's clause with other parameters, or no clause for an operation             | The operation                              |
| A `match` that leaves out a case                                                            | The case in its type                       |
| A result, or the value of a `let`, of another type than declared                            | That type                                  |
| An assignment to a name without `mut`, or of another type                                   | Where the name is bound                    |
| A `match` arm of another type than the one before                                           | An earlier arm                             |
| A second implementation for one type, a second use of a continuation                        | The first                                  |
| A closing bracket of another kind, a new line in an open list, or the end of the text       | The bracket that is open                   |

The error's own place and its first line are as before.

## What still matches

The conformance cases compare the place of a diagnostic. They get `Diagnostic.owner()`, the declaration, as before, and the
order of diagnostics goes by it too.

`TELOS_AS_RUST=1` makes the commands print one line for each diagnostic with a requirement error in Rust's words and place,
rebuilt from what Blood prints. The scripts that compare with Rust or with a recording set it.

## Tests

`check/messages_tests.blood`, `check/places_tests.blood`, `syntax/parser_tests.blood`, `modules/modules_tests.blood`, `lsp/lsp_tests.blood`, `wasm/session_tests.blood`.

`tools/check_messages.py` follows the advice. It empties each `requires` clause of the repository's programs, checks that the
path starts at the error and ends at a request, pastes the clause it is given and wants the program to check again; and it
misspells each function once and wants the help to say so. One program cannot take its clause:
`check/corners/canonical-row-forward.telos`, where another error of the emptied clause remains.
