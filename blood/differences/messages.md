# What an error says

An error that a requirement clause leaves something out points at the call that brings the effect in, shows the calls from
there down to the request, and gives the clause to paste:

    error[requirements]: report needs Clock, which its signature doesn't list
        16:5  heading()        needs Clock
        11:5  stamp("report")  needs Clock
        7:15  Clock.Now        asks for it
        help: write `requires { Log, Clock }`, or handle Clock inside report

Unknown names, fields, operations and members of a module suggest a close one (`help: did you mean `stamp`?`).

|                                                                             |                                                                                                                                                            |
| --------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `telos check`, `telos test`, `telos repl` and the other commands            | The line, then a line for each place and one for the help, indented by four. On a terminal, a drawing of the source instead (`draw/`, `../../docs/cli.md`) |
| Requirement error of a declaration, implementation or closure with a clause | At the first call; `core.Diagnostic.subject` keeps the declaration                                                                                         |
| Requirement error of a guard                                                | At the first call in it                                                                                                                                    |
| Requirement error of an argument or a callable type                         | At the value, with the places                                                                                                                              |
| The WebAssembly module's JSON                                               | Also `related` and `help`, with an edit; `rendered` is the one line                                                                                        |
| `telos-lsp`                                                                 | Also `relatedInformation`; the help is the last line of the message. A quick fix can use `core.Help.edit`                                                  |

## Names

Desugaring makes declarations, types and bindings of its own, and their names have a `#`, as in `impl impl Show#264`, `Two#row1`,
`#members:label:F:Pair`, `#row_arg0` and `#ok`. A message says what they stand for (`check/spoken.blood`):

| Made name               | Message                                                         |
| ----------------------- | --------------------------------------------------------------- |
| `impl impl Show#264`    | `This implementation of Show has no clause for Show.show`       |
| `impl E#264(String)`    | `found impl(String) for E`                                      |
| `Two#row1`              | `A is not a case of the rest of Two`                            |
| `#members:label:F:Pair` | `Argument 1 of label`                                           |
| `#row_arg0`             | `Pattern Count(_) cannot match`                                 |
| `#ok`                   | `found 'ok`, and that this is what the `Ok` of a `Result` holds |
| `#file_capability`      | `retains the open file`                                         |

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
  at hand has for them. It is left out when it cannot be written: the type is not decided in the body, the effect is
  private to another module, or an implementation's request of its own effect was taken for its own type and doesn't fit. An implementation without a name gets none for its own effect.
- What comes by a function that the declaration is given goes to the row variable in that parameter's type, not to the effects
  that today's callers need: `fn run<R>(work: fn() -> Int requires R) -> Int requires {}` gets `requires { R }`.
- The help is written when the whole program is checked, since a later declaration can give a function that needs more. Each
  error about one clause gives the same clause.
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

## In the conformance cases

They compare the place of a diagnostic, and get `Diagnostic.owner()`, the declaration. The order of diagnostics goes by it too.

## Tests

`check/messages_tests.blood`, `check/places_tests.blood`, `syntax/parser_tests.blood`, `modules/modules_tests.blood`, `lsp/lsp_tests.blood`, `wasm/session_tests.blood`.

`tools/check_messages.py` follows the advice. It empties each `requires` clause of the repository's programs, checks that the
path starts at the error and ends at a request, pastes the clause it is given and wants the program to check again; and it
misspells each function once and wants the help to say so. One program cannot take its clause:
`check/corners/canonical-row-forward.telos`, where another error of the emptied clause remains.
