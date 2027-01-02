# ![Telos](design/telos/lockup.svg)

Telos is an embeddable scripting language. It’s statically typed and
deterministic by default, with algebraic effects and scoped handlers.

**[Try Telos in your browser](https://telos.just-be.dev/repl/)** ·
[CLI guide](docs/cli.md) ·
[Debugging](docs/debugging.md) ·
[Devtools](docs/devtools.md) ·
[Embedding guide](docs/embedding.md) ·
[Checked artifacts](docs/artifacts.md) ·
[Compiling to JavaScript](docs/compiled-js.md) ·
[Language spec](spec/README.md)

> **Status:** Telos is an experimental project. The language will change, and
> the syntax is not stable. Contributions may or may not be accepted.

See [implementation status](docs/implementation.md) for which parts of the
draft spec work today.

## Effects and handlers

An effect declares the operations a function can request. A handler
implements those operations. This lets callers change how a request is
handled without changing the function.

To roll two dice and add the results, we can define a `Die` effect with
one operation, `Roll`, that returns an integer.

```telos
effect Die =
    | Roll -> Int

fn roll_dice() -> Int requires Die {
    Die.Roll + Die.Roll
}
```

`requires Die` tells callers that `roll_dice` needs an implementation of
`Die`. The function adds the two rolls. The caller decides how to produce them.

Run the definitions above in the browser REPL, then call `roll_dice`.

```telos
roll_dice()
```

The REPL prompts once for each `Die.Roll`. Enter `4` and then `3`.
The function returns `7`.

For a repeatable test, use `impl` to define a handler that always
returns the same roll.

```telos
impl FixedDie(value: Int) for Die {
    Roll => value
}
```

Use `given` to supply the handler for a single call.

```telos
roll_dice() given FixedDie(6)
```

Both rolls return `6`, so `roll_dice()` returns `12` without prompting.
Calling `roll_dice()` without `given` prompts for both rolls again.

## Examples

- [ATM](examples/atm.telos) models authentication and withdrawals as a state machine.
- [Error recovery](examples/recovery.telos) shows how to match errors and recover from failed requests.
- [Modules](examples/modules/README.md) splits programs into files with static imports, `pub` and `pub opaque`, and loads plugins through a fixture for the `Module<T>` effect.
- [Standard library](lib/std/README.md): `std/option`, `std/result`, `std/list`, `std/iterate`, `std/pair`, `std/int`, `std/float`, `std/string`, the test library `std/test` and generated inputs with `std/property`, effects performed by another program with `std/remote`, JSON text from other services as your own types with `std/json`, kept answers for any effect with `std/cache`, retries and deadlines with `std/schedule`, limited parallel work with `std/task`, undo steps and waits with a deadline with `std/workflow`, dates and time zones with `std/time`, written in Telos, with [a leaderboard](examples/std/leaderboard.telos) and [a checkout](examples/std/checkout.telos) built from them (`telos run examples/std/checkout.telos`, from any directory).
- [Agents](lib/agent/README.md): a small library to import, with [four offline agents](examples/agent/README.md) built on it, one of them asking another.
- [Workers](lib/worker/README.md): a function that answers HTTP requests on Cloudflare, with [an example](examples/worker/README.md) that runs locally and deploys with alchemy.
- [Actors](lib/actor/README.md): state with a name that takes one message at a time, written as a library, with [chat rooms](examples/rooms/README.md) that are Durable Objects.
- [Islands](examples/islands/README.md): a small site drawn as HTML by Telos, where only what a visitor can use brings code to the browser.
- [Durable release](blood/journal/README.md#try-it) runs a scan alongside a timed approval and recovers a publication after worker loss.
- [Workflows](examples/workflow/README.md) book a trip that waits for an approval, and charge a subscription that never ends, with `telos workflow`.
- [Two-player checkers](examples/checkers/README.md) pairs Telos game logic with a Node.js terminal interface.
- [A game engine](examples/engine/README.md) in Blood owns its data, and Telos scripts change it.
- [Downloads](examples/tui/README.md) fills the terminal with a list of files that load at the same time. The program describes its screen, and the host draws it.
- [Fireworks](examples/ecs/README.md) over a dry meadow, in a browser: a small entity component system, where the effects of a system say which components it reads and writes.

## Local development

Install [mise](https://mise.jdx.dev) and your system's C compiler, then run these commands
from the repository root. The [development guide](docs/development.md) says how, and
`mise tasks` lists every task.

```sh
mise run setup                              # toolchains and dependencies
mise run telos:run examples/approval.telos  # the native CLI
mise run telos:doc std/list                 # what a module offers, or a name in it
mise run telos:fmt --check examples/approval.telos # whether a program is formatted
mise run dev                                # local REPL on http://127.0.0.1:4173/repl/
mise run test                               # Blood and JavaScript tests
mise run check                              # before a push: types, lint, tests, formatting, conformance
```

## License

[MIT](LICENSE)
