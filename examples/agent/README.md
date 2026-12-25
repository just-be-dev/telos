# Four agents on one library

Each demo imports [lib/agent](../../lib/agent/README.md) and brings its own tools. A script stands in for the model and
decides from the tools and the conversation, so they run offline and need no API key.

## Run

Use Node 24 from the repository root. `mise run build:wasm` builds the Wasm module they run on, and `TELOS_WASM` picks
another one.

```sh
node examples/agent/demo.mjs
node --test examples/agent/agent.test.mjs
```

| Entry | What to look for |
| --- | --- |
| [Coding](coding.telos) | Write, search and read a note in a temporary directory. The directory listing is denied by default. Run `node examples/agent/demo.mjs --ask` to approve it interactively. |
| [Research](research.telos) | Look up a document and use the returned ID for a second call. |
| [Calendar](calendar.telos) | Schedule a meeting, read back a list of meetings and count them. The three operations have different answer types. |
| [Delegation](team.telos) | Ask a specialist: the research agent, with a conversation, turns and read-only tools of its own. |

## Follow a turn

An agent is a few lines of Telos:

```telos
pub fn run_agent(prompt: String, turns: Int) {
    let settings = { instructions: "You look things up.", turns: turns }
    agent.ask(settings, Protocol<Research>.request, prompt)
}
```

1. The library reads the tools off the effect, once per run. The checker works out what the agent needs from its host:
   here `Model` and `Research`.
2. Each turn asks for `Model.Generate`. `modelHost` in [host.ts](../../lib/agent/host.ts) hands the model the
   instructions, the messages and the tools as plain JSON.
3. The model answers with a text, such as `{ "text": "done" }`, or with calls, such as
   `{ "calls": [{ "id": "1", "tool": "Read", "arguments": { "path": "note.txt" } }] }`.
4. Telos checks the name and the arguments before any tool runs. A call that doesn't fit is refused, and the model reads
   why on its next turn.
5. The tool's answer goes back into the conversation under the id of its call.

In the coding demo, `Coding` includes `Workspace` and `Shell`. A request through `Coding` needs that full interface. The
scoped `Supervised` implementation forwards workspace methods and checks `Approval.Ask` before invoking `Process.Run`.
The model sees neither capability. The host restricts file names to basenames and executes only `ls` or `pwd` directly,
even after approval.

In the delegation demo, the host has no part in who asks whom. [team.telos](team.telos) imports the research agent and
answers its own `Delegation` with it.

## Add a tool

Add an operation to the effect, and answer it in Telos or in the host. The Math fixture in
[agent.test.mjs](agent.test.mjs) has `Positive(value: Int) -> Bool` beside `Double(Int) -> Int`. Both are in the
catalog, with the arguments `value` and `arg0`. Nothing else changes.

A handler in [environments.mjs](environments.mjs) gets and gives the values of `telos-js`: an `Int` is a `bigint`, `()`
is `UNIT`, and a case of a union is a `Variant`. The model gets the standard codec's JSON, such as
`{"Meeting":["2027-01-08","Design review"]}`.

## Going on after a crash

[host.mjs](host.mjs) runs every agent on [a journal](../../docs/compiled-js.md#durable-runs). Give `run` a store that has
records already and it goes on from there: what's answered isn't asked again. The delegated agent's steps are in the same
journal. A tool that was called when the process died may have run without an answer on record, and this host calls it
once more. For one that must not happen twice, look at `attempts` first.

`replay` runs a finished journal again and checks every request against it, without asking the model or a tool. The demos
do that after each run.

Journals contain prompts, arguments and results. Treat them as private.
