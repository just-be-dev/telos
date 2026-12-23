# Where the command differs from Rust's `telos`

The Rust command is gone. Before it went, `tools/parity_cli.py` (at d20b3f1) compared the two in some 9,000 runs and found nothing but
this. The tests are in
`cli/command_tests.blood` and `cli/literal_tests.blood`. `check`, `fmt` and `bind` also differ as `checker.md`, `fmt.md` and `bind.md` say.

## Bugs of the Rust version, fixed here

| Input | Rust | Port | Test |
|---|---|---|---|
| `telos compile -o ./a.telos a.telos`, or a link to the source as PATH | writes the artifact over the source: only the same spelling is refused | refused (64), however the path is written | "compile never writes over its source, however the path is written" |
| `telos compile -o - -` | "compile would overwrite FILE": it takes standard input and standard output for one file | writes the artifact of standard input to standard output | "compile reads standard input and writes standard output" |
| `telos run` with a pipe as FILE: `<(...)`, `/dev/stdin` | reads it twice, and runs the empty program it finds the second time: "No function named main" | runs the program | `parity_cli.py files` |
| A value of an imported module's `error`: `Lost("x")` as an argument or an answer | "No constructor or error named Lost": no literal names it, so a request that answers `Result<Int, Lost>` cannot be answered with it | `Lost("x")`, or `shape.Lost("x")`, `geo/shape.Lost("x")` | "a value of an imported module's type or error is written by its name, or its module's too" |
| A constructor two modules declare: `Dot` | the message names a way that is no literal, `Shape@geo/shape.Dot`; what `run` prints, `Shape.Dot`, is refused as an argument | `Shape.Dot`, with the module when two types share a name: `a/lib.T.A`. `run` prints the module only then | the same test |
| `Err(A)` where a union has a constructor `A` too | "A is ambiguous: write T.A or the error A": the error cannot be written | an `Err` carries an error, so `A` is the error | "what is read is written the same, and reads back as the same value" |
| A last comma after one value: `Some(1,)` | "a tuple needs at least two items", though `Rect(1.0, 2.0,)` is read | read | "a constructor's values may end with a comma" |
| A string with an `@` in a message: `"joe@example.com"` where an `Int` is expected, also in a diagnostic of `check` | shows `"example.joe.com"`: it takes every `name@id` for the name of an imported declaration | shows the string. Only the ids of the program's modules are names (`modules/link.blood`) | "only the names of the program's modules are respelled" |
| A refused answer that names an imported declaration, and any message about an artifact | shows the linked name, `Net@geo/shape.Try` | `shape.Net.Try`, as every other message | "an imported effect is asked, and answered with values of its module's types", "an artifact's messages name things as its source's do" |
| An answer that is not UTF-8 | ends the run without its cleanup, status 74 | refused and asked again, as any malformed answer | "an answer that is not UTF-8 is refused like any other" |

## New

`check --watch`, `run --watch`, `compile --standalone` (`compile.md`), `inspect --host` (`inspect.md`), `test`, `repl` and the cache with `--no-cache` (`../docs/cli.md`), with their lines in `telos help` and
in what a usage error prints. Diagnostics come with help (`messages.md`); `TELOS_AS_RUST=1` prints them as Rust did.

## Not bugs

- `telos help` names the port's `embed.Program.load` where Rust's names `telos_embed::Program::load`.
- `telos fmt -`, `check -` and `run -` with standard input closed (`<&-`) say that it cannot be read; Rust's runtime opens /dev/null in its place
  (`fmt.md`). As the source of answers, a closed input is one that has ended, in both.
- A program too large for the port's runtime (2^24 code words) is unsupported (69). No program known to us is.
