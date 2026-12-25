# lib/agent

The base of an agent: a model, the tools it may call, and the loop between them. It's one
module ([agent.telos](agent.telos)), and everything else about an agent is ordinary Telos.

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
or both. If it throws, the program gets a `ModelFailed` with the message.

The `telos` command looks for imports only below the file it runs, so it finds `import agent` when `agent.telos` is
beside yours. [examples/agent](../../examples/agent/README.md) has four agents that run offline.

## What's in it

| Name | What it does |
| --- | --- |
| `run(settings, tools, conversation)` | Carries a `List<Message>` on until the model answers without a call. Gives `{ messages, end }`. |
| `ask(settings, tools, question)` | One question in a conversation of its own: `Result<String, Unanswered>`. |
| `Settings` | `{ instructions: String, turns: Int }` |
| `Model` | `Generate(prompt: Prompt) -> Result<Reply, ModelFailed>` |
| `Prompt` | What the model sees: `{ instructions, messages, tools }` |
| `Reply` | What it says: `{ text: String, calls: List<Call> }`, with `Call = { id, tool, arguments }` |
| `Message` | `User(String)`, `Assistant(Reply)` or `Returned(id, answer)` |
| `Answer` | `Gave(Json)`, or `Refused(reason)` for a call that was never made |
| `End` | `Answered(String)`, `OutOfTurns` or `Stopped(reason)` |

- **`run` always gives the conversation back,** however it ended. Give it to `run` again to go on, or put a `User`
  message after it first.
- **Calls run one after the other,** in the order the model wrote them.
- **An `Err` of a tool goes to the model** as the answer. It doesn't end the run.
- **A call id counts once.** If the model uses one again, the run stops before the call is made.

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

**A chat** is a loop over an [inbox](../std/README.md#stdinbox) that keeps the messages of the last `run`.

**Going on after a crash.** Every reply and every tool call is a request to the host, so a
[journal](../../docs/compiled-js.md#durable-runs) makes the whole run durable, with the agents it calls.

**Watching it.** [The host traces](../../docs/tracing.md) each `Model.Generate` and each tool call.

## Not here yet

Left out on purpose, to keep the base small:

- **A provider.** `modelHost` takes any function, and there's none for a real API yet.
- **Descriptions of tools.** The model sees names and types. Telos has no way to read a doc comment, so say the rest in
  the instructions.
- **Streaming,** and calls that run at the same time.
- **Making a long conversation shorter.** `run` sends all of it every turn.
- **Tasks, profiles and routing.** Those go on top.

## Tests

```sh
mise run telos test lib/agent             # agent_test.telos
npx vitest run test/agent.test.ts         # the same through WebAssembly, and host.ts
node --test examples/agent/agent.test.mjs # the examples
```
