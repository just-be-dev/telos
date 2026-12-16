# Telos

Telos is an embeddable scripting language. It’s statically typed and
deterministic by default, with algebraic effects and scoped handlers.

**[Try Telos in your browser](https://telos.just-be.dev/repl/)** ·
[CLI guide](crates/telos-cli/README.md) ·
[Embedding guide](docs/embedding.md) ·
[Language spec](spec/README.md)

Telos is pre-release. See [implementation status](docs/implementation.md)
for which parts of the draft spec work today.

## Who answers a request?

The `Approval` effect defines a yes-or-no question. The `requires Approval`
clause tells the caller that `publish` may ask it.

```telos
effect Approval =
    | Wait(message: String) -> Bool

fn publish(title: String) requires Approval {
    if Approval.Wait("Publish {title}?") { "published" } else { "draft" }
}
```

Run the definitions above in the browser REPL, then call `publish`.
The REPL asks you to answer `Approval.Wait`. Enter `true` for `"published"`
or `false` for `"draft"`.

```telos
publish("First post")
```

For a test, define a handler that always declines.

```telos
impl decline() for Approval {
    Wait(_) => false
}
```

The [language spec](spec/03-direct-calls.md#34-supplying-implementations-with-given)
uses `given` to apply the handler to one call. The REPL doesn’t yet support
this syntax.

```telos
publish("First post") given decline()
```

Here `decline()` answers `false`, so `publish` returns `"draft"` without
prompting. A separate call to `publish` still needs an answer.

## Examples

- [ATM](examples/atm.telos) models authentication and withdrawals as a state machine.
- [Error recovery](examples/recovery.telos) shows how to catch errors and recover from failed requests.
- [Two-player checkers](examples/checkers/README.md) pairs Telos game logic with a Node.js terminal interface.

## Development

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
