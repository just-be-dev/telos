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

For example, suppose a blog needs approval before publishing a post.
We can define an `Approval` effect with one operation, `Wait`, that takes
a message and returns a boolean.

```telos
effect Approval =
    | Wait(message: String) -> Bool

fn publish(title: String) requires Approval {
    if Approval.Wait("Publish {title}?") { "published" } else { "draft" }
}
```

`requires Approval` tells callers that `publish` may request approval.
The function uses the answer to decide whether to publish the post.

Run the definitions above in the browser REPL, then call `publish`.
The REPL asks you to answer `Approval.Wait`. Enter `true` for `"published"`
or `false` for `"draft"`.

```telos
publish("First post")
```

To test the draft case without a prompt, use `impl` to define a handler
that always declines.

```telos
impl decline() for Approval {
    Wait(_) => false
}
```

Use `given` to apply the handler to one call.

```telos
publish("First post") given decline()
```

This call returns `"draft"`. The handler is scoped to this call, so calling
`publish` again without `given` brings back the REPL prompt.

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
