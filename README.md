# Telos

Telos is an embeddable language for scripts that need to ask the outside world
for something and wait for an answer. The same script can ask a person for
approval, use a test double, or let the application running it decide.

**[Try Telos in the REPL](https://telos.just-be.dev/)**

## Values and expressions

Try this in the REPL. A record update leaves the original intact, so the
result is `("draft", "published")`.

```telos
let post = { title: "First post", status: "draft" }
let next = { ..post, status: "published" }
(post.status, next.status)
```

## Who answers a request?

Paste each block into the REPL in order. First, declare an effect and a
function that uses it:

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

For a test, define a handler that always declines:

```telos
impl decline() for Approval {
    Wait(_) => false
}
```

`with` scopes the handler to one expression. This returns `"draft"` without
asking you, and the next plain call to `publish` asks again.

```telos
publish("First post") with decline()
```

For larger examples, see the [ATM state machine](examples/atm.telos),
[error recovery](examples/recovery.telos) and [two-player checkers](examples/checkers/README.md).

Telos is pre-release. See the [language spec](spec/README.md),
[implementation status](docs/implementation.md), [CLI guide](crates/telos-cli/README.md)
and [embedding guide for Rust and JavaScript](docs/embedding.md). [MIT license](LICENSE).

## Development

Every workflow is a [mise](https://mise.jdx.dev) task; mise installs Rust, Node and
Bun and the dependencies. `mise tasks` lists the rest, and
[docs/development.md](docs/development.md) describes them.

```sh
mise run setup                              # toolchains and dependencies
mise run telos:run examples/approval.telos  # the native CLI
mise run dev                                # local REPL on http://127.0.0.1:4173/
mise run test                               # Rust and JavaScript tests
mise run check                              # everything CI runs
```
