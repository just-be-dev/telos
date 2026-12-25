# Actors in the language (a prototype)

> **This is the first sketch, kept for its trials.** Actors are in the compiler now: [#205](https://github.com/just-be-dev/telos/pull/205) has
> the declaration with one `state` value (`state: { lines: List<String> } = { lines: [] }`, and a `mut` isn't saved), and
> [#206](https://github.com/just-be-dev/telos/pull/206) runs them as Durable Objects. Where this page says something else, like `temp`, they're right.

This isn't meant for main. `expand.mjs` rewrites `actor` declarations into the Telos of today, so the examples run on the
compiler as it is. `actors.ts` is the host side, the same for a Durable Object and for a page.

```telos nofmt (not in the language yet)
actor Room(name: String) {
    message =
        | Say(who: String, text: String)
        | History -> List<String>

    mut lines: List<String> = []

    Say(who, text) => {
        lines = [..lines, "{who}: {text}"]
    }
    History => lines
}
```

## Rules

- **Name.** The parameters are the actor's name. `Room("lobby")` is plain data, and it's the same room everywhere. The room
  starts with its first message.
- **Messages.** One without an answer is sent, and the caller goes on. One with `-> A` is asked, and the caller waits for
  `Result<A, Abandoned>`. If the answer is a `Result<A, E>` already, `Abandoned` joins its errors.
- **Answers.** The value of a clause is the answer. `Take, reply =>` names the `Resolver<A>` instead, to answer later. A
  reply that's dropped gives `Abandoned`.
- **State.** `mut` is saved after each message that changes it. `temp` is only in memory, and starts again when the actor
  wakes. A `mut` that can't be saved, like a list of resolvers, is an error that says to write `temp`.
- **One message at a time,** in the order they came. A clause that waits holds up the ones after it.
- **Crash.** A message that crashes changes nothing that's saved, its caller gets `Abandoned`, and the next one starts from
  what was saved. In memory a crash ends the program, like any other. So there's no supervisor.
- **Timers.** `self.After(600, Lapse)` sends a message later. Setting the same message again moves it.
- **Stop.** `self.Stop` forgets what was saved. The next message to that name starts a new one.
- **Machines.** `given Hold as seat` in an actor holds a machine as long as the actor lives, and saves its state too.
- **Homes.** Code that talks to rooms `requires Room`. `given Room` runs them in memory. If nobody gives them, the host does.

## What changes in the compiler

- **Grammar:** the declaration `actor`, with `message =`, `temp` and `self` inside it. They're keywords only there.
- **Checker:** `Room` is an effect and also the type of a reference. The new rules: each message has a clause, a `mut` can be
  saved, and an actor doesn't ask itself.
- **Runtimes:** in memory, a task for each actor, in the native runtime and in compiled JavaScript. The host contract lists
  the actors, so a host can run them.
- **Library:** `std/inbox` goes. The prelude's `actor(impl, body)` shares a handler between tasks. That's something else, so
  it needs another name.

## When the program changes

Fields are saved by name. A new field starts at its first value. A saved value that no longer fits its type is an error, and
it's left alone. A saved field can be 2 MB in a Durable Object, so a long history belongs in a table.

## What ran

- `run.sh chat`, `run.sh queue` and `run.sh game`: in memory.
- `drive.sh`: all of them as Durable Objects in workerd, with a kill, a restart and a crash.
- `page.ts`: two islands that share a cart, without a browser. `live.telos` and `ui.telos` come from the islands work.

Not built: timers in memory, actors with type parameters, and the checks that a `mut` can be saved and that an actor doesn't
ask itself.
