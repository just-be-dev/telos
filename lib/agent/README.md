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

The host has to find the module and answer the model. In Node or Bun, `telos-js/agent` ([host.ts](host.ts)) has both:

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

The host for it is [conversation.ts](conversation.ts), `telos-js/agent/conversation`. The conversation goes on after a
crash, for as long as you like, and its plugins can change in between.

```telos
import agent {Added, Turn, asking, open, step}
import shell {shell}
import todo {todo}

pub fn main(turn: Turn) -> Added {
    step({ instructions: "You work in one directory.", turns: 20, at_once: 4 })
        <- asking(["Deploy"])
        <- todo
        <- shell
        <- open(turn)
}
```

```js
const conversation = new Conversation({ stores, program, host, watch });
await conversation.tell({ id: "m1", text: "Build it" });
await conversation.go(); // { status: "rest" }, or what it waits for
```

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

**A step is one thing:** the model's reply, or the calls it asked for. The host keeps a log with what each step added,
and a [journal](../../docs/compiled-js.md#durable-runs) for the step under way. A crash loses nothing that was
answered. A new version of a plugin counts from the next step on, and the step under way ends on the version it began with.

**What happens to a call that was under way** is up to its effect. If the host binds the effect as an `observation`,
it's asked again. A `command` isn't, and the model hears `Interrupted` if that's one of the answers that the operation
declares. If it isn't, the conversation is held until somebody says what became of it.

**Text as it's written.** After its arguments each handler gets `{ id, attempt, signal, write }`, and so does `generate`
after the request. What it gives to `write` goes to the `watch` of the conversation at once. It isn't stored. After a
crash the same `id` is sent again, and what it wrote starts over.

**Stopping.** `conversation.stop(id)` ends the run that is under way, also in the middle of a step:

- What the model had written stays, as a reply without calls.
- A call that has an answer keeps it. The others count as `Interrupted`, and their `signal` is aborted.
- Messages from before the stop wait until somebody says something new.

**Changing your mind.** A new message is heard at the next step. One for `later` waits for the answer. If a question of
`asking` is open, a new message withdraws it, and the model hears that the person said something else.

If another process called `tell` or `stop`, call `wake()` or `go()` here.

`node examples/conversation/demo.mjs` kills a worker during a call and changes a plugin between two messages. It needs
the `telos` command (`mise run build:telos`).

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
- **Durable Objects** as the store of a conversation.
- **Tasks, profiles and routing.** Those go on top.

## Tests

```sh
mise run telos test lib/agent             # agent_test.telos
npx vitest run test/agent.test.ts         # the same through WebAssembly, and host.ts
npx vitest run test/conversation.test.ts  # a worker lost at every place in a conversation
node --test examples/agent/agent.test.mjs # the examples
```
