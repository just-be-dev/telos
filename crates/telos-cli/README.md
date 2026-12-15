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
telos run [--entry NAME] FILE [ARG...]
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

Each `ARG` is one Telos literal, read with the Telos lexer and passed exactly
(`Int` is unbounded):

| Literal         | Examples                                            |
| --------------- | --------------------------------------------------- |
| `Int`           | `42`, `-7`, `123456789012345678901234567890`        |
| `Bool`          | `true`, `false`                                     |
| `String`        | `"text"`, `"a\n\"b\""` (shell-quote it: `'"text"'`) |
| `()`, tuples    | `()`, `(1, "a")`                                    |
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
| 2      | nothing rejected, but some part was not established: `check` without `--allow-incomplete`, and `run` always (it never runs guesses), including programs with an explicit `requires` row, which the checker does not check yet |
| 3      | `run`: the entry returned `Err(...)` (printed on stdout)                                |
| 4      | `run`: a defect ended the run (§8), e.g. `error[frame-limit]`                           |
| 64     | usage: unknown command or flag, a malformed `ARG`, no such entry, arguments that do not fit (`error[host-call]`) |
| 69     | not supported yet: an entry whose requirements are not proven empty, or a construct the runtime does not implement |
| 70     | internal: the runtime refused a program the checker admitted                            |
| 74     | output could not be written                                                             |

0, 1, 2 and 64 are those of `telos-check`.

## Not yet

Only pure entries run: an entry that may perform an effect is refused (69) because
executions cannot suspend on a host request yet. The host loop is `drive` in
`src/run.rs`; when `telos::Progress` gains a suspended state, that match stops
compiling until the state is handled there, and the capabilities `run` grants go to
`Program::start` (today it grants none). There is no flag for runtime limits or for
granting capabilities yet.
