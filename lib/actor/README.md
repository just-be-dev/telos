# lib/actor

An actor has a name, keeps a state, and takes one message at a time. Its state is saved after every message. It's one module
([actor.telos](actor.telos)), and nothing in the language knows about actors. It's written like a
[machine](../std/README.md#stdmachine).

```telos
import actor {Actor, ActorContext, At, Letter, receive}
import std/protocol {Protocol}

// The messages are the operations of an effect.
effect Room =
    | Say(line: String)
    | History -> List<String>

// The first state, then what each message does to it: the next state, and the answer.
let rooms = Actor<Room>([]) fn(lines, message) {
    match message {
        Room.Say(line) => ([..lines, line], ())
        Room.History => (lines, lines)
    }
}

// The host calls this for each message.
pub fn room_object(letter: Letter) requires ActorContext {
    receive(Protocol<Room>.request, letter) given rooms
}

// Whoever sends messages says which room.
fn greet(name: String) {
    {
        Room.Say("hello")
        Room.History
    } given At<Room>("Room", name)
}
```

- **The compiler checks each message.** One that the actor leaves out is an error, and so is an answer of the wrong type.
- **Any data can be the state,** as long as it can be saved: no functions, and no handlers. Write what `room_object`
  `requires`, and the compiler checks that too.
- **An actor can use any effect,** and send messages to other actors, which takes `requires { ActorContext, Actors }`. While it waits,
  the next message waits too, so two actors that ask each other wait forever.
- **What a machine does, an actor can do.** Both take the same function. `Machine<Gate>(Locked, step)` has one gate that is
  gone afterwards, and `Actor<Gate>(Locked, step)` has one for each name, and keeps it.
- **A top-level `let` takes constants.** For a first state that has to be worked out, or an actor with settings, write a
  function that gives the actor: `fn rooms(welcome: String) { Actor<Room>([welcome], step) }`.

## Sending without waiting

`At` waits until the message is done. `send` leaves one and goes on:

```telos
import actor {Actor, ActorContext, Actors, Letter, receive, send}
import std/protocol {Protocol}

effect Search =
    | Add(room: String, line: String)

effect Room =
    | Say(line: String)
    | History -> List<String>

let rooms = Actor<Room>([]) fn(lines, message) {
    match message {
        Room.Say(line) => {
            send("Search", "all", Effect<Search>.Add(ActorContext.Name, line))
            ([..lines, line], ())
        }
        Room.History => (lines, lines)
    }
}

pub fn room_object(letter: Letter) requires { ActorContext, Actors } {
    receive(Protocol<Room>.request, letter) given rooms
}
```

- **It leaves with the state.** What an actor sends is stored together with its next state. If the step crashes, neither is there,
  and nothing was sent.
- **It counts once.** After a crash a message can come again, but the actor that gets it knows it by its number.
- **In order.** Messages from one actor to another come in the order they were sent. One that crashed and is tried again loses
  its place.
- **Only a message without an answer** can be sent. The compiler checks that. For an answer, the other actor sends one back, and
  `ActorContext.Name` is where to. Two that do so never wait for each other.
- **Outside of an actor** `send` goes on once the message is stored. If the program is then run again, it sends another one, so
  put an id in the message if that matters.

A message that was sent and crashes is tried three times, and then put aside with its error. One that the actor can't read is
put aside at once. If the actor can't read its own state, they all wait until there's a program that can.

Only the state is safe from being changed twice. If a step makes a request somewhere else and crashes after that, the next try
makes it again.

## Answering later

A queue has no answer until there's a job. `Answering` is `Actor` with a `reply` to keep, and `None` in place of an answer:

```telos
import actor {ActorContext, Answering, Letter, Reply, answer, receive}
import std/protocol {Protocol}

effect Jobs =
    | Put(job: String)
    | Take -> String

type Queue = { jobs: List<String>, waiting: List<Reply<String>> }

let job_queue = Answering<Jobs>({ jobs: [], waiting: [] }) fn(queue, message, reply) {
    match message {
        Jobs.Put(job) => (hand_out({ ..queue, jobs: [..queue.jobs, job] }), Some(()))
        Jobs.Take => (hand_out({ ..queue, waiting: [..queue.waiting, reply] }), None)
    }
}

fn hand_out(queue: Queue) -> Queue requires ActorContext {
    match (queue.jobs, queue.waiting) {
        ([job, ..jobs], [reply, ..waiting]) => match answer(reply, job) {
            Delivered => hand_out({ jobs, waiting })
            // Whoever asked has left, so the next one gets the job.
            Cancelled => hand_out({ jobs: queue.jobs, waiting })
        }
        _ => queue
    }
}

pub fn jobs_object(letter: Letter) requires ActorContext {
    receive(Protocol<Jobs>.request, letter) given job_queue
}
```

A `reply` that is no longer in the state after a message was forgotten, and its caller hears that no answer will come.

## Work that takes a while

An actor does one message at a time. If it waited for a slow request, nobody else would get in. So start a job, which runs beside
it. What the job gives is the next message for the actor:

```telos
import actor {Actor, ActorContext, Interrupted, Letter, Work, cancel, perform, receive, start}
import std/protocol {Protocol}

effect Printer = Print(file: String) -> Result<(), Interrupted>

// A job is data, like a message.
type Job = { file: String, copies: Int }

effect Shop =
    | Order(id: String, job: Job)
    | Ready(file: String)
    | Failed(file: String)
    | Cancel(id: String)
    | Shelf -> List<String>

let shops = Actor<Shop>([]) fn(shelf, message) {
    match message {
        Shop.Order(id, job) => (shelf, start(id, job))
        Shop.Ready(file) => ([..shelf, file], ())
        Shop.Failed(file) => ([..shelf, "{file}, please check"], ())
        Shop.Cancel(id) => (shelf, cancel(id))
        Shop.Shelf => (shelf, shelf)
    }
}

// `lost`: an earlier try was given up, and may have done some of it.
fn print(job: Job, lost: Bool) -> Effect<Shop> requires Printer {
    lost ? return Effect<Shop>.Failed(job.file)
    for _ in 1..job.copies {
        match Printer.Print(job.file) {
            Ok(()) => ()
            Err(Interrupted) => return Effect<Shop>.Failed(job.file)
        }
    }
    Effect<Shop>.Ready(job.file)
}

pub fn shop_object(letter: Letter) requires ActorContext {
    receive(Protocol<Shop>.request, letter) given shops
}

// The host calls this for each job.
pub fn shop_work(work: Work) requires Printer {
    perform(print, work)
}
```

- **It begins once the state is stored.** If the step crashes, there is no job.
- **After a crash it goes on where it was.** Every answer that it got is stored, so nothing that's done is asked again. That's a
  [durable run](../../docs/compiled-js.md#durable-runs).
- **A request that was under way** when that happened may have been done. A question, such as one to a model, is asked again. A
  command isn't, and the job gets `Interrupted`. The host says which is which.
- **With a new program it begins anew,** with `lost` as `true`, because what's stored only fits the old one.
- **A job can wait.** `Wait.Receive("approval")` gives the text of `notify(id, "approval", text)`, now or in a month, and
  `Wait.Sleep` takes as long as it says. Neither keeps anything running.
- **A job can `send`,** also once, and read the actor's log. `At` works too, also to its own actor.
- **An id is there once.** `start` with the id of another job of the actor cancels that one.

A job that crashes would crash again on the same answers, so it's put aside at once, with its error. The actor doesn't hear of
that. If it has to, have it set a timer with `after`.

## A log

The state is saved whole, every time it changes. That's fine for a counter or a seat, and too much for a chat with ten thousand
lines. Put those in the actor's log, which only grows. `append` stores the one entry:

```telos
import actor {Actor, ActorContext, History, Letter, append, entries, receive}
import std/codec {DecodeError}
import std/protocol {Protocol}

type Line = { by: String, text: String }

effect Room =
    | Say(by: String, text: String)
    | Last(count: Int) -> List<Line>

let rooms = Actor<Room>({ topic: "anything" }) fn(room, message) {
    match message {
        Room.Say(by, text) => {
            let line: Line = { by, text }
            (room, append(line))
        }
        Room.Last(count) => (room, last(count))
    }
}

fn last(count: Int) -> List<Line> requires History {
    let length = History.Length
    match entries(length - count, length) {
        Ok(lines) => lines
        Err(DecodeError(_)) => []
    }
}

pub fn room_object(letter: Letter) requires { ActorContext, History } {
    receive(Protocol<Room>.request, letter) given rooms
}
```

- **It's stored together with the state,** so a step that crashes adds nothing.
- **Entries have no version.** `Upgrading` is for the state. If their type changes, `entries` gives an `Err` for the older ones.
  Let the type be one of several cases and add to those, or read the JSON of `History.Entries` yourself.

## Changing the state

A saved state outlives the program that saved it. When the state is a record, you can add fields to it. An actor that was saved
before gets the new ones from the first state:

```telos nofmt (part of a program)
// It was Actor<Room>({ lines: [] }). Rooms that were saved then keep their lines, and get the topic "anything".
let rooms = Actor<Room>({ lines: [], topic: "anything" }) fn(room, message) { .. }
```

For every other change, put `Upgrading` around the actor, with a version and a function that turns an older state into what it
is now:

```telos
import actor {Actor, ActorContext, Letter, Upgrading, receive}
import std/codec {Codec, DecodeError}
import std/json {Json}
import std/protocol {Protocol}

type Line = { by: String, text: String }

type State = { lines: List<Line>, topic: String }

effect Room =
    | Say(by: String, text: String)
    | History -> List<Line>

let rooms = Actor<Room>({ lines: [], topic: "anything" }) fn(room, message) {
    match message {
        Room.Say(by, text) => ({ ..room, lines: [..room.lines, { by, text }] }, ())
        Room.History => (room, room.lines)
    }
}

// Version 0 was a list of texts. Version 1 had a topic.
fn upgrade(version: Int, state: Json) -> Result<State, DecodeError> {
    match version {
        0 => Ok(signed({ lines: Codec.decode(state)!, topic: "anything" }))
        1 => Ok(signed(Codec.decode(state)!))
        _ => DecodeError("there was no version {version}")
    }
}

fn signed(room: { lines: List<String>, topic: String }) -> State {
    { lines: List.map(room.lines, fn(text) { { by: "somebody", text } }), topic: room.topic }
}

pub fn room_object(letter: Letter) requires ActorContext {
    receive(Protocol<Room>.request, letter) given { rooms, Upgrading(2, upgrade) }
}
```

- **It happens at the next message.** Until then the old state stays as it is, so there's no moment when all actors are moved.
- **A state from before the first `Upgrading`** is of version 0.
- **There's no way back.** A program doesn't touch a state of a newer version, and neither does one without `Upgrading`. Such a
  message waits or fails until the newer program is there again.
- **Messages can be old too:** those that were sent and the timers that were set before the change. The first argument of `receive`
  is the function that reads them, so write one that knows the old ones, and gives the rest to `Protocol<Room>.request`.

Without that, any change but a new field is an error for what's saved: the message fails, and the state stays as it was. That
goes for a field that is renamed, gone or has another type, and for a new field in a record inside the state. Going back to the
program from before a new field is one too.

## A caller that gets no answer

That happens when the actor forgot the caller, stopped or can't read the message or its own state, or when there's no actor by
that name. With `At` the caller stops too. With `Reaching` it gets `Err(Abandoned)`:

```telos nofmt (part of a program)
match Jobs.Take given Reaching<Jobs>("Jobs", "") {
    Ok(job) => job
    Err(Abandoned) => "nothing to do"
}
```

An actor that crashes, say on an index that isn't there, does the same as a Durable Object. In `memory` a crash ends the whole
program, as it does anywhere else in Telos.

## What's in it

| Name | What it does |
| --- | --- |
| `Actor<F>(first, step)` | An actor for the messages `F`: the state it starts in, and what each message does to it |
| `Answering<F>(first, step)` | The same for one that can answer later |
| `At<F>(actor, name)`, `Reaching<F>(actor, name)` | Send the messages in a block to one actor |
| `send(actor, name, message)` | Leaves a message for an actor and goes on |
| `Upgrading(version, upgrade)` | Around an actor whose state has had another shape |
| `receive(decode, letter)` | Does one message, `given` the actor |
| `answer(reply, value)` | Gives a message its answer. `Delivered`, or `Cancelled` when nobody waits any more. |
| `after(seconds, message)` | Sends the actor a message later: `after(60, Effect<Room>.Close)`. The same message again replaces the first. |
| `start(id, job)`, `cancel(id)` | Has a job done beside the actor, and ends it |
| `notify(id, source, text)` | Gives a job what it waits for with `Wait.Receive(source)` |
| `perform(do_job, work)` | Does one job |
| `append(entry)`, `entries(from, to)` | Adds to the actor's log, and reads those from one number up to and without another |
| `stop()` | Ends the actor after this message, with its state, its log, its timers and its jobs. The next message starts it anew. |
| `memory(actors, use)`, `memory_with_jobs(actors, jobs, use)` | Runs `use` with its actors in the same program |
| `ActorContext`, `History`, `Actors` | What a host answers: `ActorContext` and `History`, its log, for the actor, and `Actors` for the caller |

## Running one

**In the program,** which is how to test one. `memory` has each actor by the name that `At` gives:

```telos nofmt (part of a program)
memory([("Room", room_object), ("Jobs", jobs_object)], fn {
    greet("lobby")
})
```

`memory_with_jobs` also takes who does the jobs of each: `[("Shop", shop_work)]`.

Nothing here is stored, so everything is gone when it ends, with the messages that are still under way. Its timers need `Wait`, so a test can answer that and not wait at all.

**On Cloudflare,** as a Durable Object for each name: [lib/worker](../worker/README.md#actors), with
[chat rooms](../../examples/rooms/README.md).

The `telos` command looks for imports only below the file it runs, so it finds `import actor` when `actor.telos` is beside
yours. The [REPL](../../repl/README.md) and the tour, which has a lesson on actors, have it already.

## Limits

- **A job in `memory` can't choose between waits.** `Effect<Wait>.Choose` with a `Receive` works in a Durable Object, and not
  there.
- **An actor's name is text.** `At<Room>("Rom", "lobby")` passes the checker, and there's no answer when it runs.
- **A message with `At` waits until it's done,** also one that has no answer. `send` doesn't.
- **`memory` is slow.** A message takes about 30 µs as compiled JavaScript, because it goes through JSON as it would to another
  machine. It's there for tests and small programs.

## Tests

```sh
mise run telos test lib/actor             # actor_test.telos
npx vitest run test/actor.test.ts         # the same through WebAssembly and as JavaScript
npx vitest run test/worker-actors.test.ts # as Durable Objects, in Cloudflare's runtime
```
