# telos-cli

The native `telos` command over the Rust crates. Native only: it reads files and
standard input, so it is listed in `native_only` in `scripts/check-rust.sh`.

```sh
cargo run -p telos-cli -- check examples/atm.telos
cargo run -p telos-cli -- run --entry add script.telos 123456789012345678901234567890 -1
echo 'fn main() -> Int { 6 * 7 }' | cargo run -p telos-cli -- run -
```

## Interface

```text
telos check [--types] [--allow-incomplete] FILE...
telos run [--entry NAME] [--grant EFFECT]... FILE [ARG...]
telos help | --version
```

`FILE` is a path, or `-` for standard input (diagnostics then name `<stdin>`).

**`check`** is the port of the TypeScript `telos-check` (`src/check/cli.ts`): it parses
each file and runs `telos-check` on it, without the runtime. For each file it prints
every diagnostic as `FILE:LINE:COL: SEVERITY[CODE]: MESSAGE` (UTF-16 columns, as the
TypeScript reference), with `--types` each declaration's type as `  name: type`, then
`FILE: verified | incomplete | rejected`, all on stdout. A syntax error prints as
`error[syntax]` and counts as rejected; an unreadable file as `FILE: error[read]: ...`.
Flags may come anywhere; `--` ends them.

**`run`** loads `FILE` through the `telos` façade (`telos::load`: syntax, then the
checker gate, then the runtime's load), so only a verified program runs, and calls
`NAME` (default `main`) with the `ARG`s. The result goes to stdout, rendered as the
runtime prints values (`(Some(1), "a")`); warnings and errors go to stderr. Flags come
before `FILE`; everything after it is an entry argument, so `-7` needs no `--`.

**Host requests.** `--grant EFFECT` (repeatable, or `--grant=EFFECT`) grants the host
capability `EFFECT`, which must be an effect the program declares. The entry's checked
requirement row must be granted in full, or `run` refuses before any script code runs
(64). An operation that reaches the host prints as `? Effect.Op(args)` on stdout, and
`run` reads the answer, one Telos literal per line, from standard input. The answer is
checked against the operation's declared answer type; a refused answer is reported on
stderr as `telos: answer refused: ...` and the same request is asked again (its one-shot
token is still pending). The end of standard input cancels the execution (5), which
unwinds every installation in it. With `--grant`, `FILE` cannot be `-`.

Each `ARG` is one Telos literal, read with the Telos lexer and passed exactly
(`Int` is unbounded):

| Literal         | Examples                                            |
| --------------- | --------------------------------------------------- |
| `Int`           | `42`, `-7`, `123456789012345678901234567890`        |
| `Bool`          | `true`, `false`                                     |
| `String`        | `"text"`, `"a\n\"b\""` (shell-quote it: `'"text"'`) |
| `()`, tuples    | `()`, `(1, "a")`                                    |
| `Float`         | `1.5`, `-0.25` (finite binary64; provisional, P9)   |
| `List`          | `[]`, `[1, 2, 3]` (provisional, P6)                 |
| `Option`        | `Some(1)`, `None`                                   |
| `Result`        | `Ok(1)`, `Err(NotFound("x"))`                       |
| `error` values  | `NotFound("x")`, `Empty`                            |

The façade checks each value against the entry's parameter annotations and `error`
values against the program's declarations.

## Exit statuses

| Status | Meaning                                                                                 |
| ------ | --------------------------------------------------------------------------------------- |
| 0      | every file verified (`check`), or the entry returned a value that is not `Err` (`run`)  |
| 1      | a file was rejected (syntax or type error) or could not be read                         |
| 2      | nothing rejected, but some part was not established: `check` without `--allow-incomplete`, and `run` always (it never runs guesses) |
| 3      | `run`: the entry returned `Err(...)` (printed on stdout)                                |
| 4      | `run`: a defect ended the run (§8), e.g. `error[frame-limit]`                           |
| 5      | `run`: standard input ended while a host request was pending; the execution was cancelled |
| 64     | usage: unknown command or flag, a malformed `ARG`, no such entry, arguments that do not fit, a capability not granted or not declared (`error[host-call]`) |
| 69     | not supported yet: a construct the runtime does not implement                            |
| 70     | internal: the runtime refused a program the checker admitted                            |
| 74     | output could not be written                                                             |

0, 1, 2 and 64 are those of `telos-check`.

## Not yet

There is no flag for runtime limits.
