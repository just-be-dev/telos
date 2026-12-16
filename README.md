# Telos

Telos is an embeddable scripting language. A script can ask for approval and
wait for an answer. The same code can prompt a person in the browser, get a
fixed answer in a test, or let a Rust or JavaScript application decide.

**[Try Telos in your browser](https://telos.just-be.dev/repl/)** ·
[CLI guide](crates/telos-cli/README.md) ·
[Embedding guide](docs/embedding.md) ·
[Language spec](spec/README.md)

Telos is pre-release. See [implementation status](docs/implementation.md)
for which parts of the draft spec work today.

## Who answers a request?

Run these blocks in order in the browser REPL. The first defines an effect
called `Approval` and a function that needs it. The `requires Approval`
clause tells the caller that `publish` may ask a yes-or-no question.

```telos
effect Approval =
    | Wait(message: String) -> Bool

fn publish(title: String) requires Approval {
    if Approval.Wait("Publish {title}?") { "published" } else { "draft" }
}
```

Call the function. With no handler installed, the REPL asks you to answer
`Approval.Wait`. Enter `true` for `"published"` or `false` for `"draft"`.

```telos
publish("First post")
```

For a test, define a handler that always declines.

```telos
impl decline() for Approval {
    Wait(_) => false
}
```

Use `with` to apply the handler to one call.

```telos
publish("First post") with decline()
```

This returns `"draft"` without prompting. Run `publish("First post")`
on its own and the REPL will ask you again.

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
