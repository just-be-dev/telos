# The `telos` command

`telos` checks, runs and formats Telos programs from files or standard input. It is
written in Blood (`blood/cli/`) and builds for Linux and for Macs with Apple silicon.

After [setup](development.md), check and run the [ATM example](../examples/atm.telos)
from the repository root:

```sh
mise run telos:check examples/atm.telos
mise run telos:run --entry offline examples/atm.telos
```

`offline` supplies a test bank. The first withdrawal succeeds. In the second session,
the bank rejects the PIN and the ATM refuses the withdrawal:

```text
(Ok((7, 50)), (Err(BankError), Err(NotAuthenticated)))
```

The default entry point, `main`, runs one session and leaves `Bank` to the host.
Use `--grant Bank` to answer its requests in the terminal:

```sh
mise run telos:run --grant Bank examples/atm.telos
```

Enter `Ok(7)` for the account number, then `Ok((7, 50))` for the receipt:

```text
? Bank.Authenticate("1234")
Ok(7)
? Bank.Withdraw(7, 50)
Ok((7, 50))
Ok((7, 50))
```

The last line is the result of `main`. To run a program from standard input instead,
use `-` for the file name:

```sh
echo 'fn main() -> Int { 6 * 7 }' | mise run telos:run -
```

`mise run build:telos` builds the native executable at `blood/out/telos`.
`mise run telos ARGS...` passes any arguments to `telos`. Paths are relative to
the directory you run mise from, and standard input is passed through.

## Interface

```text
telos check [--types] [--allow-incomplete] [--watch] FILE...
telos run [--entry NAME] [--grant EFFECT]... [--watch] FILE [ARG...]
telos compile [--standalone | --js [--metered]] [--out PATH] FILE
telos inspect [--entry NAME]... [--json | --host NAME=EFFECT,...]... FILE
telos doc [FILE] [NAME... | -k TEXT]
telos fmt [--check | --write] FILE...
telos bind --target TARGET --out DIR [--entry NAME]... [--option KEY=VALUE]...
           [--force | --check] FILE
telos bind --list-targets
telos test [-k TEXT] [--update] [PATH...]
telos debug [--entry NAME] [--grant EFFECT]... FILE [ARG...]
telos debug --replay RECORDING [FILE]
telos debug --dap
telos repl [-e EXPR | --type EXPR]...
telos workflow start [--entry NAME] DIR ID FILE [ARG...]
telos workflow tick | list DIR [ID]
telos workflow signal DIR ID SOURCE TEXT
telos workflow answer DIR OPERATION ANSWER
telos workflow cancel DIR ID
telos help | --version
```

`-h` and `--help` are `help`, and `-V` is `--version`.

