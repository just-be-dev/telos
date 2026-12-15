# Telos

Telos is an embeddable language for scripts that need to ask the outside world
for something and wait for an answer. The same script can ask a person for
approval, use a test double, or let the application running it decide.

**[Try Telos in the REPL](https://telos.just-be.dev/repl/)**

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

From a checkout with [mise](https://mise.jdx.dev):

```sh
mise install
mise run repl        # local REPL
mise run build       # static site and REPL
mise run check       # JavaScript, TypeScript and spec checks
mise run check:rust  # Rust tests and Wasm build
```
