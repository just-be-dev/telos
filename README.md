# Telos

Telos is an embeddable scripting language. It’s statically typed and
deterministic by default, with algebraic effects and scoped handlers.

**[Try Telos in your browser](https://telos.just-be.dev/repl/)** ·
[CLI guide](crates/telos-cli/README.md) ·
[Embedding guide](docs/embedding.md) ·
[Language spec](spec/README.md)

Telos is pre-release. See [implementation status](docs/implementation.md)
for which parts of the draft spec work today.

## Effects and handlers

An effect declares the operations a function can request. A handler
implements those operations. This lets callers change how a request is
handled without changing the function.

In a board game, moving a piece requires a die roll. We can define a
`Die` effect with one operation, `Roll`, that returns an integer.

```telos
effect Die =
    | Roll -> Int

fn move_piece(position: Int) -> Int requires Die {
    position + Die.Roll
}
```

`requires Die` tells callers that `move_piece` needs a die. The function
knows how to calculate the new position. The caller decides how to
produce the roll.

Run the definitions above in the browser REPL, then move a piece from
square 10.

```telos
move_piece(10)
```

When the REPL asks for the result of `Die.Roll`, enter `4`. The piece
lands on square `14`.

For a repeatable test, use `impl` to define a handler that always
returns the same roll.

```telos
impl fixed_die(value: Int) for Die {
    Roll => value
}
```

Use `given` to supply the handler for a single call.

```telos
move_piece(10) given fixed_die(6)
```

This call returns `16` without prompting. A subsequent call to `move_piece(10)`
without `given` prompts for a fresh roll.

## Examples

- [ATM](examples/atm.telos) models authentication and withdrawals as a state machine.
- [Error recovery](examples/recovery.telos) shows how to catch errors and recover from failed requests.
- [Two-player checkers](examples/checkers/README.md) pairs Telos game logic with a Node.js terminal interface.

## Local development

Install [mise](https://mise.jdx.dev) and run these commands from the repository
root. The [development guide](docs/development.md) lists the full set of tasks.

```sh
mise run setup                              # toolchains and dependencies
mise run telos:run examples/approval.telos  # the native CLI
mise run dev                                # local REPL on http://127.0.0.1:4173/repl/
mise run test                               # Rust and JavaScript tests
mise run check                              # everything CI runs
```

## License

[MIT](LICENSE)
