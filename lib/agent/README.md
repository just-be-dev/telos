# lib/agent

A model, the tools it may call, plugins, and a conversation that outlives its process. It's one module
([agent.telos](agent.telos)) with one loop: `ask` runs it in memory for one question, and `open` with `step` runs it on
a log. Everything else about an agent is ordinary Telos.

```telos
import agent
import std/protocol {Protocol}

effect Files =
    | Read(path: String) -> String
    | Write(path: String, content: String) -> ()

pub fn editor(question: String) {
    let settings = { instructions: "You edit files.", turns: 20 }
    agent.ask(settings, Protocol<Files>.request, question)
}
```

- **The tools are an effect.** Their names, arguments and answers come from its operations, with
  [`std/protocol`](../std/README.md#stdprotocol). A call that fits none of them is refused, and the model hears why.
- **The model is an effect too,** `Model`. The host answers it, or an `impl` of yours.
- **An agent is a function.** What it `requires` is `Model` and its tools, so the host can't forget one and the agent
  can't reach for more.

## Running one

The host has to find the module and answer the model. In Node or Bun, `telos-js/agent` ([index.ts](index.ts)) has both:

```js
import { readFileSync } from "node:fs";
import { memoryModules, UNIT } from "telos-js/wasm";
import { loadTelosWasm } from "telos-js/wasm/node";
import { agentModules, modelHost } from "telos-js/agent";

const telos = await loadTelosWasm();
const main = readFileSync("editor.telos", "utf8");
const program = telos.loadModulesSync("main", memoryModules({ main, ...agentModules }));

// A script in place of a model. A real one makes an HTTP call here.
const replies = [
  { calls: [{ id: "1", tool: "Read", arguments: { path: "notes.txt" } }] },
  { text: "It says hello." },
];
const generate = async ({ instructions, messages, tools }) => replies.shift();

await program.run("editor", ["What's in notes.txt?"], {
  ...modelHost(generate),
  Files: { Read: (path) => "hello", Write: () => UNIT },
}); // Ok("It says hello.")
```

`generate` gets plain JSON, with each tool's arguments and answer as a JSON Schema. It gives back a `text`, or `calls`,
or both. If it throws, the program gets a `ModelFailed` with the message. An integer past 2^53 in a tool's answer is a
`JSON.rawJSON`, because JavaScript would round it. `JSON.stringify` writes its digits.

The `telos` command looks for imports only below the file it runs, so it finds `import agent` when `agent.telos` is
beside yours. [examples/agent](../../examples/agent/README.md) has four agents that run offline.

## What's in it

| Name | What it does |
| --- | --- |
| `ask(settings, tools, question)` | One question in a conversation of its own: `Result<String, Unanswered>`. |
| `open(turn, body)`, `step(settings)` | One step of [a conversation that lasts](#a-conversation-that-lasts) |
| `Settings` | `{ instructions: String, turns: Int }`, with how often the model may reply to one message |
| `Model` | `Generate(prompt: Prompt) -> Result<Reply, ModelFailed>` |
| `Prompt` | What the model sees: `{ instructions, tools, messages }` |
| `Reply` | What it says: `{ text, calls, thinking, raw, usage }`. `reply(text, calls)` makes one for a script. |
| `Call` | `{ id: String, tool: String, arguments: Json }` |
| `Message` | `User(String)`, `Assistant(Reply)`, `Returned(id, answer)` or `Told(change)` |
| `Answer` | `Gave(Json)`, or `Refused(reason)` for a call that was never made |

- **Calls of `ask` run one after the other,** in the order the model wrote them. `step` makes up to `at_once` together.
- **An `Err` of a tool goes to the model** as the answer. It doesn't end the run.
- **A call id counts once.** If the model uses one again, the run ends before the call is made.

### Thinking, and what it costs

`generate` can give more than a text and calls:

- **`thinking`** is for people to read. It's in the log, and the model never gets it back.
- **`raw`** is any JSON value: the reply as the provider gave it. It comes back with that message in every later request,
  so that the host can send it instead. Claude needs that, because it takes its thinking back only as it was.
- **`usage`** counts tokens, and `dollars` if the host knows the prices. The log has a `Spent` for each request that
  was answered, whoever made it: summaries and agents inside tools count too. What a request used that was stopped or
  lost in a crash isn't known.

**From one request to the next only `messages` grows.** The instructions and tools stay those of the beginning. When a
plugin changes one of them, a `Told` at the end says what's new: instructions to add, tools to add and tools that are
gone. The host gets it as `{ role: "system", told, tools, gone }`. Claude checks that nothing before its thinking has
changed, and a prompt cache needs the same. Only a summary starts over, and drops the thinking from before it.

## A conversation that lasts

A conversation is an [actor](../actor/README.md), which [conversation.telos](conversation.telos) has. It goes on after a crash, for as
long as you like, and its plugins can change in between. On Cloudflare each one is a Durable Object.

```telos nofmt (part of a program)
import agent {Added, Turn, asking, open, step}
import conversation {conversing, stepping}
import shell {shell}
import todo {todo}

fn build(turn: Turn) -> Added {
    open(turn)
        <- shell
        <- todo
        <- asking(["Deploy"])
        <- step({ instructions: "You work in one directory.", turns: 20, at_once: 4 })
}

pub fn chat_object(letter: Letter) requires { ActorContext, Actors, History } {
    conversing(letter)
}

// "Chat" is what the actor is bound as.
pub fn chat_work(work: Work) {
    stepping("Chat", build, work)
}
```

```ts
import { CONVERSATION, conversationHost } from "telos-js/agent/conversation";

const jobs = { work: "chat_work", bindings: CONVERSATION };
export class Chat extends actor(app, "chat_object", () => conversationHost(generate), jobs) {}
```

`generate` is the same as [above](#running-one). Build it with `buildWorker(file, { modules: conversationModules })`.
[examples/conversation](../../examples/conversation) is a whole Worker, and `node examples/conversation/demo.mjs` runs it on your
machine, kills it during a call and changes a plugin between two messages.

A person or another program sends it messages, `given At<Conversation>("Chat", name)`:

| Message | What it does |
| --- | --- |
| `Say(id, text, later)` | Says something. The agent hears it at its next step, or with `later` once it has answered. |
| `Stop(id)` | Ends the run that is under way |
| `Approve(call, yes)` | Answers a question of `asking` |
| `Standing` | `Resting`, `Working`, `Asking(calls)`, `Paused` or `Held(reason)` |
| `Read(from)` | The log from an entry on. A Worker can also call `log(from)` of the object, which gives plain JSON. |
| `Pause(on)` | Whether to wait before the next step |
| `Begin(log)` | The log of another conversation, or a part of it, for one that hasn't begun |

A message or a stop with an `id` that was there before is dropped, so whoever got no answer can send it again.

**A plugin is a function around the step.** It answers the operations of `Agent` that it cares about and leaves the
rest to the plugins below it with `..Agent`:

```telos
import agent {Agent}

pub fn careful<A, R>(body: fn() -> A requires { Agent, R }) {
    body() given impl Agent {
        ..Agent
        Instructions => [..Agent.Instructions, { name: "Care", text: "Never delete a file." }]
    }
}
```

| Operation | What a plugin can do there |
| --- | --- |
| `Tools`, `Use(call)` | Add tools. `tools(Protocol<Files>.request)` does it for an effect. |
| `Instructions` | Add a section to the instructions. The model is told again when its text changes. |
| `Think(prompt)` | See or change what the model gets and says, ask it again, ask another one |
| `Shorten(prompt)` | Sum up what was said, and go on from that (`shortening`) |
| `Prepare(call)` | Change a call before anybody judges it |
| `Allow(call)` | Refuse a call, or ask a person first (`asking`) |

`keep`, `kept` and `change` give a plugin a state of its own, with a version.

### A group of agents

An agent asks another one with `Others`, usually in a tool:

```telos nofmt (part of a program)
import conversation {Others}

effect Team =
    | Research(helper: String, question: String) -> String

impl Crew for Team requires Others {
    Research(helper, question) => Others.Ask("Chat", helper, question)
}

fn build(turn: Turn) -> Added {
    {
        open(turn)
            <- tools(Protocol<Team>.request)
            <- step({ instructions: "You lead a team.", turns: 20, at_once: 4 })
    } given Crew
}
```

Each one is a conversation of its own, with a log that outlives its process. The question is a message, and so is the answer: what
the other one says at the end of its run. So nothing has to stay awake in between, and no question is asked twice after a crash.

- **One question at a time.** An agent answers what it was asked in order, and each asker gets the answer to its own question.
  A person can still say something in between.
- **No answer.** If the other one is stopped or its model fails, the answer begins with `No answer:` and says why.
- **A time limit.** `Ask` waits an hour at most, and [you can change that](#how-long-to-wait). Then the answer is
  `No answer: ada took longer than 60 minutes, and may still be working on it`, and the agent goes on with that. A restart
  doesn't stop the clock.
- **After the limit** the one that was asked still finishes. What it says is in its own log, but it doesn't reach the asker any
  more. If you ask it again, it knows what it found out.
- **What counts as waiting.** Everything from the question on: other questions that come first, a person who has to say yes, and a
  conversation that's `Held`. If an agent asks others while it's asked something itself, give those less time.
- **Two that ask each other** both wait until the time is up.
- **Stopping an agent** doesn't stop those that it has asked. Their answers reach nobody then.

#### How long to wait

All limits are in seconds. `AnswerWithin` sets one for everything that an agent asks with `Ask`:

```telos nofmt (part of a program)
import conversation {AnswerWithin, Others}

build(turn) given { Crew, AnswerWithin(600) }
```

`AskWithin` sets it for one question. That one counts, also under an `AnswerWithin`:

```telos nofmt (part of a program)
impl Crew for Team requires Others {
    Research(helper, question) => Others.Ask("Chat", helper, question)
    Weather(city) => Others.AskWithin(30, "Chat", "weather", "How is it in {city}?")
}
```

### How it works

**A step is one thing:** the model's reply, or the calls it asked for. It's a [job](../actor/README.md#work-that-takes-a-while) beside
the actor, so the conversation hears you while the model writes. What the step adds goes in the actor's log. A crash loses
nothing that was answered.

**A new version of a plugin** counts from the next step on. The step under way can't go on with it, so it begins again, and the
model hears that its calls were interrupted.

**What happens to a call that was under way** is up to its effect. If the host binds the effect as an `observation`,
it's asked again. A `command` isn't, and the model hears `Interrupted` if that's one of the answers that the operation
declares. If it isn't, the step is put aside until somebody has looked: `failed()` of the object has it, and `retry(id)` goes on
with that step's calls as interrupted.

**Text as it's written.** `generate` also gets `{ job, id, attempt, signal, write }`. What it gives to `write` goes to the second
argument of `conversationHost` at once, for whoever is watching. It isn't stored. After a crash the same `id` is sent again, and
what it wrote starts over.

**Stopping.** `Stop` works in the middle of a step too:

- What the model had written stays, as a reply without calls.
- A call that has an answer keeps it. The others count as `Interrupted`, and their `signal` is aborted.
- Messages from before the stop wait until somebody says something new.

**Changing your mind.** A new message is heard at the next step. If a question of `asking` is open, it withdraws that, and the
model hears that the person said something else.

## What Telos already does

None of this needs anything from the library, and [the tests](agent_test.telos) have a program for each.

**Another model for one task.** `given` decides, and an agent that's called from there gets the same one:

```telos
fn at_work(question: String) requires { Model, Files } {
    editor(question) given WorkAccount
}
```

**An agent as a tool of another.** Answer an operation with `ask`:

```telos
effect Team = Research(question: String) -> String

impl Researcher for Team requires { Model, Library } {
    Research(question) => {
        let settings = { instructions: "You look things up.", turns: 5 }
        match agent.ask(settings, Protocol<Library>.request, question) {
            Ok(text) => text
            Err(Unanswered(reason)) => "No answer: {reason}"
        }
    }
}
```

**Trying again** is an `impl` around the model, with [`std/schedule`](../std/README.md#stdschedule). `timeout` goes in
the same place:

```telos
impl Retried(schedule: Schedule) for Model requires { Model, Wait } {
    Generate(prompt) => retry(schedule, fn {
        Model.Generate(prompt)
    })
}
```

**Asking before a tool runs** is an `impl` around the tools. See `Supervised` in
[coding.telos](../../examples/agent/coding.telos).

**A chat** is a loop over an [inbox](../std/README.md#stdinbox) that keeps the log and gives it to `open`.

**Going on after a crash.** Every reply and every tool call is a request to the host, so a
[journal](../../docs/compiled-js.md#durable-runs) makes the whole run durable, with the agents it calls.

**Watching it.** [The host traces](../../docs/tracing.md) each `Model.Generate` and each tool call.

## Not here yet

Left out on purpose, to keep the base small:

- **A provider.** `modelHost` takes any function, and there's none for a real API yet.
- **Descriptions of tools.** The model sees names and types. Telos has no way to read a doc comment, so say the rest in
  the instructions.
- **Tasks, profiles and routing.** Those go on top.

## Tests

```sh
mise run telos test lib/agent             # agent_test.telos
npx vitest run test/agent.test.ts         # the same through WebAssembly, and host.ts
npx vitest run test/conversation.test.ts  # a process lost at every place in a conversation
npx vitest run test/agent-team.test.ts    # the same with agents that ask each other
node --test examples/agent/agent.test.mjs # the examples
```
