# Actors

An `actor` keeps something under a name and takes one message at a time. [The spec](../spec/09-concurrency.md) (§9.8) has
the rules. This page shows how to write one, and what a host does to run them.

```telos
actor Room(name: String) {
    message =
        | Say(who: String, text: String)
        | History -> List<String>

    state: { lines: List<String> } = { lines: [] }

    Say(who, text) => {
        state.lines = [..state.lines, "{who}: {text}"]
    }
    History => state.lines
}

fn greet(room: Room) -> List<String> requires Room {
    room.Say("ada", "hi")
    room.History
}

fn main() {
    greet(Room("lobby")) given Room
}
```

## What an actor keeps

`state` is saved after each message that changes it, before the answer leaves. It's one value of any type that is data, and
an actor that saves nothing has none. A `mut` is there until the actor stops or its host puts it away, so it's the place for
a cache, a count that doesn't matter, or the resolvers of whoever waits.

An actor whose work is a state machine holds one. The machine keeps its transitions and its tests, and its state is saved
with the actor's:

```telos
actor Table(id: String) {
    message = Play(player: Player, taken: Int) -> Result<(), NotYourTurn | Over>

    given Nim as game

    Play(player, taken) => game.Move(player, taken)
}
```

## Answering later

`Take, reply => ...` gets a resolver instead of answering with the clause's value. Keep it in a `mut` and call it when
there's an answer:

```telos
actor Download(url: String) {
    message =
        | Done(size: Int)
        | Size -> Int

    state: Int? = None
    mut waiting: List<Resolver<Int>> = []

    Done(size) => {
        state = Some(size)
        for reply in waiting {
            let _ = reply(size)
        }
        waiting = []
    }
    Size, reply => match state {
        Some(size) => {
            let _ = reply(size)
        }
        None => {
            waiting = [..waiting, reply]
        }
    }
}
```

If the actor stops, crashes or drops the resolver, there's no answer to wait for, and whoever asked stops with that defect.
A message that says so, with an answer like `Result<String, Abandoned>`, gives them `Err(Abandoned)` instead.

## Timers and the end

`self.After(60, Clear)` sends the actor `Clear` in a minute, `self.Clear` sends it now, and `self.Stop` ends the actor and
forgets what it saved.

## Testing

`body given Room` runs every room in the program, with nothing around it, so a test is a function like any other. The
messages are the operations of an effect, so what only talks to a room can be tested with an `impl` in its place:

```telos
impl Quiet for Room {
    Say(_, _, _) => ()
    History(_) => []
}
```

The first argument is the room that the message goes to, for an actor that has parameters.

## On a host

If nothing in the program gives an actor, it's the host's to run. `program.actors` lists those, by name:

```ts
program.actors; // { Room: { keyed: true, asks: ["History"], says: [] } }
```

- `keyed`: whether it has parameters, so that its messages start with the value that names one.
- `asks`: the messages that have an answer.
- `says`: of those, the ones whose answer is a `Result` with `Abandoned`. For the others the host ends the caller when no
  answer can come.

The host answers the effect `Room` for whoever sends messages, which gets the name and then the message's own fields. To run
one actor, it calls the function `Room#wake` with that name, and answers the effect `Room#desk`:

| Operation                       | What the host does                                                                                                             |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| `Next -> Room#letter?`          | Stores what the last message saved, then sends its answers. Waits for a message and gives it, or `None` to put the actor away. |
| `Load(first) -> state`          | Gives the stored state, or `first` if there is none. A stored record gets the fields that it hasn't from `first`.              |
| `Save(state)`                   | Keeps the state for the next `Next`.                                                                                           |
| `Load_game`, `Save_game(state)` | The same for a machine that it holds as `game`. `Load_game` gives `None` if there is nothing.                                  |
| `Answer_History(id, result)`    | Has the answer to a message: `Ok(answer)`, or `Err(Abandoned)`.                                                                |
| `After(seconds, message)`       | Sends the message later, in place of an equal one that still waits.                                                            |
| `Stop`, `Stopped -> Bool`       | Forgets everything after this message.                                                                                         |

A letter is `Room#l_Say(who, text)`, with a number after the fields of a message that has an answer, which `Answer_…` gives
back. Messages from `After` are `Room#t_Say(who, text)`. If `Room#wake` fails, the actor crashed: the host drops what the last
message saved, fails whoever waits, and calls it again for the next message.

`test/actors.test.ts` has a small host, and [lib/worker](../lib/worker/README.md#actors) has the one for Cloudflare's Durable Objects.