`FILE` is a path, or `-` for standard input (diagnostics then name `<stdin>`).
Imports resolve against the directory of `FILE` (`main.telos` and `./main.telos` both
mean the working directory) and cannot leave it; standard input resolves against the
working directory. See [docs/module-loading.md](module-loading.md#the-cli-host).

**`check`** parses and checks each file without running it. It prints
every diagnostic as `FILE:LINE:COL: SEVERITY[CODE]: MESSAGE` (UTF-16 columns),
or as [a drawing](#errors) on a terminal,
with `--types` each declaration's type as `  name: type` (an implementation without a name
is there with its effect alone, as `impl Shape<Circle>`), then
`FILE: verified | incomplete | rejected`, all on stdout. On a terminal that line also
counts the errors and warnings. A syntax error prints as
`error[syntax]` and counts as rejected; an unreadable file as `FILE: error[read]: ...`.
Flags may come anywhere; `--` ends them. `--watch` stays and checks a file again when it,
or a module it imports, is saved.

**`run`** loads `FILE` (syntax, then the
checker gate, then the runtime's load), so only a verified program runs, and calls
`NAME` (default `main`) with the `ARG`s. The result goes to stdout, rendered as the
runtime prints values (`(Some(1), "a")`); warnings and errors go to stderr. A defect names the
calls that led to it, and a deadlock what each task waits for ([below](#when-a-run-fails)). Flags come
before `FILE`; everything after it is an entry argument, so `-7` needs no `--`.
`--watch` stays and runs again when `FILE`, or a module it imports, is saved. The new
program is loaded and checked first: if it is refused, its errors are printed and a run
still going is left alone. Otherwise that run is cancelled, its cleanup runs, and the new
one starts. A run that is acquiring something waits for that answer first. Ctrl-C ends it all, without cleanup.

**`fmt`** formats the source without evaluating or type-checking the input
program. With one file (or `-` for stdin), it prints the formatted source to
stdout. `--write` replaces changed files in place; `--check` writes nothing and
exits 1 if any file needs formatting. Both flags accept multiple files. Syntax
errors and formatter safety refusals are reported on stderr; no files are
written if any input cannot be parsed or safely formatted. Imports need not
resolve.

`fmt` also gives implementations their capital names. In a program
that still has `impl counting_from(n: Int) for Counter`, it writes
`CountingFrom` at the declaration, in `given` and everywhere else the name is
used, and drops empty parentheses. A name from another module changes too when
`fmt` can read that module: it looks for `a/b.telos` in the file's folder and in
those above it. Files can be formatted one at a time and in any order, since
either spelling works behind an import. A name stays as it is where the capital
one is taken, as in `impl counter() for Counter`.

It also takes out the dot that older programs have in `import a/b.{x}`, which is now
written `import a/b {x}`. Both run.

See [the formatter guide](formatting.md) for the style.

```sh
telos fmt main.telos
telos fmt --write main.telos helpers.telos
telos fmt --check main.telos helpers.telos
echo 'fn main(){1+2}' | telos fmt -
```

`FILE` may also be an artifact written by `compile`. `run` recognises it by its
magic bytes and loads it with the runtime alone,
without the parser or the checker. It runs the same way. Diagnostics have no
source to point into, so they print as `FILE: error[code]: message`. A damaged
artifact, or one of another format version, is refused as `FILE: error[artifact]:
...` with status 1.

**`compile`** loads `FILE` as `run` does (module graph, checker gate, runtime load)
and writes its checked artifact to `PATH`. The default `PATH` is `FILE` with the
extension `.telosc`, and `-` means stdout. Standard input needs `--out`. A
program that would not run is not compiled and gets the same status as `run`
(1, 2 or 69). The artifact is versioned and trusted. See
[docs/artifacts.md](artifacts.md). `--standalone` writes one executable file that runs
the `main` of `FILE` with its command line instead; `main` takes a `List<String>`,
returns the `Output` of `std/cli` and requires no effect. `--js` writes the program as a JavaScript
module, which runs without Telos or WebAssembly: `app.telos.js` for `app.telos`, with its TypeScript types beside it in
`app.telos.d.ts`. It takes an artifact too, but that has no types ([docs/compiled-js.md](compiled-js.md)).

**`doc`** prints what there is and how to use it ([below](#looking-things-up)).

**`inspect`** prints what a host has to implement for the program to work
([below](#what-a-host-has-to-implement)). `--json` prints the program's host contract instead, as JSON for tools
([docs/host-contract.md](host-contract.md)), and `--host NAME=EFFECT,...` prints where each
entry can run, and what the other hosts lack. **`bind`** writes host bindings
for its entries into `DIR` with a target's generator and keeps a manifest of what it
wrote, so reruns update only its own unedited files
([docs/telos-bind.md](telos-bind.md)).

**`test`** finds the test files in each `PATH` (default: the working directory) and runs
their [`std/test`](../lib/std/README.md) suites. `-k TEXT` runs the cases with `TEXT` in
`SUITE > CASE`, and `--update` rewrites a file's `// expect-error` comments to the errors
it gives. A test file is a main file, so an `impl Clock` without a name in it is the `Clock` of all its cases,
also in the modules it imports. **`repl`** evaluates expressions and keeps definitions, in the terminal; `-e`
(`--eval`) evaluates one expression and `-t` (`--type`) shows its type. **`debug`** goes through a run statement by
statement, forward and back ([docs/debugging.md](debugging.md)). With `--replay` it goes through a run
that another host recorded ([docs/devtools.md](devtools.md)).

**Host requests.** `--grant EFFECT` (repeatable, or `--grant=EFFECT`) grants the host
capability `EFFECT`, which must be an effect the program declares. An effect of the
entry script (or of `std/module`) is named plainly (`Ask`), unless a module it imports
uses the prelude's effect of that name: then `File` is the prelude's and `main.File` is
the script's. An effect declared in an imported module is named by its module path and name, `io.Ask` or
`counters/local.Tick`; the path's last segment alone (`local.Tick`) also works when
exactly one imported module with that segment declares the effect, and the linked name
(`Tick@counters/local`) is accepted too. A plain name never selects an imported effect,
and an ambiguous spelling is refused (64). Requests print imported effects by module
path (`? io.Ask.Question()`). The entry's checked
requirement row must be granted in full, or `run` refuses before any script code runs
(64). An operation that reaches the host prints as `? Effect.Op(args)` on stdout, and
`run` reads the answer, one Telos literal per line, from standard input. The answer is
checked against the operation's declared answer type; a refused answer is reported on
stderr as `telos: answer refused: ...` and the same request is asked again (its one-shot
token is still pending). The end of standard input cancels the execution (5), which
unwinds every installation in it. With `--grant`, `FILE` cannot be `-`.

Each `ARG` and each answer is one Telos literal, read with the Telos lexer and passed
exactly (`Int` is unbounded):

| Literal        | Examples                                                                     |
| -------------- | ---------------------------------------------------------------------------- |
| `Int`          | `42`, `-7`, `123456789012345678901234567890`                                 |
| `Bool`         | `true`, `false`                                                              |
| `String`       | `"text"`, `"a\n\"b\" \{x}"` (shell-quote it: `'"text"'`)                     |
| `()`, tuples   | `()`, `(1, "a")`                                                             |
| `Float`        | `1.5`, `-0.25` (no exponent; finite binary64; provisional, P9)               |
| `List`         | `[]`, `[1, 2, 3]` (provisional, P6)                                          |
| records        | `{ x: 1, y: 2 }`, `{}` (any field order, a trailing comma)                   |
| union values   | `Circle(1.5)`, `Dot`, `Door.Open` (qualified when two unions share the name) |
| `Option`       | `Some(1)`, `None`                                                            |
| `Result`       | `Ok(1)`, `Err(NotFound("x"))`                                                |
| `error` values | `NotFound("x")`, `Empty`                                                     |

A constructor resolves against the program's declarations: the value keeps the union
that declares it (`More.Dot`, from `type More = | ..Shape | Star`, is Shape's `Dot`). The
runtime then checks each argument against its parameter's declared type and each answer
against the operation's answer type, through aliases, type arguments, spreads, records
(closed unless the type has `..R`), `Option`, and the error set of a `Result`; the CLI
adds no checks of its own. A type parameter takes any value, except in the answer of a generic
effect: that has the type arguments of the instance that asks, which the request shows
(`? Store<Int>.Get("n")`). No value is a function. A value prints as the literal that reads back to it: Floats
are written without an exponent (`100000000000000000000000.0`) and strings
escape `\{`; a constructor is qualified only when its name alone is ambiguous.

## Looking things up

`telos doc` answers what the standard library, the language or a file of yours offers, without a look at the source. It prints
Telos without the bodies: each declaration with its whole type and the comment above it.

```text
$ telos doc cache.Cached
import std/cache {Cached}

// Answers each request to F with the kept answer. Without one it asks the outer implementation
// of F and keeps what it says for `seconds`. An `Err` is passed on and not kept. Effects that share
// a store need a `name` each.
impl Cached<F>(name: String, seconds: Int) for F requires { Cache, F }

// What keeps the answers, by the operation and the arguments of the request. `operation` starts with the name that
// `Cached` was given, as in `prices.Of`. `seconds` is how long an answer may be used.
effect Cache =
    | Lookup(operation: String, arguments: Json) -> Json?
    | Store(operation: String, arguments: Json, answer: Json, seconds: Int) -> ()
```

| Command                    | Prints                                                                                         |
| -------------------------- | ---------------------------------------------------------------------------------------------- |
| `telos doc`                | what is built in, and every standard module with a line about it                               |
| `telos doc std/list`       | a whole module. `list` alone will do                                                           |
| `telos doc list.sort_by`   | one function, type, effect or implementation, then the types, effects and errors that it names |
| `telos doc map`            | everything called `map`, by module                                                             |
| `telos doc List.length`    | something built in. `List`, `Task` or `Wait` alone is all of it                                |
| `telos doc Wait.Sleep`     | the effect with that operation, or the type with that case                                     |
| `telos doc -k "sort list"` | a line for whatever has all of these words in its name, type or comment                        |
| `telos doc app.telos`      | what a file exports, or all of it when it exports nothing                                      |
| `telos doc app.telos NAME` | one thing in the file, private or not, or in a module that it imports                          |

What an author left out of a signature is there as the checker has it: types, results and what a call `requires`. `E` then
stands for the errors of an argument and `R` for what a callback requires. A signature that is written in full stays as it is.
An alias stays the name that it is.

The comment of a declaration is the `//` lines right above it. The one that a file starts with is about the module, if an empty
line or an import follows. A `// @version` line isn't part of either. A name that isn't there gives status 1 and the names closest to it.

## What a host has to implement

`telos inspect` reads a program and says what is left for its host. For a small shop:

```text
$ telos inspect shop.telos
The host implements Catalog and Payments.

effect Catalog =
    // The price in cents, and `None` for what the shop doesn't have.
    | Price(item: String) -> Int?

effect Payments =
    // Takes the money once, also when it's asked again for the same order.
    | Charge(order: String, cents: Int) -> Result<Receipt, Declined>

Needed by:

fn main(order: String, items: List<String>) -> Result<{ cents: Int, id: String }, Declined> requires { Catalog, Payments }
fn quote(item: String) -> Int? requires Catalog

The program handles Basket itself. Only a host that calls total has to implement it.

Types and errors in these:

type Receipt = { id: String, cents: Int }

error Declined(reason: String)
```

- **Which functions**: `main`, those that are `pub`, and those that nothing else in the file uses. The others are helpers. An
  effect that only helpers need is handled by whoever calls them, so it isn't left for the host. `--entry NAME` asks about one
  function, helper or not: `--entry quote` needs only `Catalog`.
- **Names**: `Actors@actor` is `Actors` of the module `actor`. A host names it that way too ([embedding](embedding.md)), and
  `--grant` takes it.
- **What the language and the library declare** is there like any other effect: `Wait`, or `Equal@std/equal` for a `==` on a type
  that the caller chooses. `Iterate` never is: it comes with the type that a `for` goes through.
- **No host can call** a function that takes another function, for example. It is listed with the reason, and asking for it by
  name is an error (69).

The declarations say what goes in and out. How an operation has to behave is only in its comment, so that's the place to write
whether it may be asked twice, or how long it may take. These hold for every host:

- An operation that answers `Never` ends the run: there is no answer for the host to give.
- With `Task.scope` or `Effect<Wait>.Choose` more than one request waits at once, in any order ([concurrency](concurrency.md)).
- An answer that doesn't fit the type is refused, and the request keeps waiting.

A program that imports modules from outside its folder is refused as it is by `run`
([module loading](module-loading.md#the-cli-host)).

## Errors

On a terminal an error shows the source, with every place that has to do with it. The layout is that of
[miette](https://docs.rs/miette), a Rust library:

```text
Error: requirements

  × report needs Clock, which its signature doesn't list
   ╭─[main.telos:4:34]
 1 │ effect Clock = | Now -> Int
 2 │ fn stamp() -> Int requires Clock { Clock.Now }
   ·                                    ────┬────
   ·                                        ╰── asks for it
 3 │
 4 │ fn report() -> Int requires {} { stamp() }
   ·                                  ━━━┯━━━
   ·                                     ╰── needs Clock
   ╰────
  help: write `requires { Clock }`, or handle Clock inside report

main.telos: rejected, 1 error
```

Anywhere else, such as in a pipe, a file or a CI log, the first line of an error is always
`FILE:LINE:COL: SEVERITY[CODE]: MESSAGE`, for scripts and editors to read. The other places and the help follow it,
indented by four:

```text
main.telos:4:34: error[requirements]: report needs Clock, which its signature doesn't list
    4:34  stamp()    needs Clock
    2:36  Clock.Now  asks for it
    help: write `requires { Clock }`, or handle Clock inside report
main.telos: rejected
```

`check`, `run`, `compile`, `test`, `repl` and the other commands all do the same, with syntax errors, errors of the checker and
failures of a run. The environment can choose:

| Variable                        | Effect                                                                                    |
| ------------------------------- | ----------------------------------------------------------------------------------------- |
| `NO_GRAPHICS=1`, or `TERM=dumb` | the plain lines on a terminal too, for a screen reader for example                        |
| `NO_GRAPHICS=0`                 | drawings everywhere, 120 columns wide where there is no terminal, for example in a CI log |
| `NO_COLOR`                      | no color. A drawing never needs it: the main place has a heavier line                     |
| `FORCE_COLOR`, `CLICOLOR_FORCE` | color in a drawing that doesn't go to a terminal                                          |
| `LC_ALL`, `LC_CTYPE`, `LANG`    | a drawing in ASCII unless the first of them that is set says UTF-8, or with `TERM=linux`  |

A drawing fits the width of the terminal: a long line shows only the part around its places.
The [REPL and the tour](../repl/README.md) on the site draw errors the same way.

## When a run fails

A defect prints where it was raised, then the calls down to it, the last one first. A drawing marks the same places in
the source.

```text
fees.telos:8:15: error[division-by-zero]: Division by zero in /
    16:13  Rate.Now                  in rate, answered by impl Fees
    23:16  rate(x)                   in total
    29:5   total([1, 2]) given Fees  in main
```

A row is a call that hadn't returned, or an operation that hadn't got its answer yet, with the implementation that was
working on it. Calls inside the standard library are left out. When several functions in a row ended with the next call, only
the last of them is there: a call in tail position takes the place of its caller.

When every task waits for another one, the error says what each waits for:

```text
counter.telos: error[control]: Deadlock: every task waits, and none waits on the host
    25:9                  ask(Flush)                        task 0 waits for an answer that only task 0.1 can give, in main
    23:5                  serve(counter, fn {...            in main
    std/inbox.telos:30:1  impl Mailbox<M> for Mail<M> {...  task 0.0 waits for a call to impl inbox.Mailbox
    10:5                  for message in inbox {...         task 0.1 waits for an answer that only task 0.0 can give, in counter
```

Here `counter` kept the resolver that `ask` waits for and went back to its inbox. Task `0` is the entry's own, and `0.1`
the second one it started.

`telos test` prints the same for a case, and the WebAssembly module has it as `related` in the diagnostic. A program compiled
to JavaScript only says where the defect was raised, and one run from an artifact has no source to point into.

## The cache

`check`, `run`, `compile` and `test` keep each program they verify, so that the same program
is not parsed and checked again. The output, the messages and the exit status are the same
either way. A program counts as the same when the text of `FILE` and of every module it
imports is, each import still resolves to its file, `FILE` has the same path as before, and
`telos` is the same build. Anything refused is checked every time, and `--watch` does not use
the cache.

The files are in `telos` in the user's cache folder: `$XDG_CACHE_HOME` if it is set, otherwise
`~/Library/Caches` on a Mac and `~/.cache` elsewhere. The folder is made for its user alone and
is ignored when another user owns it or may write to it. At about 128 MB or 4,096 programs the
ones used longest ago go. It can be deleted at any time.

`--no-cache` leaves the cache alone for one command, and `TELOS_CACHE=off` for all of them;
`TELOS_CACHE=DIR` puts it in `DIR`. If something is wrong with the cache, the program is checked
as if there were none, and nothing is said.

## Workflows

`telos workflow` runs programs that last longer than a process: a booking that waits a day
for an approval, or a subscription. Each command takes the run up from
[its journal](../blood/journal/README.md), goes as far as it can and ends, so nothing has to stay up
in between. [The examples](../examples/workflow/README.md) go through two of them.

```sh
telos workflow start runs trip-1 trip.telos '"JFK-LIS"' '"Lisbon"'
# ask trip-1/0/0 Flights.Book("JFK-LIS")
telos workflow answer runs trip-1/0/0 'Ok("ticket-1")'
# ask trip-1/0/1 Hotels.Reserve("Lisbon")
```

`--at SECONDS`, after the name of the command and before `DIR`, gives any of them another time than the clock's, as a Unix time:
`telos workflow tick --at 1800000000 runs`.

A command prints what the run waits for now, or how it ended, one line each:

| Line                       | Meaning                                                                                              |
| -------------------------- | ---------------------------------------------------------------------------------------------------- |
| `ask OPERATION REQUEST`    | do this and give the result to `answer`                                                              |
| `ask-again OPERATION ..`   | the same, for a request that was printed before. It may have been done already, so check first       |
| `withdrawn OPERATION ..`   | a request that was printed and isn't needed any more, because a deadline passed or the run ended     |
| `sleep OPERATION until T`  | `Wait.Sleep`, over at the Unix time `T`. Any command after that goes on, usually `tick`              |
| `receive OPERATION SOURCE` | `Wait.Receive`, answered by `signal`                                                                 |
| `again ID STATE`           | the entry returned `Again(STATE)` and starts over ([std/workflow](../lib/std/README.md#stdworkflow)) |
| `done ID VALUE`            | the entry returned, `Err(..)` included                                                               |
| `failed ID MESSAGE`        | a defect ended the run                                                                               |
| `cancelled ID`             | `cancel` ended the run, after its cleanup                                                            |

- **The host side is yours.** The command keeps time and messages. Everything else goes out as `ask`, and
  a script or a person does it. Send the operation's ID along as the idempotency key: it stays the same
  however often a worker is lost.
- **Something has to call `tick`,** such as cron every minute. Without a `sleep` line that is due, `tick` changes nothing
  but asks again.
- **A cancelled run may still ask.** `cancel` finishes an acquire that has begun and then lets go of what the run holds, so
  it can print `ask` or `ask-again`. `cancelled` comes after the last answer.
- **A deadline goes first.** A message or an answer that comes after a deadline is too late, even when no command ran in
  between. A message that comes early waits until the program asks for it.
- **A run keeps its program.** `start` stores the compiled program in `DIR/ID`, so you can change the source while runs
  are under way. They finish on the old one.
- **One command at a time** works on a run. A second one is refused and can be repeated.
- **Arguments and answers are in the journal** as they are, so keep passwords out of them.

`DIR` is on one machine. There are no workers on several machines, no child workflows and no retention: a run's folder
stays until you delete it.

## Machine code

On Linux and Macs, `run`, `test` and standalone programs turn functions that run often into
machine code while the program runs. A program gives the same results either way. `TELOS_JIT=off`
turns this off ([blood/jit](../blood/jit/README.md)).

## Exit statuses

| Status | Meaning                                                                                                                                                                                                                                                                          |
| ------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 0      | every file verified (`check`), a value returned (`run`), or formatting succeeded (`fmt`)                                                                                                                                                                                         |
| 1      | a file was rejected (syntax or type error) or could not be read, or is a damaged artifact or one of another format version; `bind --check`: stale bindings; `fmt --check`: needs formatting; `inspect --host`: an entry fits no host; `test`: a case failed; `doc`: no such name |
| 2      | nothing rejected, but some part was not established: `check` without `--allow-incomplete`, and `run` always (it never runs guesses)                                                                                                                                              |
| 3      | `run`, `repl`: the entry returned `Err(...)` (printed on stdout)                                                                                                                                                                                                                 |
| 4      | `run`, `repl`: a defect ended the run (§8), e.g. `error[frame-limit]`                                                                                                                                                                                                            |
| 5      | `run`: standard input ended while a host request was pending; the execution was cancelled                                                                                                                                                                                        |
| 64     | usage: unknown command or flag, a malformed `ARG`, no such entry, arguments that do not fit, a capability not granted or not declared (`error[host-call]`)                                                                                                                       |
| 69     | not supported yet: a construct the runtime does not implement; `bind`: an entry or type the target cannot bind                                                                                                                                                                   |
| 70     | internal: the runtime refused a program the checker admitted                                                                                                                                                                                                                     |
| 73     | `bind`: files in the way in `DIR`; nothing was written                                                                                                                                                                                                                           |
| 74     | output could not be written (`compile`: the artifact)                                                                                                                                                                                                                            |

0, 1, 2 and 64 are those of `telos-check`.

## Not yet

There is no flag for runtime limits.
